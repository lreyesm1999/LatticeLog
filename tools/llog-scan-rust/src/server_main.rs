use llog_scan::server::{self, RunOptions};
use std::{
    env,
    ffi::OsString,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
};

const USAGE: &str = "usage: latticelog-server [serve] --data <path> --tokens <path> [--listen <url>] [--cert <pfx>] [--backup-dir <path>] [--archive-dir <path>] [--encryption-key-file <path>] [--remote-backup s3://bucket/prefix] [--metrics-anonymous] [--replicate-to <url> [--replicated-ack-timeout 10s] | --replica] [--allow-insecure-http] [--max-readers 8]\n       latticelog-server hash-token <secret>\n       latticelog-server admin <command> ...   (latticelog-server admin help)\n       latticelog-server verify-backup <backup-dir> [--key-file <path>]\n       latticelog-server restore --backup <backup-dir> --data <data-dir> --ns <namespace> [--key-file <path>] [--allow-plaintext]\n       latticelog-server restore --remote-backup s3://bucket/prefix --backup <name> [--from <namespace>] --data <data-dir> --ns <namespace> [--key-file <path>] [--allow-plaintext]\n       latticelog-server keygen <key-file> [--rotate]\n       latticelog-server ha rejoin --data <data-dir>   (server stopped: a replaced primary becomes an empty replica)\n       latticelog-server decrypt --key-file <path> <encrypted-file> <output-file>\n       latticelog-server remote check [--create-bucket] | list <namespace>   [--remote-backup s3://bucket/prefix]\n(environment: LATTICELOG_ENCRYPTION_KEY_FILE; LATTICELOG_REMOTE_BACKUP, LATTICELOG_S3_ENDPOINT, LATTICELOG_S3_REGION,\n LATTICELOG_S3_PATH_STYLE, AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY, AWS_SESSION_TOKEN)";

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|arg| arg == "hash-token") {
        args.next();
        return hash_token(args);
    }
    if args.peek().is_some_and(|arg| arg == "admin") {
        args.next();
        let items: Vec<String> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
        if items
            .first()
            .is_none_or(|first| first == "help" || first == "--help")
        {
            println!("{}", server::admin_cli::USAGE);
            return Ok(());
        }
        return server::admin_cli::run(items.into_iter());
    }
    if args.peek().is_some_and(|arg| arg == "verify-backup") {
        args.next();
        let (mut dir, mut key) = (None, key_file_env());
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--key-file") => key = Some(PathBuf::from(args.next().ok_or_else(input)?)),
                _ if dir.is_none() => dir = Some(PathBuf::from(arg)),
                _ => return Err(input()),
            }
        }
        return server::admin_cli::verify_backup(&dir.ok_or_else(input)?, key.as_deref());
    }
    if args.peek().is_some_and(|arg| arg == "remote") {
        args.next();
        return server::admin_cli::remote(
            args.map(|arg| arg.to_string_lossy().into_owned()).collect(),
        );
    }
    if args.peek().is_some_and(|arg| arg == "ha") {
        args.next();
        let items: Vec<String> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
        return match items.as_slice() {
            [verb, flag, data] if verb == "rejoin" && flag == "--data" => {
                let report = server::ha_rejoin(&PathBuf::from(data))?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(io::Error::other)?
                );
                Ok(())
            }
            _ => Err(input()),
        };
    }
    if args.peek().is_some_and(|arg| arg == "keygen") {
        args.next();
        let (mut path, mut rotate) = (None, false);
        for arg in args {
            match arg.to_str() {
                Some("--rotate") => rotate = true,
                _ if path.is_none() => path = Some(PathBuf::from(arg)),
                _ => return Err(input()),
            }
        }
        return server::admin_cli::keygen(&path.ok_or_else(input)?, rotate);
    }
    if args.peek().is_some_and(|arg| arg == "decrypt") {
        args.next();
        let (mut key, mut files) = (key_file_env(), Vec::new());
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--key-file") => key = Some(PathBuf::from(args.next().ok_or_else(input)?)),
                _ => files.push(PathBuf::from(arg)),
            }
        }
        let [from, to] = <[PathBuf; 2]>::try_from(files).map_err(|_| input())?;
        return server::admin_cli::decrypt(&key.ok_or_else(input)?, &from, &to);
    }
    if args.peek().is_some_and(|arg| arg == "restore") {
        args.next();
        let (mut backup, mut data, mut ns, mut key) = (None, None, None, key_file_env());
        let (mut remote, mut from, mut allow_plaintext) = (None, None, false);
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--allow-plaintext") => allow_plaintext = true,
                Some("--remote-backup") => remote = Some(string_arg(&mut args)?),
                Some("--from") => from = Some(string_arg(&mut args)?),
                Some("--key-file") => key = Some(PathBuf::from(args.next().ok_or_else(input)?)),
                Some("--backup") => backup = Some(PathBuf::from(args.next().ok_or_else(input)?)),
                Some("--data") => data = Some(PathBuf::from(args.next().ok_or_else(input)?)),
                Some("--ns") => ns = Some(string_arg(&mut args)?),
                _ => return Err(input()),
            }
        }
        let ns = ns.ok_or_else(input)?;
        let from = from.unwrap_or_else(|| ns.clone());
        return server::admin_cli::restore(
            &backup.ok_or_else(input)?,
            &data.ok_or_else(input)?,
            &ns,
            key.as_deref(),
            remote.as_deref().map(|target| (target, from.as_str())),
            allow_plaintext,
        );
    }
    if args.peek().is_some_and(|arg| arg == "serve") {
        args.next();
    } else if env::var_os("LATTICELOG_PILOT_TOKEN").is_some()
        && args
            .peek()
            .is_some_and(|arg| !arg.to_string_lossy().starts_with('-'))
    {
        return legacy_run(args);
    }
    let mut data = env::var_os("LATTICELOG_DATA").map(PathBuf::from);
    let mut tokens = env::var_os("LATTICELOG_TOKENS").map(PathBuf::from);
    let mut listener =
        env::var("LATTICELOG_LISTEN").unwrap_or_else(|_| "http://127.0.0.1:7400".into());
    let mut cert = env::var_os("LATTICELOG_CERT").map(PathBuf::from);
    let mut backup = env::var_os("LATTICELOG_BACKUP_DIR").map(PathBuf::from);
    let mut archive = env::var_os("LATTICELOG_ARCHIVE_DIR").map(PathBuf::from);
    let mut encryption_key = key_file_env();
    let mut remote_backup = env::var("LATTICELOG_REMOTE_BACKUP")
        .ok()
        .filter(|value| !value.is_empty());
    let mut replica = env::var("LATTICELOG_REPLICATE_TO").ok();
    let mut options = RunOptions {
        allow_insecure_http: env::var("LATTICELOG_ALLOW_INSECURE_HTTP").as_deref() == Ok("1"),
        replica: env::var("LATTICELOG_REPLICA").as_deref() == Ok("1"),
        ..RunOptions::default()
    };
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data") => data = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--tokens") => tokens = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--listen") => listener = string_arg(&mut args)?,
            Some("--cert") => cert = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--max-readers") => {
                options.readers = string_arg(&mut args)?.parse().map_err(|_| input())?
            }
            Some("--stdin-shutdown") => options.stdin_shutdown = true,
            Some("--backup-dir") => backup = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--archive-dir") => archive = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--remote-backup") => remote_backup = Some(string_arg(&mut args)?),
            Some("--encryption-key-file") => {
                encryption_key = Some(PathBuf::from(args.next().ok_or_else(input)?))
            }
            Some("--replicate-to") => replica = Some(string_arg(&mut args)?),
            Some("--replica") => options.replica = true,
            Some("--replicated-ack-timeout") => {
                options.replicated_ack_timeout = duration(&string_arg(&mut args)?)?
            }
            Some("--metrics-anonymous") => options.metrics_anonymous = true,
            Some("--allow-insecure-http") => options.allow_insecure_http = true,
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(input()),
        }
    }
    let (listen, tls) = address(&listener)?;
    options.data = data.ok_or_else(input)?;
    options.tokens = tokens.ok_or_else(input)?;
    options.listen = listen;
    options.backup_dir = backup;
    options.archive_dir = archive;
    options.encryption_key_file = encryption_key;
    options.remote_backup = remote_backup;
    if tls {
        options.certificate = Some((
            cert.ok_or_else(|| io::Error::other("HTTPS requires --cert or LATTICELOG_CERT"))?,
            env::var("LATTICELOG_CERT_PASSWORD").unwrap_or_default(),
        ));
    }
    if let Some(target) = replica {
        let token = env::var("LATTICELOG_REPLICA_TOKEN")
            .ok()
            .filter(|token| !token.is_empty())
            .ok_or_else(|| io::Error::other("LATTICELOG_REPLICA_TOKEN is required"))?;
        options.replica_target = Some((target, token));
    }
    server::run_with_file(options)
}

