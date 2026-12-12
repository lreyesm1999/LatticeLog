use llog_scan::server::{
    self, RunOptions,
    config::{self, TlsMode},
    tls,
};
use std::{
    env,
    ffi::OsString,
    fs, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
};

/// The version this build reports: the release tag's when the release workflow sets `LATTICELOG_VERSION`.
const VERSION: &str = match option_env!("LATTICELOG_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

const USAGE: &str = "usage: latticelog-server [serve] --data <path> [--config <server.toml>] [--tokens <path>] [--listen <url>]\n         [--tls self-signed|pem|pfx|off] [--tls-name <dns-or-ip>]... [--tls-cert <pem> --tls-key <pem>] [--cert <pfx>] [--backup-dir <path>] [--archive-dir <path>] [--encryption-key-file <path>] [--encrypt-data [--key-command <cmd> | --kms vault-transit://mount/key | aws-kms://key]] [--remote-backup s3://bucket/prefix] [--tier-storage s3://bucket/prefix [--tier-cache-mb 1024]] [--metrics-anonymous] [--replicate-to <url> [--replicated-ack-timeout 10s] | --replica [--auto-failover]] [--witness <url> [--lease-ttl 10s]] [--witness-server] [--allow-insecure-http] [--max-readers 8]\n       latticelog-server init | setup-code | doctor | status | healthcheck | config validate | install | uninstall\n                         | start | stop | restart | logs      (latticelog-server init --help)\n       latticelog-server hash-token <secret>\n       latticelog-server admin <command> ...   (latticelog-server admin help)\n       latticelog-server verify-backup <backup-dir> [--key-file <path>]\n       latticelog-server restore --backup <backup-dir> --data <data-dir> --ns <namespace> [--key-file <path>] [--allow-plaintext]\n       latticelog-server restore --remote-backup s3://bucket/prefix --backup <name> [--from <namespace>] --data <data-dir> --ns <namespace> [--key-file <path>] [--allow-plaintext]\n       latticelog-server keygen <key-file> [--rotate]\n       latticelog-server ha rejoin --data <data-dir>   (server stopped: a replaced primary becomes an empty replica)\n       latticelog-server decrypt --key-file <path> <encrypted-file> <output-file>\n       latticelog-server remote check [--create-bucket] | list <namespace>   [--remote-backup s3://bucket/prefix]\n(environment: LATTICELOG_DATA, LATTICELOG_CONFIG, LATTICELOG_LISTEN, LATTICELOG_TLS, LATTICELOG_TLS_NAMES,\n LATTICELOG_TLS_CERT, LATTICELOG_TLS_KEY, LATTICELOG_CERT, LATTICELOG_CERT_PASSWORD; LATTICELOG_ENCRYPTION_KEY_FILE, LATTICELOG_ENCRYPT_DATA, LATTICELOG_KEY_COMMAND, LATTICELOG_KMS,
 VAULT_ADDR, VAULT_TOKEN, VAULT_NAMESPACE, LATTICELOG_KMS_REGION, LATTICELOG_KMS_ENDPOINT; LATTICELOG_TIER_STORAGE, LATTICELOG_TIER_CACHE_MB; LATTICELOG_REMOTE_BACKUP, LATTICELOG_S3_ENDPOINT, LATTICELOG_S3_REGION,\n LATTICELOG_S3_PATH_STYLE, LATTICELOG_WITNESS, LATTICELOG_WITNESS_TOKEN, AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY, AWS_SESSION_TOKEN;\n each secret also as NAME_FILE)";

fn main() -> io::Result<()> {
    secrets_from_files()?;
    let all: Vec<OsString> = env::args_os().skip(1).collect();
    let mut args = all.clone().into_iter().peekable();
    if args
        .peek()
        .is_some_and(|arg| arg == "--version" || arg == "version")
    {
        println!("latticelog-server {VERSION}");
        return Ok(());
    }
    if let Some(command) = args.peek().and_then(|arg| arg.to_str()).map(str::to_owned)
        && command != "serve"
    {
        let rest: Vec<String> = all[1..]
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        if let Some(code) = server::manage::run(&command, rest) {
            std::process::exit(code);
        }
    }
    if args.peek().is_some_and(|arg| arg == "service-run") {
        args.next();
        return service_run(args.collect());
    }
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
    serve(args, supervisor())
}

