//! `latticelog mcp --url https://host:port`: a stdio MCP server in front of a LatticeLog service on another machine.
//!
//! Each MCP message from the client is sent as `POST /mcp` with the access key from `LATTICELOG_KEY`, and the
//! service's answer is written back as one line. For MCP clients that only start local commands, or that cannot
//! verify a self-signed certificate: `--fingerprint` pins the certificate (SHA-256), and then no trust store or
//! host name check is involved.
use crate::access;
use llog_scan::server::local::Error;
use serde_json::{Value, json};
use std::{
    io::{BufRead, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

const MAX_RESPONSE: usize = 64 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(120);

pub struct Target {
    host: String,
    port: u16,
    path: String,
    key: String,
    fingerprint: Option<String>,
}

impl Target {
    /// `url` is the service's address (`https://host:7462`) or its MCP endpoint (`…/mcp`).
    pub fn new(url: &str, key: String, fingerprint: Option<&str>) -> Result<Self, Error> {
        let rest = url.trim().strip_prefix("https://").ok_or_else(|| {
            Error::usage(
                "--url must start with https:// (remote LatticeLog services only speak TLS)",
            )
        })?;
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let path = match path.trim_end_matches('/') {
            "" => "/mcp".to_owned(),
            path => format!("/{path}"),
        };
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (host, after) = v6
                .split_once(']')
                .ok_or_else(|| Error::usage("--url has an unclosed [IPv6 address]"))?;
            (host.to_owned(), after.strip_prefix(':'))
        } else {
            match authority.rsplit_once(':') {
                Some((host, port)) => (host.to_owned(), Some(port)),
                None => (authority.to_owned(), None),
            }
        };
        let port = match port {
            None => 443,
            Some(port) => port
                .parse()
                .map_err(|_| Error::usage("--url has an invalid port"))?,
        };
        if host.is_empty() {
            return Err(Error::usage("--url needs a host name or address"));
        }
        if key.trim().is_empty() {
            return Err(Error::usage(
                "set LATTICELOG_KEY to an access key of that service (created in its console, Access tab, or with 'latticelog access keys create')",
            ));
        }
        let fingerprint = fingerprint
            .map(|text| {
                access::normalize_fingerprint(text).ok_or_else(|| {
                    Error::usage("--fingerprint must be the SHA-256 of the certificate (64 hex digits, colons optional)")
                })
            })
            .transpose()?;
        Ok(Self {
            host,
            port,
            path,
            key: key.trim().to_owned(),
            fingerprint,
        })
    }

    fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// Sends one message; `Ok(None)` when the service accepted it without an answer (a notification).
    pub fn send(&self, message: &[u8]) -> Result<Option<Vec<u8>>, String> {
        let address = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|error| format!("cannot resolve {}: {error}", self.host))?
            .next()
            .ok_or_else(|| format!("{} has no address", self.host))?;
        let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(10))
            .map_err(|error| format!("cannot connect to {}: {error}", self.authority()))?;
        let _ = tcp.set_read_timeout(Some(TIMEOUT));
        let _ = tcp.set_write_timeout(Some(TIMEOUT));
        let mut builder = native_tls::TlsConnector::builder();
        builder.min_protocol_version(Some(native_tls::Protocol::Tlsv12));
        if self.fingerprint.is_some() {
            // Checked by fingerprint below, before anything is sent.
            builder
                .danger_accept_invalid_certs(true)
                .danger_accept_invalid_hostnames(true);
        }
        let connector = builder.build().map_err(|error| error.to_string())?;
        let mut tls = connector.connect(&self.host, tcp).map_err(|error| {
            format!(
                "TLS with {} failed: {error}{}",
                self.authority(),
                if self.fingerprint.is_none() {
                    " (a self-signed certificate needs --fingerprint, shown in the service's console)"
                } else {
                    ""
                }
            )
        })?;
        if let Some(expected) = &self.fingerprint {
            let presented = tls
                .peer_certificate()
                .ok()
                .flatten()
                .and_then(|cert| cert.to_der().ok())
                .map(|der| access::der_fingerprint(&der))
                .unwrap_or_default();
            if &presented != expected {
                return Err(format!(
                    "the certificate of {} is not the pinned one (SHA-256 {presented}); refusing to send the key",
                    self.authority()
                ));
            }
        }
        let head = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.path,
            self.authority(),
            self.key,
            message.len()
        );
        tls.write_all(head.as_bytes())
            .and_then(|()| tls.write_all(message))
            .and_then(|()| tls.flush())
            .map_err(|error| format!("sending to {} failed: {error}", self.authority()))?;
        let mut response = Vec::new();
        let read = Read::by_ref(&mut tls)
            .take(MAX_RESPONSE as u64)
            .read_to_end(&mut response);
        // A peer that closes without close_notify still delivered a complete response.
        if let Err(error) = read
            && response.is_empty()
        {
            return Err(format!("reading from {} failed: {error}", self.authority()));
        }
        parse_response(&response)
    }
}