/// `10s`, `500ms` or `2m`.
fn duration(text: &str) -> io::Result<std::time::Duration> {
    let (number, unit) = text
        .find(|c: char| !c.is_ascii_digit())
        .map_or((text, "s"), |at| text.split_at(at));
    let value: u64 = number.parse().map_err(|_| input())?;
    let millis = match unit {
        "ms" => value,
        "s" => value * 1000,
        "m" => value * 60_000,
        _ => return Err(input()),
    };
    if millis == 0 {
        return Err(input());
    }
    Ok(std::time::Duration::from_millis(millis))
}

fn key_file_env() -> Option<PathBuf> {
    env::var_os("LATTICELOG_ENCRYPTION_KEY_FILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn address(value: &str) -> io::Result<(SocketAddr, bool)> {
    let (host_port, tls) = if let Some(remainder) = value.strip_prefix("https://") {
        (remainder, true)
    } else {
        (value.strip_prefix("http://").unwrap_or(value), false)
    };
    let host_port = host_port.strip_suffix('/').unwrap_or(host_port);
    if let Ok(socket) = host_port.parse() {
        return Ok((socket, tls));
    }
    if let Some(port) = host_port
        .strip_prefix("localhost:")
        .and_then(|x| x.parse().ok())
    {
        return Ok((SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port), tls));
    }
    Err(io::Error::other(
        "listen must specify an IP address or localhost and a port",
    ))
}

