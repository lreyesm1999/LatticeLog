//! A small S3 client for remote backups (ADR-0016): AWS Signature Version 4 over `ureq`, using the `hmac` and `sha2`
//! crates the server already has. Only what backups need: PUT, GET, HEAD, DELETE, ListObjectsV2 and bucket creation.
//!
//! Every request carries the SHA-256 of its body in `x-amz-content-sha256` (signed), so the server rejects a body that
//! changed in transit. Credentials never appear in errors, logs or `Debug` output.
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

pub struct Credentials {
    pub access_key: String,
    pub secret_key: String,
    pub session_token: Option<String>,
}

/// A bucket and key prefix on an S3-compatible endpoint.
pub struct Remote {
    /// `http` or `https`.
    scheme: String,
    /// Endpoint host, with the port when it is not the default.
    host: String,
    pub bucket: String,
    /// Key prefix without leading or trailing `/` (may be empty).
    pub prefix: String,
    pub region: String,
    path_style: bool,
    credentials: Credentials,
    agent: ureq::Agent,
}

impl fmt::Debug for Remote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Remote({})", self.describe())
    }
}

/// One object of a listing.
#[derive(Debug, Clone)]
pub struct Object {
    pub key: String,
    /// Seconds since the epoch, when the server gave a parsable `LastModified`.
    pub modified: Option<i64>,
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    super::hex(&Sha256::digest(bytes))
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any key length");
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// RFC 3986 encoding as SigV4 requires: unreserved characters stay, everything else is `%XX`; `/` stays in paths.
fn encode(text: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b'/' if keep_slash => out.push('/'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Signs a request (AWS Signature Version 4, service `s3`) and returns the `Authorization` header value.
///
/// `headers` must hold every header to sign, `host` and `x-amz-date` included; `path` is the decoded path.
pub fn authorization(
    credentials: &Credentials,
    region: &str,
    method: &str,
    path: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
    payload_sha256: &str,
) -> String {
    authorization_for(
        "s3",
        credentials,
        region,
        method,
        path,
        query,
        headers,
        payload_sha256,
    )
}

/// [`authorization`] for another AWS service (`kms`).
#[allow(clippy::too_many_arguments)] // the parts of a canonical request
pub fn authorization_for(
    service: &str,
    credentials: &Credentials,
    region: &str,
    method: &str,
    path: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
    payload_sha256: &str,
) -> String {
    let amz_date = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("x-amz-date"))
        .map(|(_, value)| *value)
        .expect("x-amz-date");
    let date = &amz_date[..8];
    let mut query: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (encode(k, false), encode(v, false)))
        .collect();
    query.sort();
    let canonical_query = query
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let mut canonical_headers: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| {
            (
                name.to_ascii_lowercase(),
                value.split_whitespace().collect::<Vec<_>>().join(" "),
            )
        })
        .collect();
    canonical_headers.sort();
    let signed_headers = canonical_headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let header_block: String = canonical_headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let canonical = format!(
        "{method}\n{}\n{canonical_query}\n{header_block}\n{signed_headers}\n{payload_sha256}",
        encode(path, true)
    );
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical.as_bytes())
    );
    let key = hmac(format!("AWS4{}", credentials.secret_key).as_bytes(), date);
    let key = hmac(&key, region);
    let key = hmac(&key, service);
    let key = hmac(&key, "aws4_request");
    let signature = super::hex(&hmac(&key, &to_sign));
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        credentials.access_key
    )
}

pub(super) fn amz_date(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    chrono::DateTime::from_timestamp(seconds, 0)
        .expect("valid time")
        .format("%Y%m%dT%H%M%SZ")
        .to_string()
}

/// Request body.
enum Payload<'a> {
    Empty,
    Bytes(&'a [u8]),
    /// A file and its SHA-256 (hex), computed by the caller.
    File(&'a Path, &'a str),
}

