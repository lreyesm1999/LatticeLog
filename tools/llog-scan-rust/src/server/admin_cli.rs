//! `latticelog-server admin …`: the administrative API from the command line, and offline backup commands.
//!
//! The admin token is read from `LATTICELOG_ADMIN_TOKEN`, never from the command line, where other users of the
//! machine could see it in the process list. The server URL comes from `--server` or `LATTICELOG_SERVER`.
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, env, io, path::Path, time::Duration};

pub const USAGE: &str = "usage: latticelog-server admin <command> [--server <url>]   (token in LATTICELOG_ADMIN_TOKEN;
  LATTICELOG_CA_FILE trusts a self-signed server's certificate)
  overview | whoami | audit [--limit N]
  namespaces list | show <ns> | create <ns> [options] | set <ns> [options]
             disable <ns> | enable <ns> | delete <ns> --confirm <ns> | recover <ns> | purge <ns> --confirm <ns>
      options: --description <text> --max-mb <n> --rate <records/s> --retention-age <30d> --retention-mb <n>
               --archive --legal-hold --no-legal-hold --clear-retention
               --retention-rules '[{\"where\":\"level <= DEBUG\",\"max_age\":\"7d\"},{\"where\":\"level >= ERROR\",\"keep\":true}]'
               --hold \"<filter>\" [--hold-reason <text>] | --unhold <hold id>
               --warm-after 7d [--cold-after 90d] [--cold-class GLACIER] | --clear-tiering
  tokens list | create --scopes read,ingest --namespaces a/b,c [--producers p1,p2] [--rate n] [--expires-in 90d]
         [--description <text>] | revoke <id> | rotate <id> [--grace 1h]
  jobs list | runs [--job <id>] [--limit N] | run <id> | cancel <id> | enable <id> | disable <id> | delete <id>
       create --kind retention|verify|backup|verify_backups|restore_test|compact|purge_trash [--namespace <ns>|*]
              [--every 6h | --cron \"30 2 * * *\"] [--keep N] [--dry-run] [--max-retries N] [--disabled]
              [--remote (restore_test from the remote copy)] [--deep (verify_backups: hash remote objects)]
  backups list <ns> | create <ns> | verify <ns> <backup> [--remote [--deep]]
          restore <ns> <backup> --confirm <ns> [--from <ns>] [--remote] [--allow-plaintext]
  retention <ns> [--dry-run] | retention history <ns> [--limit N]
  tiers <ns> | tiers run <ns> [--dry-run] | tiers recall <ns> <segment id>   (storage tiers, --tier-storage)
  security   (encryption of live data: provider, data keys, segments per key)
  keys rotate <ns> | rewrap | migrate <ns> [--dry-run]
  ha status | promote --confirm promote   (promote: this replica becomes the primary; the old one is refused)
  settings show | set [--require-explicit true|false] [--default-retention-age 30d] [--default-retention-mb n]
                      [--clear-default-retention] [--min-free-mb n] [--trash-days n] [--max-concurrent-jobs n]
offline (server stopped or not involved):
  latticelog-server verify-backup <backup-dir>
  latticelog-server restore --backup <backup-dir> --data <data-dir> --ns <namespace>";

const FLAGS: &[&str] = &[
    "archive",
    "legal-hold",
    "no-legal-hold",
    "clear-retention",
    "clear-tiering",
    "dry-run",
    "disabled",
    "clear-default-retention",
    "remote",
    "deep",
    "allow-plaintext",
];

struct Args {
    positional: Vec<String>,
    options: BTreeMap<String, String>,
}

impl Args {
    fn parse(items: impl Iterator<Item = String>) -> io::Result<Self> {
        let mut positional = Vec::new();
        let mut options = BTreeMap::new();
        let mut items = items.peekable();
        while let Some(item) = items.next() {
            if let Some(name) = item.strip_prefix("--") {
                if FLAGS.contains(&name) {
                    options.insert(name.to_owned(), "true".into());
                } else {
                    let value = items
                        .next()
                        .ok_or_else(|| usage(&format!("--{name} needs a value")))?;
                    options.insert(name.to_owned(), value);
                }
            } else {
                positional.push(item);
            }
        }
        Ok(Self {
            positional,
            options,
        })
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.options.get(name).map(String::as_str)
    }

    fn has(&self, name: &str) -> bool {
        self.options.contains_key(name)
    }

    fn arg(&self, index: usize, what: &str) -> io::Result<&str> {
        self.positional
            .get(index)
            .map(String::as_str)
            .ok_or_else(|| usage(&format!("give {what}")))
    }

    fn number(&self, name: &str) -> io::Result<Option<Value>> {
        self.get(name)
            .map(|text| {
                text.parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .map(|n| {
                        if n.fract() == 0.0 {
                            json!(n as u64)
                        } else {
                            json!(n)
                        }
                    })
                    .ok_or_else(|| usage(&format!("--{name} must be a number")))
            })
            .transpose()
    }

    fn list(&self, name: &str) -> Option<Vec<String>> {
        self.get(name).map(|text| {
            text.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
    }
}

fn usage(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("{message}\n{USAGE}"))
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

struct Client {
    agent: ureq::Agent,
    base: String,
    authorization: String,
}

impl Client {
    fn call(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
    ) -> io::Result<Value> {
        let mut url = format!("{}{path}", self.base);
        for (i, (key, value)) in query.iter().enumerate() {
            url.push(if i == 0 { '?' } else { '&' });
            url.push_str(&format!("{key}={}", encode(value)));
        }
        let failed =
            |error: ureq::Error| io::Error::other(format!("cannot reach the server: {error}"));
        let mut response = match (method, body) {
            ("GET", _) => self
                .agent
                .get(&url)
                .header("Authorization", &self.authorization)
                .call()
                .map_err(failed)?,
            ("DELETE", _) => self
                .agent
                .delete(&url)
                .header("Authorization", &self.authorization)
                .call()
                .map_err(failed)?,
            (method, body) => {
                let text = serde_json::to_string(&body.unwrap_or_else(|| json!({})))?;
                let request = match method {
                    "PATCH" => self.agent.patch(&url),
                    "PUT" => self.agent.put(&url),
                    _ => self.agent.post(&url),
                };
                request
                    .header("Authorization", &self.authorization)
                    .header("Content-Type", "application/json")
                    .send(text.as_bytes())
                    .map_err(failed)?
            }
        };
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_to_string()
            .map_err(|error| io::Error::other(format!("invalid response: {error}")))?;
        let value: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({"message": text}));
        if status >= 400 {
            let code = value["error"].as_str().unwrap_or("error");
            let message = value["message"].as_str().unwrap_or_default();
            return Err(io::Error::other(format!("HTTP {status} {code}: {message}")));
        }
        Ok(value)
    }
}

fn namespace_body(args: &Args) -> io::Result<Value> {
    let mut body = Map::new();
    if let Some(text) = args.get("description") {
        body.insert("description".into(), json!(text));
    }
    let mut quota = Map::new();
    if let Some(n) = args.number("max-mb")? {
        quota.insert("max_mb".into(), n);
    }
    if let Some(n) = args.number("rate")? {
        quota.insert("records_per_second".into(), n);
    }
    if !quota.is_empty() {
        body.insert("quota".into(), Value::Object(quota));
    }
    let mut retention = Map::new();
    if let Some(age) = args.get("retention-age") {
        retention.insert("max_age".into(), json!(age));
    }
    if let Some(n) = args.number("retention-mb")? {
        retention.insert("max_mb".into(), n);
    }
    if let Some(rules) = args.get("retention-rules") {
        let rules: Value = serde_json::from_str(rules)
            .map_err(|error| usage(&format!("--retention-rules must be a JSON array: {error}")))?;
        retention.insert("rules".into(), rules);
    }
    if !retention.is_empty() {
        retention.insert("archive".into(), json!(args.has("archive")));
        body.insert("retention".into(), Value::Object(retention));
    }
    if args.has("clear-retention") {
        body.insert("clear_retention".into(), json!(true));
    }
    if args.has("legal-hold") {
        body.insert("legal_hold".into(), json!(true));
    }
    if args.has("no-legal-hold") {
        body.insert("legal_hold".into(), json!(false));
    }
    if let Some(filter) = args.get("hold") {
        body.insert(
            "add_hold".into(),
            json!({"where": filter, "reason": args.get("hold-reason").unwrap_or_default()}),
        );
    }
    if let Some(id) = args.get("unhold") {
        body.insert("remove_hold".into(), json!(id));
    }
    if let Some(warm) = args.get("warm-after") {
        let mut tiering = json!({"warm_after": warm});
        if let Some(cold) = args.get("cold-after") {
            tiering["cold_after"] = json!(cold);
        }
        if let Some(class) = args.get("cold-class") {
            tiering["cold_storage_class"] = json!(class);
        }
        body.insert("tiering".into(), tiering);
    }
    if args.has("clear-tiering") {
        body.insert("clear_tiering".into(), json!(true));
    }
    Ok(Value::Object(body))
}

pub fn run(items: impl Iterator<Item = String>) -> io::Result<()> {
    let args = Args::parse(items)?;
    let base = args
        .get("server")
        .map(str::to_owned)
        .or_else(|| env::var("LATTICELOG_SERVER").ok())
        .unwrap_or_else(|| "http://127.0.0.1:7400".into())
        .trim_end_matches('/')
        .to_owned();
    let token = env::var("LATTICELOG_ADMIN_TOKEN")
        .ok()
        .filter(|token| !token.is_empty())
        .ok_or_else(|| usage("set LATTICELOG_ADMIN_TOKEN to an admin token"))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                // LATTICELOG_CA_FILE: trust this certificate (a self-signed server's tls/cert.pem) instead of the
                // platform's roots.
                .root_certs(super::manage::roots(
                    env::var_os("LATTICELOG_CA_FILE")
                        .filter(|value| !value.is_empty())
                        .map(std::path::PathBuf::from)
                        .as_deref(),
                )?)
                .build(),
        )
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let client = Client {
        agent,
        base,
        authorization: format!("Bearer {token}"),
    };
    let section = args.arg(0, "a command")?;
    let action = args.positional.get(1).map(String::as_str).unwrap_or("list");
    let ns = |i: usize| args.arg(i, "a namespace");
    let result = match (section, action) {
        ("overview", _) => client.call("GET", "/v1/admin/overview", &[], None)?,
        ("whoami", _) => client.call("GET", "/v1/whoami", &[], None)?,
        ("audit", _) => client.call(
            "GET",
            "/v1/admin/audit",
            &[("limit", args.get("limit").unwrap_or("100"))],
            None,
        )?,
        ("namespaces", "list") => client.call("GET", "/v1/admin/namespaces", &[], None)?,
        ("namespaces", "show") => {
            client.call("GET", "/v1/admin/namespace", &[("ns", ns(2)?)], None)?
        }
        ("namespaces", "create") => {
            let mut body = namespace_body(&args)?;
            body["name"] = json!(ns(2)?);
            client.call("POST", "/v1/admin/namespaces", &[], Some(body))?
        }
        ("namespaces", "set") => client.call(
            "PATCH",
            "/v1/admin/namespace",
            &[("ns", ns(2)?)],
            Some(namespace_body(&args)?),
        )?,
        ("namespaces", verb @ ("disable" | "enable" | "recover")) => client.call(
            "POST",
            &format!("/v1/admin/namespace/{verb}"),
            &[("ns", ns(2)?)],
            None,
        )?,
        ("namespaces", verb @ ("delete" | "purge")) => client.call(
            "POST",
            &format!("/v1/admin/namespace/{verb}"),
            &[
                ("ns", ns(2)?),
                ("confirm", args.get("confirm").unwrap_or_default()),
            ],
            None,
        )?,
        ("tokens", "list") => client.call("GET", "/v1/admin/tokens", &[], None)?,
        ("tokens", "create") => {
            let mut body = json!({
                "scopes": args.list("scopes").ok_or_else(|| usage("give --scopes"))?,
                "namespaces": args.list("namespaces").ok_or_else(|| usage("give --namespaces"))?,
            });
            if let Some(producers) = args.list("producers") {
                body["producers"] = json!(producers);
            }
            if let Some(rate) = args.number("rate")? {
                body["records_per_second"] = rate;
            }
            if let Some(expires) = args.get("expires-in") {
                body["expires_in"] = json!(expires);
            }
            if let Some(description) = args.get("description") {
                body["description"] = json!(description);
            }
            client.call("POST", "/v1/admin/tokens", &[], Some(body))?
        }
        ("tokens", "revoke") => client.call(
            "POST",
            &format!(
                "/v1/admin/tokens/{}/revoke",
                encode(args.arg(2, "a token id")?)
            ),
            &[],
            None,
        )?,
        ("tokens", "rotate") => client.call(
            "POST",
            &format!(
                "/v1/admin/tokens/{}/rotate",
                encode(args.arg(2, "a token id")?)
            ),
            &[],
            Some(
                args.get("grace")
                    .map_or_else(|| json!({}), |grace| json!({"grace": grace})),
            ),
        )?,
        ("jobs", "list") => client.call("GET", "/v1/admin/jobs", &[], None)?,
        ("jobs", "runs") => {
            let mut query = vec![("limit", args.get("limit").unwrap_or("50"))];
            if let Some(job) = args.get("job") {
                query.push(("job", job));
            }
            client.call("GET", "/v1/admin/runs", &query, None)?
        }
        ("jobs", "create") => {
            let mut body = json!({
                "kind": args.get("kind").ok_or_else(|| usage("give --kind"))?,
                "namespace": args.get("namespace").unwrap_or("*"),
                "enabled": !args.has("disabled"),
            });
            for (flag, key) in [("every", "every"), ("cron", "cron")] {
                if let Some(value) = args.get(flag) {
                    body[key] = json!(value);
                }
            }
            if let Some(retries) = args.number("max-retries")? {
                body["max_retries"] = retries;
            }
            let mut options = Map::new();
            if let Some(keep) = args.number("keep")? {
                options.insert("keep".into(), keep);
            }
            if args.has("dry-run") {
                options.insert("dry_run".into(), json!(true));
            }
            if args.has("remote") {
                options.insert("source".into(), json!("remote"));
            }
            if args.has("deep") {
                options.insert("deep".into(), json!(true));
            }
            if !options.is_empty() {
                body["options"] = Value::Object(options);
            }
            client.call("POST", "/v1/admin/jobs", &[], Some(body))?
        }
        ("jobs", verb @ ("run" | "cancel")) => client.call(
            "POST",
            &format!("/v1/admin/jobs/{}/{verb}", encode(args.arg(2, "a job id")?)),
            &[],
            None,
        )?,
        ("jobs", verb @ ("enable" | "disable")) => client.call(
            "PATCH",
            &format!("/v1/admin/jobs/{}", encode(args.arg(2, "a job id")?)),
            &[],
            Some(json!({"enabled": verb == "enable"})),
        )?,
        ("jobs", "delete") => client.call(
            "DELETE",
            &format!("/v1/admin/jobs/{}", encode(args.arg(2, "a job id")?)),
            &[],
            None,
        )?,
        ("ha", "status") => client.call("GET", "/v1/admin/ha", &[], None)?,
        ("ha", "promote") => client.call(
            "POST",
            "/v1/admin/ha/promote",
            &[("confirm", args.get("confirm").unwrap_or_default())],
            None,
        )?,
        ("backups", "list") => client.call("GET", "/v1/admin/backups", &[("ns", ns(2)?)], None)?,
        ("backups", "create") => {
            client.call("POST", "/v1/admin/backup", &[("ns", ns(2)?)], None)?
        }
        ("backups", "verify") => {
            let mut query = vec![("ns", ns(2)?), ("backup", args.arg(3, "a backup name")?)];
            if args.has("remote") {
                query.push(("source", "remote"));
                query.push(("deep", if args.has("deep") { "true" } else { "false" }));
            }
            client.call("POST", "/v1/admin/backups/verify", &query, None)?
        }
        ("backups", "restore") => {
            let target = ns(2)?;
            client.call(
                "POST",
                "/v1/admin/namespace/restore",
                &[
                    ("ns", target),
                    ("backup", args.arg(3, "a backup name")?),
                    ("from", args.get("from").unwrap_or(target)),
                    ("confirm", args.get("confirm").unwrap_or_default()),
                    (
                        "source",
                        if args.has("remote") {
                            "remote"
                        } else {
                            "local"
                        },
                    ),
                    (
                        "allow_plaintext",
                        if args.has("allow-plaintext") {
                            "true"
                        } else {
                            "false"
                        },
                    ),
                ],
                None,
            )?
        }
        ("tiers", "run") => client.call(
            "POST",
            "/v1/admin/tiers/run",
            &[
                ("ns", ns(2)?),
                (
                    "dry_run",
                    if args.has("dry-run") { "true" } else { "false" },
                ),
            ],
            None,
        )?,
        ("tiers", "recall") => client.call(
            "POST",
            "/v1/admin/tiers/recall",
            &[("ns", ns(2)?), ("segment", ns(3)?)],
            None,
        )?,
        ("tiers", target) => client.call("GET", "/v1/admin/tiers", &[("ns", target)], None)?,
        ("security", _) => client.call("GET", "/v1/admin/security", &[], None)?,
        ("keys", "rotate") => {
            client.call("POST", "/v1/admin/keys/rotate", &[("ns", ns(2)?)], None)?
        }
        ("keys", "rewrap") => client.call("POST", "/v1/admin/keys/rewrap", &[], None)?,
        ("keys", "migrate") => client.call(
            "POST",
            "/v1/admin/keys/migrate",
            &[
                ("ns", ns(2)?),
                (
                    "dry_run",
                    if args.has("dry-run") { "true" } else { "false" },
                ),
            ],
            None,
        )?,
        ("retention", "history") => client.call(
            "GET",
            "/v1/admin/retention/history",
            &[
                ("ns", ns(2)?),
                ("limit", args.get("limit").unwrap_or("100")),
            ],
            None,
        )?,
        ("retention", target) => {
            let target = if target == "list" { ns(1)? } else { target };
            client.call(
                "POST",
                "/v1/admin/retention",
                &[
                    ("ns", target),
                    (
                        "dry_run",
                        if args.has("dry-run") { "true" } else { "false" },
                    ),
                ],
                None,
            )?
        }
        ("settings", "show" | "list") => client.call("GET", "/v1/admin/settings", &[], None)?,
        ("settings", "set") => {
            let mut settings = client.call("GET", "/v1/admin/settings", &[], None)?;
            if let Some(value) = args.get("require-explicit") {
                settings["require_explicit_namespaces"] = json!(value == "true");
            }
            for (flag, key) in [
                ("min-free-mb", "min_free_mb"),
                ("trash-days", "trash_days"),
                ("max-concurrent-jobs", "max_concurrent_jobs"),
            ] {
                if let Some(value) = args.number(flag)? {
                    settings[key] = value;
                }
            }
            if args.has("clear-default-retention") {
                settings["default_retention"] = Value::Null;
            }
            if args.has("default-retention-age") || args.has("default-retention-mb") {
                let mut policy = json!({"archive": args.has("archive")});
                if let Some(age) = args.get("default-retention-age") {
                    policy["max_age"] = json!(age);
                }
                if let Some(mb) = args.number("default-retention-mb")? {
                    policy["max_mb"] = mb;
                }
                settings["default_retention"] = policy;
            }
            client.call("PUT", "/v1/admin/settings", &[], Some(settings))?
        }
        _ => return Err(usage(&format!("unknown command: {section} {action}"))),
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

fn api_error(error: super::ApiError) -> io::Error {
    io::Error::other(format!(
        "{}: {}",
        error.1["error"].as_str().unwrap_or("error"),
        error.1["message"].as_str().unwrap_or_default()
    ))
}

/// The backup keyring of an offline command, and the key provider that opens the data keys of encrypted live data
/// (`LATTICELOG_KMS`, then `LATTICELOG_KEY_COMMAND`, then the key file), installed for this process.
fn keyring(key_file: Option<&Path>) -> io::Result<Option<super::crypt::Keyring>> {
    use super::datakeys::{DataKeys, KeyProvider, KeyringProvider};
    let text = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let provider: Option<std::sync::Arc<dyn KeyProvider>> = match (
        text("LATTICELOG_KMS"),
        text("LATTICELOG_KEY_COMMAND"),
        key_file,
    ) {
        (Some(uri), _, _) => Some(super::kms::provider(&uri)?),
        (None, Some(command), _) => Some(std::sync::Arc::new(KeyringProvider::command(&command)?)),
        (None, None, Some(path)) => Some(std::sync::Arc::new(KeyringProvider::file(
            std::sync::Arc::new(super::crypt::Keyring::load(path)?),
            path,
        ))),
        (None, None, None) => None,
    };
    if let Some(provider) = provider {
        super::datakeys::install(std::sync::Arc::new(DataKeys::new(provider)));
    }
    key_file.map(super::crypt::Keyring::load).transpose()
}

/// `latticelog-server verify-backup <dir> [--key-file <path>]`. Encrypted segments are decrypted one at a time into
/// the system's temporary directory and removed.
pub fn verify_backup(dir: &Path, key_file: Option<&Path>) -> io::Result<()> {
    let keys = keyring(key_file)?;
    // A new directory with an unpredictable name, readable by this user only: it holds decrypted segments.
    let work = std::env::temp_dir().join(format!(
        "latticelog-verify-{}",
        super::hex(&super::new_key()?[..8])
    ));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&work)?;
    let result = super::backups::verify(dir, keys.as_ref(), &work);
    let _ = std::fs::remove_dir_all(&work);
    let result = result?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    if result["ok"] == true {
        Ok(())
    } else {
        Err(io::Error::other("the backup failed verification"))
    }
}

/// `latticelog-server restore --backup <dir> --data <data> --ns <ns>`: copies a verified backup in as a new
/// namespace. The target must not exist; start (or keep running) the server afterwards.
///
/// With `remote` (`s3://bucket/prefix`, endpoint and credentials from the environment), `backup` is the name of a
/// remote backup of `from` (default: `ns`), downloaded into `<data>/ops/work` first: the way back when the machine
/// that made the backups is gone.
pub fn restore(
    backup: &Path,
    data: &Path,
    ns: &str,
    key_file: Option<&Path>,
    remote: Option<(&str, &str)>,
    allow_plaintext: bool,
) -> io::Result<()> {
    // Offline only: a running server on the same directory would not see the restored store, or would race it.
    let _stopped = super::lock_data(data)?;
    if let Some((target, from)) = remote {
        let target = super::remote::Target::from_env(target)?;
        let name = backup.to_string_lossy().into_owned();
        if !super::valid_namespace(from) || !super::remote::safe_path(&name) || name.contains('/') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "--from must be a namespace name and --backup a backup name",
            ));
        }
        let work = data.join("ops").join("work");
        std::fs::create_dir_all(&work)?;
        let dir = work.join(format!("remote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let result = super::remote::download(&target, from, &name, &dir)
            .and_then(|()| restore_unlocked(&dir, data, ns, key_file, Some(from), allow_plaintext));
        let _ = std::fs::remove_dir_all(&dir);
        return result;
    }
    restore_unlocked(backup, data, ns, key_file, None, allow_plaintext)
}

fn restore_unlocked(
    backup: &Path,
    data: &Path,
    ns: &str,
    key_file: Option<&Path>,
    from: Option<&str>,
    allow_plaintext: bool,
) -> io::Result<()> {
    let keys = keyring(key_file)?;
    if !super::valid_namespace(ns) {
        return Err(io::Error::other("invalid namespace"));
    }
    let target = data.join("ns").join(ns.replace('/', "~"));
    std::fs::create_dir_all(data.join("ns"))?;
    let work = data.join("ops").join("work");
    let expect = super::backups::Expect {
        namespace: from,
        allow_plaintext,
    };
    let result = super::backups::restore_into(backup, &target, keys.as_ref(), &work, expect)
        .map_err(api_error)?;
    println!(
        "{}",
        serde_json::to_string_pretty(
            &json!({"namespace": ns, "records": result["records"], "restored": true})
        )?
    );
    Ok(())
}

/// `latticelog-server keygen <path> [--rotate]`: creates a key file, or puts a new key first in one.
pub fn keygen(path: &Path, rotate: bool) -> io::Result<()> {
    let id = super::crypt::generate(path, rotate)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"key_file": path, "key_id": id, "rotated": rotate}))?
    );
    eprintln!(
        "keep a copy of this file somewhere else: without it, encrypted backups and archives cannot be read"
    );
    Ok(())
}