fn parse_response(response: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or("the service sent an incomplete HTTP response")?;
    let head = String::from_utf8_lossy(&response[..split]);
    let mut body = response[split + 4..].to_vec();
    let status: u16 = head
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or("the service sent an invalid HTTP status line")?;
    let length = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse::<usize>().ok())
            .flatten()
    });
    if let Some(length) = length {
        body.truncate(length);
    }
    match status {
        200 => Ok(Some(body)),
        202 => Ok(None),
        _ => {
            let detail: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let message = detail["message"]
                .as_str()
                .or_else(|| detail["error"]["message"].as_str())
                .unwrap_or("no detail");
            Err(format!("the service answered HTTP {status}: {message}"))
        }
    }
}

/// Forwards MCP lines between standard input/output and the remote service until the input ends.
pub fn run(target: &Target, input: impl BufRead, mut output: impl Write) -> Result<(), Error> {
    for line in input.lines() {
        let line = line?;
        let message = line.trim();
        if message.is_empty() {
            continue;
        }
        let reply = match target.send(message.as_bytes()) {
            Ok(Some(mut body)) => {
                while body.last().is_some_and(u8::is_ascii_whitespace) {
                    body.pop();
                }
                Some(body)
            }
            Ok(None) => None,
            Err(error) => {
                // Answer the request so the client shows why, instead of waiting for a reply.
                let request: Value = serde_json::from_str(message).unwrap_or(Value::Null);
                match request.get("id") {
                    Some(id) if !id.is_null() && request.get("method").is_some() => Some(
                        serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": id,
                            "error": {"code": -32000, "message": format!("remote LatticeLog: {error}")}}))
                        .map_err(std::io::Error::from)?,
                    ),
                    _ => {
                        eprintln!("remote LatticeLog: {error}");
                        None
                    }
                }
            }
        };
        if let Some(reply) = reply {
            output.write_all(&reply)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_name_the_service_or_its_endpoint() {
        let key = || "llk_x".to_owned();
        let target = Target::new("https://logs.example:7462", key(), None).unwrap();
        assert_eq!(
            (target.host.as_str(), target.port, target.path.as_str()),
            ("logs.example", 7462, "/mcp")
        );
        let target = Target::new("https://10.0.0.5:7462/mcp/", key(), None).unwrap();
        assert_eq!(
            (target.host.as_str(), target.path.as_str()),
            ("10.0.0.5", "/mcp")
        );
        let target = Target::new("https://[fd00::5]:7462", key(), None).unwrap();
        assert_eq!(target.authority(), "[fd00::5]:7462");
        assert_eq!(Target::new("https://host", key(), None).unwrap().port, 443);
        assert!(Target::new("http://host:7462", key(), None).is_err());
        assert!(Target::new("https://host:7462", String::new(), None).is_err());
        assert!(Target::new("https://host:7462", key(), Some("abc")).is_err());
        let pin = "ab".repeat(32);
        let target = Target::new("https://host:7462", key(), Some(&pin)).unwrap();
        assert_eq!(target.fingerprint.unwrap().len(), 95);
    }

    #[test]
    fn responses_map_to_replies_and_errors() {
        let ok = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(parse_response(ok).unwrap(), Some(b"{}".to_vec()));
        let accepted = b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(parse_response(accepted).unwrap(), None);
        let refused = b"HTTP/1.1 401 Unauthorized\r\n\r\n{\"error\":\"unauthorized\",\"message\":\"wrong key\"}";
        assert!(
            parse_response(refused)
                .unwrap_err()
                .contains("401: wrong key")
        );
    }
}