/// What went wrong, without credentials: HTTP status and the S3 error code when there is one.
fn s3_error(status: u16, body: &str, what: &str) -> io::Error {
    let code = tag(body, "Code").unwrap_or_default();
    let message = tag(body, "Message").unwrap_or_default();
    let kind = match status {
        404 => io::ErrorKind::NotFound,
        401 | 403 => io::ErrorKind::PermissionDenied,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(
        kind,
        format!("S3 {what}: HTTP {status} {code} {message}")
            .trim()
            .to_owned(),
    )
}

/// Text of the first `<name>` element (unescaped), for the small XML documents S3 returns.
fn tag(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&format!("</{name}>"))? + start;
    Some(unescape(&xml[start..end]))
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn transient(error: &io::Error) -> bool {
    !matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied | io::ErrorKind::InvalidData
    ) && !error.to_string().contains("HTTP 4")
}

impl Remote {
    /// `target` is `s3://bucket[/prefix]`. `endpoint` defaults to AWS (`https://s3.<region>.amazonaws.com`, virtual-host
    /// addressing); any other endpoint uses path-style addressing unless `path_style` says otherwise.
    pub fn new(
        target: &str,
        endpoint: Option<&str>,
        region: &str,
        path_style: Option<bool>,
        credentials: Credentials,
    ) -> io::Result<Self> {
        let invalid =
            |message: &str| io::Error::new(io::ErrorKind::InvalidInput, message.to_owned());
        let rest = target
            .strip_prefix("s3://")
            .ok_or_else(|| invalid("the remote backup target must look like s3://bucket/prefix"))?;
        let (bucket, prefix) = rest.split_once('/').unwrap_or((rest, ""));
        if bucket.is_empty()
            || !bucket
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        {
            return Err(invalid("invalid bucket name"));
        }
        let default_endpoint = format!("https://s3.{region}.amazonaws.com");
        let custom = endpoint.is_some();
        let endpoint = endpoint.unwrap_or(&default_endpoint).trim_end_matches('/');
        let (scheme, host) = endpoint
            .split_once("://")
            .filter(|(scheme, host)| {
                matches!(*scheme, "http" | "https") && !host.is_empty() && !host.contains('/')
            })
            .ok_or_else(|| invalid("the S3 endpoint must look like https://host[:port]"))?;
        let host = host
            .strip_suffix(":443")
            .filter(|_| scheme == "https")
            .or_else(|| host.strip_suffix(":80").filter(|_| scheme == "http"))
            .unwrap_or(host);
        if credentials.access_key.is_empty() || credentials.secret_key.is_empty() {
            return Err(invalid(
                "S3 credentials are missing (AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY)",
            ));
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(3600)))
            .build()
            .into();
        Ok(Self {
            scheme: scheme.into(),
            host: host.into(),
            bucket: bucket.into(),
            prefix: prefix.trim_matches('/').into(),
            region: region.into(),
            path_style: path_style.unwrap_or(custom),
            credentials,
            agent,
        })
    }

    /// `s3://bucket/prefix at endpoint`, safe to show.
    pub fn describe(&self) -> String {
        format!(
            "s3://{}/{} at {}://{}",
            self.bucket, self.prefix, self.scheme, self.host
        )
    }

    pub fn target(&self) -> String {
        format!("s3://{}/{}", self.bucket, self.prefix)
            .trim_end_matches('/')
            .to_owned()
    }

    /// Full key for a path under the prefix.
    pub fn key(&self, path: &str) -> String {
        if self.prefix.is_empty() {
            path.to_owned()
        } else {
            format!("{}/{path}", self.prefix)
        }
    }

    /// Host and path for a key (empty key: the bucket itself).
    fn location(&self, key: &str) -> (String, String) {
        if self.path_style {
            let path = if key.is_empty() {
                format!("/{}", self.bucket)
            } else {
                format!("/{}/{key}", self.bucket)
            };
            (self.host.clone(), path)
        } else {
            (format!("{}.{}", self.bucket, self.host), format!("/{key}"))
        }
    }

    /// Sends one signed request; returns the status and the response.
    fn send(
        &self,
        method: &str,
        key: &str,
        query: &[(&str, &str)],
        payload: &Payload,
        extra: &[(&str, &str)],
    ) -> io::Result<ureq::http::Response<ureq::Body>> {
        let (host, path) = self.location(key);
        let payload_sha256 = match payload {
            Payload::Empty => EMPTY_SHA256.to_owned(),
            Payload::Bytes(bytes) => sha256_hex(bytes),
            Payload::File(_, sha256) => (*sha256).to_owned(),
        };
        let date = amz_date(SystemTime::now());
        let mut headers = vec![
            ("host", host.as_str()),
            ("x-amz-content-sha256", payload_sha256.as_str()),
            ("x-amz-date", date.as_str()),
        ];
        if let Some(token) = &self.credentials.session_token {
            headers.push(("x-amz-security-token", token.as_str()));
        }
        // Extra headers (Range, storage class, copy source) are signed too.
        headers.extend(extra.iter().copied());
        let authorization = authorization(
            &self.credentials,
            &self.region,
            method,
            &path,
            query,
            &headers,
            &payload_sha256,
        );
        let mut url = format!("{}://{host}{}", self.scheme, encode(&path, true));
        if !query.is_empty() {
            let mut pairs: Vec<String> = query
                .iter()
                .map(|(k, v)| format!("{}={}", encode(k, false), encode(v, false)))
                .collect();
            pairs.sort();
            url.push('?');
            url.push_str(&pairs.join("&"));
        }
        let failed = |error: ureq::Error| {
            io::Error::other(format!("S3 {method} at {}://{host}: {error}", self.scheme))
        };
        macro_rules! signed {
            ($request:expr) => {{
                let mut request = $request
                    .header("Authorization", &authorization)
                    .header("x-amz-content-sha256", &payload_sha256)
                    .header("x-amz-date", &date);
                if let Some(token) = &self.credentials.session_token {
                    request = request.header("x-amz-security-token", token);
                }
                for (name, value) in extra {
                    request = request.header(*name, *value);
                }
                request
            }};
        }
        match (method, payload) {
            ("GET", _) => signed!(self.agent.get(&url)).call().map_err(failed),
            ("HEAD", _) => signed!(self.agent.head(&url)).call().map_err(failed),
            ("DELETE", _) => signed!(self.agent.delete(&url)).call().map_err(failed),
            ("PUT", Payload::Empty) => signed!(self.agent.put(&url)).send(&[][..]).map_err(failed),
            ("PUT", Payload::Bytes(bytes)) => {
                signed!(self.agent.put(&url)).send(*bytes).map_err(failed)
            }
            ("PUT", Payload::File(path, _)) => signed!(self.agent.put(&url))
                .send(File::open(path)?)
                .map_err(failed),
            _ => unreachable!("unsupported S3 request"),
        }
    }

    /// Like `send`, retrying connection errors and 5xx answers three times with a growing pause.
    fn request(
        &self,
        method: &str,
        key: &str,
        query: &[(&str, &str)],
        payload: &Payload,
        what: &str,
    ) -> io::Result<ureq::http::Response<ureq::Body>> {
        self.request_with(method, key, query, payload, &[], what)
    }

    /// [`Self::request`] with extra headers.
    fn request_with(
        &self,
        method: &str,
        key: &str,
        query: &[(&str, &str)],
        payload: &Payload,
        extra: &[(&str, &str)],
        what: &str,
    ) -> io::Result<ureq::http::Response<ureq::Body>> {
        let mut attempt = 0;
        loop {
            let result = self
                .send(method, key, query, payload, extra)
                .and_then(|mut response| {
                    let status = response.status().as_u16();
                    if (200..300).contains(&status)
                        || (status == 404 && matches!(method, "HEAD" | "DELETE"))
                    {
                        return Ok(response);
                    }
                    let body = response
                        .body_mut()
                        .with_config()
                        .limit(1 << 20)
                        .read_to_string()
                        .unwrap_or_default();
                    Err(s3_error(status, &body, what))
                });
            match result {
                Err(error) if attempt < 3 && transient(&error) => {
                    attempt += 1;
                    thread::sleep(Duration::from_millis(250 << attempt));
                }
                other => return other,
            }
        }
    }

    /// Uploads a file whose SHA-256 (hex) the caller has computed; the server checks it against the body.
    pub fn put_file(&self, key: &str, path: &Path, sha256: &str) -> io::Result<()> {
        self.request(
            "PUT",
            key,
            &[],
            &Payload::File(path, sha256),
            &format!("upload of {key}"),
        )
        .map(drop)
    }

    pub fn put_bytes(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        self.request(
            "PUT",
            key,
            &[],
            &Payload::Bytes(bytes),
            &format!("upload of {key}"),
        )
        .map(drop)
    }

    /// Uploads a file with extra headers (a storage class, `x-amz-meta-*` metadata).
    pub fn put_file_with(
        &self,
        key: &str,
        path: &Path,
        sha256: &str,
        extra: &[(&str, &str)],
    ) -> io::Result<()> {
        self.request_with(
            "PUT",
            key,
            &[],
            &Payload::File(path, sha256),
            extra,
            &format!("upload of {key}"),
        )
        .map(drop)
    }

    /// `length` bytes of an object from `offset` (an HTTP Range request). Fails unless exactly that many arrive.
    pub fn get_range(&self, key: &str, offset: u64, length: u64) -> io::Result<Vec<u8>> {
        if length == 0 {
            return Ok(Vec::new());
        }
        let range = format!("bytes={offset}-{}", offset + length - 1);
        let mut response = self.request_with(
            "GET",
            key,
            &[],
            &Payload::Empty,
            &[("range", range.as_str())],
            &format!("ranged read of {key}"),
        )?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(length.saturating_add(1))
            .read_to_vec()
            .map_err(|error| io::Error::other(format!("S3 ranged read of {key}: {error}")))?;
        // 206 is the range; a 200 carries the whole object, from which the range is cut.
        let body = match status {
            206 => body,
            _ => body
                .get(offset as usize..(offset + length) as usize)
                .map(<[u8]>::to_vec)
                .unwrap_or_default(),
        };
        if body.len() as u64 != length {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "S3 ranged read of {key}: {} bytes instead of {length}",
                    body.len()
                ),
            ));
        }
        Ok(body)
    }

    /// Moves an object to another storage class by copying it onto itself (CopyObject, metadata kept).
    pub fn set_storage_class(&self, key: &str, class: &str) -> io::Result<()> {
        let source = format!("/{}/{key}", self.bucket);
        let source = encode(&source, true);
        self.request_with(
            "PUT",
            key,
            &[],
            &Payload::Empty,
            &[
                ("x-amz-copy-source", source.as_str()),
                ("x-amz-metadata-directive", "COPY"),
                ("x-amz-storage-class", class),
            ],
            &format!("storage class change of {key}"),
        )
        .map(drop)
    }

    /// Size of an object, or `None` when it does not exist.
    pub fn head(&self, key: &str) -> io::Result<Option<u64>> {
        let response = self.request(
            "HEAD",
            key,
            &[],
            &Payload::Empty,
            &format!("check of {key}"),
        )?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        let size = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| io::Error::other(format!("S3 check of {key}: no Content-Length")))?;
        Ok(Some(size))
    }

    /// Streams an object into `output`; returns its length and SHA-256. Fails as soon as more than `limit` bytes
    /// arrive, so a remote that sends more than the manifest says cannot fill the disk.
    pub fn get_to(
        &self,
        key: &str,
        output: &mut dyn Write,
        limit: u64,
    ) -> io::Result<(u64, String)> {
        let response = self.request(
            "GET",
            key,
            &[],
            &Payload::Empty,
            &format!("download of {key}"),
        )?;
        let mut reader = response.into_body().into_reader();
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1 << 16];
        let mut total = 0;
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            total += read as u64;
            if total > limit {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "download of {key}: larger than the {limit} bytes its manifest declares"
                    ),
                ));
            }
            hash.update(&buffer[..read]);
            output.write_all(&buffer[..read])?;
        }
        output.flush()?;
        Ok((total, super::hex(&hash.finalize())))
    }

    pub fn get_bytes(&self, key: &str) -> io::Result<Vec<u8>> {
        let mut response = self.request(
            "GET",
            key,
            &[],
            &Payload::Empty,
            &format!("download of {key}"),
        )?;
        response
            .body_mut()
            .with_config()
            .limit(64 << 20)
            .read_to_vec()
            .map_err(|error| io::Error::other(format!("S3 download of {key}: {error}")))
    }

    /// Deletes an object; a missing one is not an error.
    pub fn delete(&self, key: &str) -> io::Result<()> {
        self.request(
            "DELETE",
            key,
            &[],
            &Payload::Empty,
            &format!("deletion of {key}"),
        )
        .map(drop)
    }

    /// Every object whose key starts with `prefix` (ListObjectsV2, following continuation tokens).
    pub fn list(&self, prefix: &str) -> io::Result<Vec<Object>> {
        let mut objects = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut query = vec![("list-type", "2"), ("prefix", prefix)];
            if let Some(token) = &token {
                query.push(("continuation-token", token.as_str()));
            }
            let mut response = self.request(
                "GET",
                "",
                &query,
                &Payload::Empty,
                &format!("listing of {prefix}"),
            )?;
            let body = response
                .body_mut()
                .with_config()
                .limit(64 << 20)
                .read_to_string()
                .map_err(|error| io::Error::other(format!("S3 listing of {prefix}: {error}")))?;
            for item in body.split("<Contents>").skip(1) {
                let item = item.split("</Contents>").next().unwrap_or_default();
                let key =
                    tag(item, "Key").ok_or_else(|| io::Error::other("S3 listing without Key"))?;
                let modified = tag(item, "LastModified")
                    .and_then(|text| chrono::DateTime::parse_from_rfc3339(&text).ok())
                    .map(|time| time.timestamp());
                objects.push(Object { key, modified });
            }
            if tag(&body, "IsTruncated").as_deref() == Some("true") {
                token = Some(
                    tag(&body, "NextContinuationToken")
                        .ok_or_else(|| io::Error::other("S3 listing truncated without a token"))?,
                );
            } else {
                return Ok(objects);
            }
        }
    }

    /// Creates the bucket; an existing bucket owned by these credentials is fine.
    pub fn create_bucket(&self) -> io::Result<()> {
        let body = if self.region == "us-east-1" {
            String::new()
        } else {
            format!(
                "<CreateBucketConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><LocationConstraint>{}</LocationConstraint></CreateBucketConfiguration>",
                self.region
            )
        };
        match self.request(
            "PUT",
            "",
            &[],
            &Payload::Bytes(body.as_bytes()),
            "bucket creation",
        ) {
            Ok(_) => Ok(()),
            Err(error)
                if error.to_string().contains("BucketAlreadyOwnedByYou")
                    || error.to_string().contains("BucketAlreadyExists") =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples of the AWS documentation, "Signature Calculations for the Authorization Header: Transferring
    /// Payload in a Single Chunk (AWS Signature Version 4)", Amazon S3 API reference.
    fn example() -> Credentials {
        Credentials {
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            session_token: None,
        }
    }

    fn signature(header: &str) -> &str {
        header.rsplit("Signature=").next().unwrap()
    }

    #[test]
    fn aws_example_get_object() {
        let header = authorization(
            &example(),
            "us-east-1",
            "GET",
            "/test.txt",
            &[],
            &[
                ("Host", "examplebucket.s3.amazonaws.com"),
                ("Range", "bytes=0-9"),
                ("x-amz-content-sha256", EMPTY_SHA256),
                ("x-amz-date", "20130524T000000Z"),
            ],
            EMPTY_SHA256,
        );
        assert_eq!(
            signature(&header),
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert!(header.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, "
        ));
    }

    #[test]
    fn aws_example_put_object() {
        let payload = sha256_hex(b"Welcome to Amazon S3.");
        assert_eq!(
            payload,
            "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072"
        );
        let header = authorization(
            &example(),
            "us-east-1",
            "PUT",
            "/test$file.text",
            &[],
            &[
                ("Host", "examplebucket.s3.amazonaws.com"),
                ("Date", "Fri, 24 May 2013 00:00:00 GMT"),
                ("x-amz-date", "20130524T000000Z"),
                ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
                ("x-amz-content-sha256", &payload),
            ],
            &payload,
        );
        assert_eq!(
            signature(&header),
            "98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"
        );
    }

    #[test]
    fn aws_example_get_bucket_lifecycle() {
        let header = authorization(
            &example(),
            "us-east-1",
            "GET",
            "/",
            &[("lifecycle", "")],
            &[
                ("Host", "examplebucket.s3.amazonaws.com"),
                ("x-amz-date", "20130524T000000Z"),
                ("x-amz-content-sha256", EMPTY_SHA256),
            ],
            EMPTY_SHA256,
        );
        assert_eq!(
            signature(&header),
            "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"
        );
    }

    #[test]
    fn aws_example_list_objects() {
        let header = authorization(
            &example(),
            "us-east-1",
            "GET",
            "/",
            &[("prefix", "J"), ("max-keys", "2")],
            &[
                ("Host", "examplebucket.s3.amazonaws.com"),
                ("x-amz-date", "20130524T000000Z"),
                ("x-amz-content-sha256", EMPTY_SHA256),
            ],
            EMPTY_SHA256,
        );
        assert_eq!(
            signature(&header),
            "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
        );
    }

    #[test]
    fn targets_and_endpoints() {
        let credentials = || Credentials {
            access_key: "a".into(),
            secret_key: "b".into(),
            session_token: None,
        };
        let aws = Remote::new("s3://logs/prod/eu", None, "eu-west-1", None, credentials()).unwrap();
        assert_eq!(
            aws.location("x/y"),
            ("logs.s3.eu-west-1.amazonaws.com".into(), "/x/y".into())
        );
        assert_eq!(aws.key("ns/objects/1"), "prod/eu/ns/objects/1");
        let local = Remote::new(
            "s3://logs",
            Some("http://seaweed:8333/"),
            "us-east-1",
            None,
            credentials(),
        )
        .unwrap();
        assert_eq!(
            local.location("k"),
            ("seaweed:8333".into(), "/logs/k".into())
        );
        assert_eq!(local.key("k"), "k");
        assert!(!format!("{local:?}").contains('b'), "no secret in Debug");
        assert!(Remote::new("logs", None, "us-east-1", None, credentials()).is_err());
        assert!(Remote::new("s3://Logs", None, "us-east-1", None, credentials()).is_err());
        assert!(
            Remote::new(
                "s3://logs",
                Some("ftp://x"),
                "us-east-1",
                None,
                credentials()
            )
            .is_err()
        );
        let missing = Credentials {
            access_key: String::new(),
            secret_key: String::new(),
            session_token: None,
        };
        assert!(Remote::new("s3://logs", None, "us-east-1", None, missing).is_err());
    }

    #[test]
    fn xml_listing_fields() {
        let xml = "<ListBucketResult><IsTruncated>true</IsTruncated><Contents><Key>a&amp;b</Key><Size>3</Size></Contents><NextContinuationToken>t</NextContinuationToken></ListBucketResult>";
        assert_eq!(tag(xml, "Key").unwrap(), "a&b");
        assert_eq!(tag(xml, "NextContinuationToken").unwrap(), "t");
        let error = s3_error(
            403,
            "<Error><Code>SignatureDoesNotMatch</Code><Message>no</Message></Error>",
            "upload",
        );
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("SignatureDoesNotMatch"));
    }
}