/// What starts this process again when it exits for a restart from the console: systemd (it sets `INVOCATION_ID`
/// for its units), or a deployment that says so with `LATTICELOG_SUPERVISED=1` (a container with a restart policy).
fn supervisor() -> Option<&'static str> {
    if env::var("LATTICELOG_SUPERVISED").as_deref() == Ok("1") {
        Some("declared")
    } else if env_text("INVOCATION_ID").is_some() && cfg!(target_os = "linux") {
        Some("systemd")
    } else {
        None
    }
}

/// `latticelog-server service-run --data <dir> [serve options]`: what the Windows service runs (winsvc.rs).
fn service_run(args: Vec<OsString>) -> io::Result<()> {
    #[cfg(windows)]
    {
        let data = args
            .iter()
            .position(|arg| arg == "--data")
            .and_then(|at| args.get(at + 1))
            .map(PathBuf::from)
            .or_else(|| env::var_os("LATTICELOG_DATA").map(PathBuf::from))
            .ok_or_else(|| io::Error::other("service-run needs --data <dir>"))?;
        server::winsvc::dispatch(
            data,
            Box::new(move || serve(args.into_iter(), Some("windows-service"))),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "service-run is for the Windows service; on Linux see `latticelog-server install`",
        ))
    }
}

fn serve(
    mut args: impl Iterator<Item = OsString>,
    supervisor: Option<&'static str>,
) -> io::Result<()> {
    let mut data = env::var_os("LATTICELOG_DATA").map(PathBuf::from);
    let mut config_path = env_path("LATTICELOG_CONFIG");
    let mut tokens = env_path("LATTICELOG_TOKENS");
    let mut listener = env_text("LATTICELOG_LISTEN");
    let mut cert = env_path("LATTICELOG_CERT");
    let mut tls_cert = env_path("LATTICELOG_TLS_CERT");
    let mut tls_key = env_path("LATTICELOG_TLS_KEY");
    let tls_env = env_text("LATTICELOG_TLS");
    let mut tls_flag = None;
    let mut names: Vec<String> = env_text("LATTICELOG_TLS_NAMES")
        .map(|list| list.split(',').map(|name| name.trim().to_owned()).collect())
        .unwrap_or_default();
    let mut backup = env_path("LATTICELOG_BACKUP_DIR");
    let mut archive = env_path("LATTICELOG_ARCHIVE_DIR");
    let mut encryption_key = key_file_env();
    let mut remote_backup = env_text("LATTICELOG_REMOTE_BACKUP");
    let mut encrypt_data = env::var("LATTICELOG_ENCRYPT_DATA").as_deref() == Ok("1");
    let mut key_command = env_text("LATTICELOG_KEY_COMMAND");
    let mut kms = env_text("LATTICELOG_KMS");
    let mut tier_storage = env_text("LATTICELOG_TIER_STORAGE");
    let mut tier_cache_mb: Option<u64> =
        env_text("LATTICELOG_TIER_CACHE_MB").and_then(|text| text.parse().ok());
    let mut replica = env_text("LATTICELOG_REPLICATE_TO");
    let mut ack_timeout = None;
    let mut witness = env_text("LATTICELOG_WITNESS");
    let mut readers = None;
    let mut options = RunOptions {
        allow_insecure_http: env::var("LATTICELOG_ALLOW_INSECURE_HTTP").as_deref() == Ok("1"),
        replica: env::var("LATTICELOG_REPLICA").as_deref() == Ok("1"),
        metrics_anonymous: env::var("LATTICELOG_METRICS_ANONYMOUS").as_deref() == Ok("1"),
        ..RunOptions::default()
    };
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data") => data = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--config") => config_path = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--tokens") => tokens = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--listen") => listener = Some(string_arg(&mut args)?),
            Some("--cert") => cert = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--tls") => tls_flag = Some(string_arg(&mut args)?),
            Some("--tls-cert") => tls_cert = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--tls-key") => tls_key = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--tls-name") => names.push(string_arg(&mut args)?),
            Some("--max-readers") => {
                readers = Some(string_arg(&mut args)?.parse().map_err(|_| input())?)
            }
            Some("--stdin-shutdown") => options.stdin_shutdown = true,
            Some("--backup-dir") => backup = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--archive-dir") => archive = Some(PathBuf::from(args.next().ok_or_else(input)?)),
            Some("--remote-backup") => remote_backup = Some(string_arg(&mut args)?),
            Some("--encryption-key-file") => {
                encryption_key = Some(PathBuf::from(args.next().ok_or_else(input)?))
            }
            Some("--encrypt-data") => encrypt_data = true,
            Some("--key-command") => key_command = Some(string_arg(&mut args)?),
            Some("--kms") => kms = Some(string_arg(&mut args)?),
            Some("--tier-storage") => tier_storage = Some(string_arg(&mut args)?),
            Some("--tier-cache-mb") => {
                tier_cache_mb = Some(string_arg(&mut args)?.parse().map_err(|_| input())?)
            }
            Some("--replicate-to") => replica = Some(string_arg(&mut args)?),
            Some("--replica") => options.replica = true,
            Some("--witness") => witness = Some(string_arg(&mut args)?),
            Some("--witness-server") => options.witness_server = true,
            Some("--auto-failover") => options.auto_failover = true,
            Some("--lease-ttl") => options.lease_ttl = duration(&string_arg(&mut args)?)?,
            Some("--replicated-ack-timeout") => {
                ack_timeout = Some(duration(&string_arg(&mut args)?)?)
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
    let data = data.ok_or_else(|| {
        io::Error::other(format!(
            "--data <dir> (or LATTICELOG_DATA) is required\n{USAGE}"
        ))
    })?;
    // The configuration file fills what the command line and the environment left unset.
    let config_path = config_path.unwrap_or_else(|| data.join(config::FILE));
    let file = config::load(&config_path)?.unwrap_or_default();
    // What the console cannot change while it is set here (server_config.rs).
    let overridden: std::collections::BTreeSet<String> = [
        ("backup_dir", backup.is_some()),
        ("archive_dir", archive.is_some()),
        ("remote_backup", remote_backup.is_some()),
        ("tier_storage", tier_storage.is_some()),
        ("tier_cache_mb", tier_cache_mb.is_some()),
        ("s3_endpoint", env_text("LATTICELOG_S3_ENDPOINT").is_some()),
        (
            "s3_region",
            env_text("LATTICELOG_S3_REGION").is_some() || env_text("AWS_REGION").is_some(),
        ),
        (
            "s3_path_style",
            env_text("LATTICELOG_S3_PATH_STYLE").is_some(),
        ),
        ("replicate_to", replica.is_some()),
        ("replica", options.replica),
        ("replicated_ack_timeout", ack_timeout.is_some()),
    ]
    .into_iter()
    .filter(|(_, set)| *set)
    .map(|(key, _)| key.to_owned())
    .collect();
    // The file's S3 service settings become the environment the S3 client reads, unless it is set; then the secret
    // store fills the secrets the environment does not give. Before any server thread starts (on Windows, the service
    // thread runs this while the main thread waits in the service dispatcher).
    if let Some(s3) = &file.s3 {
        for (name, value) in [
            ("LATTICELOG_S3_ENDPOINT", s3.endpoint.clone()),
            ("LATTICELOG_S3_REGION", s3.region.clone()),
            (
                "LATTICELOG_S3_PATH_STYLE",
                s3.path_style
                    .map(|on| if on { "1" } else { "0" }.to_owned()),
            ),
        ] {
            if let Some(value) = value
                && env_text(name).is_none()
                && (name != "LATTICELOG_S3_REGION" || env_text("AWS_REGION").is_none())
            {
                // SAFETY: see above.
                unsafe { env::set_var(name, value) };
            }
        }
    }
    server::secrets::load(&data)?;
    let at = |path: PathBuf| config::resolve(&data, &path);
    let tokens = tokens.or(file.tokens.clone().map(at));
    let listener = listener
        .or(file.listen.clone())
        .unwrap_or_else(|| "http://127.0.0.1:7400".into());
    options.backup_dir = backup.or(file.backup_dir.clone().map(at));
    options.archive_dir = archive.or(file.archive_dir.clone().map(at));
    options.encryption_key_file = encryption_key.or(file.encryption_key_file.clone().map(at));
    options.remote_backup = remote_backup.or(file.remote_backup.clone());
    options.encrypt_data = encrypt_data || file.encrypt_data.unwrap_or(false);
    options.key_command = key_command.or(file.key_command.clone());
    options.kms = kms.or(file.kms.clone());
    options.tier_storage = tier_storage.or(file.tier_storage.clone());
    options.tier_cache_mb = tier_cache_mb
        .or(file.tier_cache_mb)
        .unwrap_or(options.tier_cache_mb);
    options.metrics_anonymous |= file.metrics_anonymous.unwrap_or(false);
    options.allow_insecure_http |= file.allow_insecure_http.unwrap_or(false);
    options.readers = readers.or(file.max_readers).unwrap_or(options.readers);
    options.replica |= file.replica.unwrap_or(false);
    let replica = replica.or(file.replicate_to.clone());
    if replica.is_some() && options.replica {
        return Err(io::Error::other(
            "a server replicates to a replica (--replicate-to, replicate_to) or is one (--replica, replica), not both",
        ));
    }
    if let Some(timeout) = ack_timeout.or(match &file.replicated_ack_timeout {
        Some(text) => Some(config::duration(text).ok_or_else(|| {
            io::Error::other("replicated_ack_timeout is a duration such as 10s, 500ms or 2m")
        })?),
        None => None,
    }) {
        options.replicated_ack_timeout = timeout;
    }
    let running = server::server_config::Managed {
        backup_dir: options
            .backup_dir
            .as_ref()
            .map(|path| path.display().to_string()),
        archive_dir: options
            .archive_dir
            .as_ref()
            .map(|path| path.display().to_string()),
        remote_backup: options.remote_backup.clone(),
        tier_storage: options.tier_storage.clone(),
        tier_cache_mb: Some(options.tier_cache_mb),
        s3_endpoint: env_text("LATTICELOG_S3_ENDPOINT"),
        s3_region: env_text("LATTICELOG_S3_REGION").or_else(|| env_text("AWS_REGION")),
        s3_path_style: match env_text("LATTICELOG_S3_PATH_STYLE").as_deref() {
            Some("1" | "true") => Some(true),
            Some("0" | "false") => Some(false),
            _ => None,
        },
        replicate_to: replica.clone(),
        replica: Some(options.replica),
        replicated_ack_timeout: Some(format!("{}ms", options.replicated_ack_timeout.as_millis())),
    }
    .effect(&data);
    options.config = Some(server::server_config::Context {
        path: config_path,
        running,
        overridden,
        supervisor,
    });
    let (listen, https) = address(&listener)?;
    let file_tls = file.tls.clone().unwrap_or_default();
    let parse = |text: String| {
        TlsMode::parse(&text).ok_or_else(|| {
            io::Error::other("TLS mode (--tls, LATTICELOG_TLS) is self-signed, pem, pfx or off")
        })
    };
    // --tls first; then a certificate given by option or environment (it wins over a default LATTICELOG_TLS, such
    // as the image's self-signed); then LATTICELOG_TLS; then the file.
    let mode = match (tls_flag, tls_env) {
        (Some(text), _) => Some(parse(text)?),
        _ if tls_cert.is_some() => Some(TlsMode::Pem),
        _ if cert.is_some() => Some(TlsMode::Pfx),
        (None, Some(text)) => Some(parse(text)?),
        (None, None) => file.tls.as_ref().map(|tls| tls.mode),
    };
    options.certificate = match (https, mode) {
        (false, None | Some(TlsMode::Off)) => None,
        (false, Some(_)) => {
            return Err(io::Error::other(
                "a TLS mode is set but listen is http://: use https://, or set the TLS mode to off (LATTICELOG_TLS=off)",
            ));
        }
        (true, None) => {
            return Err(io::Error::other(
                "HTTPS needs a certificate: --tls self-signed, --tls-cert and --tls-key (PEM), or --cert (PFX)",
            ));
        }
        (true, Some(TlsMode::Off)) => {
            return Err(io::Error::other(
                "listen is https:// but the TLS mode is off",
            ));
        }
        (true, Some(TlsMode::SelfSigned)) => {
            names.extend(file_tls.names.iter().cloned());
            let (description, created) = tls::ensure_self_signed(&data, &names)?;
            let (cert, key) = tls::self_signed_paths(&data);
            eprintln!(
                "TLS: self-signed certificate {} ({}), SHA-256 {}",
                cert.display(),
                if created { "created now" } else { "kept" },
                description["sha256_fingerprint"].as_str().unwrap_or("")
            );
            Some(tls::Source::Pem { cert, key })
        }
        (true, Some(TlsMode::Pem)) => Some(tls::Source::Pem {
            cert: tls_cert
                .or(file_tls.cert.clone().map(at))
                .ok_or_else(|| io::Error::other("PEM mode needs --tls-cert (or [tls] cert)"))?,
            key: tls_key
                .or(file_tls.key.clone().map(at))
                .ok_or_else(|| io::Error::other("PEM mode needs --tls-key (or [tls] key)"))?,
        }),
        (true, Some(TlsMode::Pfx)) => {
            let password = match env::var("LATTICELOG_CERT_PASSWORD") {
                Ok(password) => password,
                Err(_) => match &file_tls.password_file {
                    Some(path) => fs::read_to_string(at(path.clone()))?
                        .trim_end_matches(['\r', '\n'])
                        .to_owned(),
                    None => String::new(),
                },
            };
            Some(tls::Source::Pfx {
                path: cert
                    .or(file_tls.pfx.clone().map(at))
                    .ok_or_else(|| io::Error::other("PFX mode needs --cert (or [tls] pfx)"))?,
                password,
            })
        }
    };
    options.data = data;
    options.tokens = tokens;
    options.listen = listen;
    if let Some(target) = witness {
        let token = env_text("LATTICELOG_WITNESS_TOKEN").ok_or_else(|| {
            io::Error::other("LATTICELOG_WITNESS_TOKEN is required with --witness")
        })?;
        options.witness_target = Some((target, token));
    }
    if let Some(target) = replica {
        let token = env::var("LATTICELOG_REPLICA_TOKEN")
            .ok()
            .filter(|token| !token.is_empty())
            .ok_or_else(|| io::Error::other("LATTICELOG_REPLICA_TOKEN is required"))?;
        options.replica_target = Some((target, token));
    }
    let result = server::run_with_file(options);
    if server::server_config::restart_requested() {
        // The service manager starts the server again with the new configuration.
        eprintln!("stopped for a restart from the console");
        std::process::exit(server::server_config::RESTART_EXIT_CODE);
    }
    result
}

fn env_text(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.is_empty())
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Secrets the environment may give as files (Docker and Compose secrets): for each `NAME_FILE` set while `NAME`
/// is not, `NAME` takes the file's content without its final line break. Runs first, before any thread starts.
fn secrets_from_files() -> io::Result<()> {
    for name in [
        "LATTICELOG_CERT_PASSWORD",
        "LATTICELOG_REPLICA_TOKEN",
        "LATTICELOG_WITNESS_TOKEN",
        "LATTICELOG_ADMIN_TOKEN",
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_SESSION_TOKEN",
    ] {
        let Some(file) = env_path(&format!("{name}_FILE")) else {
            continue;
        };
        if env::var_os(name).is_some() {
            continue;
        }
        let value = fs::read_to_string(&file).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("{name}_FILE {}: {error}", file.display()),
            )
        })?;
        // SAFETY: called at the start of main, before any other thread exists.
        unsafe { env::set_var(name, value.trim_end_matches(['\r', '\n'])) };
    }
    Ok(())
}

/// `10s`, `500ms` or `2m`.
fn duration(text: &str) -> io::Result<std::time::Duration> {
    config::duration(text).ok_or_else(input)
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