/// `latticelog-server decrypt --key-file <path> <in> <out>`: decrypts one file of an encrypted backup or archive.
pub fn decrypt(key_file: &Path, input: &Path, output: &Path) -> io::Result<()> {
    let keys = super::crypt::Keyring::load(key_file)?;
    let digest = keys.decrypt_file(input, output)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"bytes": digest.bytes, "sha256": digest.sha256}))?
    );
    Ok(())
}

/// `latticelog-server remote check [--create-bucket] | list <namespace>`, with the target from `--remote-backup` or
/// `LATTICELOG_REMOTE_BACKUP` and the endpoint and credentials from the environment.
pub fn remote(items: Vec<String>) -> io::Result<()> {
    let mut target = env::var("LATTICELOG_REMOTE_BACKUP")
        .ok()
        .filter(|t| !t.is_empty());
    let mut create = false;
    let mut positional = Vec::new();
    let mut items = items.into_iter();
    while let Some(item) = items.next() {
        match item.as_str() {
            "--remote-backup" => target = items.next(),
            "--create-bucket" => create = true,
            _ => positional.push(item),
        }
    }
    let usage = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: latticelog-server remote check [--create-bucket] | list <namespace>   [--remote-backup s3://bucket/prefix]",
        )
    };
    let target = super::remote::Target::from_env(&target.ok_or_else(usage)?)?;
    let result = match positional.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["check"] => {
            if create {
                target.s3.create_bucket()?;
            }
            super::remote::check(&target)?
        }
        ["list", ns] => json!({"namespace": ns, "backups": super::remote::list(&target, ns)?}),
        _ => return Err(usage()),
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