fn hash_token(mut args: impl Iterator<Item = OsString>) -> io::Result<()> {
    use sha2::{Digest, Sha256};
    let bearer = string_arg(&mut args)?;
    if bearer.is_empty() || args.next().is_some() {
        return Err(input());
    }
    println!("{}", hex_digest(&Sha256::digest(bearer), false));
    Ok(())
}

fn legacy_run(mut args: impl Iterator<Item = OsString>) -> io::Result<()> {
    let data = PathBuf::from(args.next().ok_or_else(input)?);
    let namespace = string_arg(&mut args)?;
    let readers = string_arg(&mut args)?.parse().map_err(|_| input())?;
    if args.next().is_some() {
        return Err(input());
    }
    let token = env::var("LATTICELOG_PILOT_TOKEN").map_err(|_| input())?;
    server::run(&data, namespace, token, readers)
}

fn input() -> io::Error {
    io::Error::other(USAGE)
}

fn string_arg(args: &mut impl Iterator<Item = OsString>) -> io::Result<String> {
    args.next()
        .and_then(|arg| arg.into_string().ok())
        .ok_or_else(input)
}

/// A digest as hex text (sha2 0.11 digests no longer implement `LowerHex`/`UpperHex`).
fn hex_digest(bytes: &[u8], upper: bool) -> String {
    bytes
        .iter()
        .map(|b| {
            if upper {
                format!("{b:02X}")
            } else {
                format!("{b:02x}")
            }
        })
        .collect()
}
