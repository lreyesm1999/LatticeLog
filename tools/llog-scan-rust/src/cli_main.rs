use llog_scan::server::local::{self, Error, Evidence, LocalStore, Selection};
use serde_json::Value;
use std::{
    collections::HashMap,
    env, fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
    time::Duration,
};

mod access;
mod catalog;
mod demo;
mod install;
mod markdown;
mod mcp_context;
mod mcp_query;
mod mcp_stdio;
mod migration;
mod package;
mod registration;
mod remote;
mod service;
mod shim;

const HELP: &str = "latticelog — native local log tools

  init <dir> [--format json]
  demo <dir> [--orders N]
  inspect <dir|file.llog> [--format json]
  query <dir> [--where Q] [--since TIME] [--until TIME] [--desc] [--limit N]
              [--cursor C] [--format json|jsonl|text] [--explain] [--no-index] [--no-redact]
  tail <dir> [--lines N] [--where Q] [--follow]
  stats <dir> [--by FIELD] [--bucket DURATION] [--top N] [--where Q] [--format json]
  verify <dir|file.llog> [--format json]
  backup <dir> <destination>
  repair <dir> [--confirm]
  compact <dir> [--policy fast|balanced|compact] [--target-mb N]
  index <dir> [--rebuild | --check]
  retention <dir> [--max-age TIME] [--max-mb N] [--dry-run] [--format json]
  export <dir> --format llog-jsonl|otlp-json|raw (--stdout | --output FILE [--force]) [--where Q]
  import <dir> <file> --format llog-jsonl|otlp-json|jsonl|text [--service NAME] [--preserve-raw]
  schema|overview|errors|context <dir> [--where Q] [--top N] [--budget-bytes N]
  trace <dir> --trace-id HEX [--budget-bytes N]
  event|related <dir> <sequence|reference>
  roots|allow add|remove|list [<folder>] [--config-dir DIR]
  sources [--project DIR] [--config-dir DIR] [--no-refresh] [--format json]
  sources retention [<name>|*] [--max-age 30d] [--max-mb N] [--clear]
  migrate <path|glob> --name SOURCE [--follow] [--format json] | migrate <path|glob> --preview
  mcp install|uninstall --client claude-desktop|claude-code|cursor|vscode [--scope user|project] [--yes] [--dry-run]
  setup [--clients a,b|none] [--install-dir DIR] [--no-service] [--no-path] [--method M] [--dry-run]
  setup --uninstall [--remove-data] [--keep-files] [--dry-run]
  update [--check] [--version V] [--prerelease] [--force] [--yes]
  mcp [<dir>] [--project DIR] [--config-dir DIR] [--no-service]
  mcp --url https://HOST:PORT [--fingerprint SHA256]   (MCP of another machine's service; key in LATTICELOG_KEY)
  access [status] | access allow add|remove <address|network> | access keys create <name> | revoke <id|name>
  access certificate renew | pfx <file> (password in LATTICELOG_PFX_PASSWORD) | pem   [--format json]
  service run|start|stop|restart|status [--port N] [--verbose] [--config-dir DIR] [--format json]
  service install [--method task|run-key|systemd|launchd] [--no-start] [--dry-run] | uninstall [--dry-run]
  service ui [--open] | ui [--no-open]

Commands that read a <dir> (inspect, verify, query, tail, stats, export, schema, event, related, trace, context,
overview, errors) also take the name of a source as `sources` lists it, such as a service's SDK folder under a root.
";

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(command) = args.next() else {
        print!("{HELP}");
        return ExitCode::from(1);
    };
    if matches!(command.as_str(), "--version" | "version") {
        println!("latticelog {}", install::VERSION);
        return ExitCode::SUCCESS;
    }
    if matches!(command.as_str(), "-h" | "--help" | "help") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    // Neither is locked for the whole command: the MCP shim writes to both from its backend threads, and a thread
    // waiting for a lock the main thread holds would wait forever.
    let mut output = BufWriter::new(io::stdout());
    let mut diagnostics = io::stderr();
    let outcome = run(&command, args, &mut output, &mut diagnostics).and_then(|code| {
        output.flush()?;
        Ok(code)
    });
    match outcome {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            let _ = writeln!(diagnostics, "{error}");
            ExitCode::from(error.exit_code)
        }
    }
}

#[derive(Default)]
struct Args {
    positional: Vec<String>,
    options: HashMap<String, Option<String>>,
}

impl Args {
    fn parse(
        args: impl Iterator<Item = String>,
        flags: &[&str],
        values: &[&str],
    ) -> Result<Self, Error> {
        let mut result = Self::default();
        let mut args = args.peekable();
        while let Some(arg) = args.next() {
            if arg == "--" {
                result.positional.extend(args);
                break;
            }
            let Some(key) = arg.strip_prefix("--") else {
                result.positional.push(arg);
                continue;
            };
            let (key, inline) = key
                .split_once('=')
                .map_or((key, None), |(key, value)| (key, Some(value)));
            let value = if values.contains(&key) {
                let value = match inline {
                    Some(value) => Some(value.to_owned()),
                    None if args.peek().is_some_and(|value| !value.starts_with("--")) => {
                        args.next()
                    }
                    None => None,
                };
                Some(value.ok_or_else(|| Error::usage(format!("--{key} needs a value")))?)
            } else if flags.contains(&key) && inline.is_none() {
                None
            } else {
                return Err(Error::usage(format!("unsupported option --{key}")));
            };
            if result.options.insert(key.into(), value).is_some() {
                return Err(Error::usage(format!("--{key} specified more than once")));
            }
        }
        Ok(result)
    }

    fn has(&self, key: &str) -> bool {
        self.options.contains_key(key)
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.options.get(key).and_then(Option::as_deref)
    }

    fn number(&self, key: &str) -> Result<Option<usize>, Error> {
        self.get(key)
            .map(|value| {
                value
                    .parse()
                    .map_err(|_| Error::usage(format!("--{key} needs a nonnegative integer")))
            })
            .transpose()
    }

    fn scope(&self) -> Selection {
        Selection {
            filter: self.get("where").unwrap_or_default().into(),
            since: self.get("since").map(str::to_owned),
            until: self.get("until").map(str::to_owned),
            descending: self.has("desc"),
            show_secrets: self.has("no-redact"),
        }
    }
}

fn run(
    command: &str,
    tokens: impl Iterator<Item = String>,
    output: &mut (impl Write + Send),
    diagnostics: &mut impl Write,
) -> Result<u8, Error> {
    let tokens: Vec<_> = tokens.collect();
    if tokens
        .first()
        .is_some_and(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        write!(output, "{HELP}")?;
        return Ok(0);
    }
    let args = match command {
        "init" | "inspect" | "verify" => Args::parse(tokens.into_iter(), &["pretty"], &["format"]),
        "query" => Args::parse(
            tokens.into_iter(),
            &["desc", "pretty", "explain", "no-index", "no-redact"],
            &["where", "since", "until", "cursor", "limit", "format"],
        ),
        "tail" => Args::parse(
            tokens.into_iter(),
            &["follow"],
            &["lines", "where", "format"],
        ),
        "stats" => Args::parse(
            tokens.into_iter(),
            &["pretty"],
            &["where", "since", "until", "by", "bucket", "top", "format"],
        ),
        "export" => Args::parse(
            tokens.into_iter(),
            &["stdout", "desc", "force"],
            &["format", "where", "since", "until", "output"],
        ),
        "mcp" => Args::parse(
            tokens.into_iter(),
            &["no-service", "yes", "dry-run", "no-project"],
            &[
                "project",
                "config-dir",
                "client",
                "scope",
                "config-file",
                "name",
                "command",
                "url",
                "fingerprint",
            ],
        ),
        "access" => Args::parse(tokens.into_iter(), &[], &["config-dir", "format"]),
        "setup" => Args::parse(
            tokens.into_iter(),
            &[
                "uninstall",
                "yes",
                "dry-run",
                "no-service",
                "no-path",
                "updating",
                "keep-files",
                "remove-data",
            ],
            &["install-dir", "clients", "method", "config-dir"],
        ),
        "update" => Args::parse(
            tokens.into_iter(),
            &["prerelease", "check", "force", "yes"],
            &["repo", "version", "install-dir", "config-dir"],
        ),
        "roots" | "allow" => Args::parse(tokens.into_iter(), &[], &["config-dir"]),
        "migrate" => Args::parse(
            tokens.into_iter(),
            &["follow", "preview"],
            &["name", "format", "config-dir", "project"],
        ),
        "service" => Args::parse(
            tokens.into_iter(),
            &["verbose", "pretty", "dry-run", "no-start", "open"],
            &["port", "config-dir", "format", "method"],
        ),
        "ui" => Args::parse(tokens.into_iter(), &["no-open", "open"], &["config-dir"]),
        "sources" => Args::parse(
            tokens.into_iter(),
            &["no-refresh", "pretty", "clear"],
            &["project", "config-dir", "format", "max-age", "max-mb"],
        ),
        "import" => Args::parse(
            tokens.into_iter(),
            &["preserve-raw"],
            &["format", "service"],
        ),
        "backup" => Args::parse(tokens.into_iter(), &[], &[]),
        "repair" => Args::parse(tokens.into_iter(), &["confirm"], &[]),
        "compact" => Args::parse(tokens.into_iter(), &[], &["policy", "target-mb"]),
        "index" => Args::parse(tokens.into_iter(), &["rebuild", "check"], &[]),
        "retention" => Args::parse(
            tokens.into_iter(),
            &["dry-run"],
            &["max-age", "max-mb", "format"],
        ),
        "schema" | "event" => Args::parse(tokens.into_iter(), &["pretty"], &["format"]),
        "related" => Args::parse(tokens.into_iter(), &["pretty"], &["limit", "format"]),
        "trace" => Args::parse(
            tokens.into_iter(),
            &["pretty"],
            &["trace-id", "budget-bytes", "format"],
        ),
        "context" => Args::parse(
            tokens.into_iter(),
            &["pretty", "desc"],
            &[
                "trace-id",
                "where",
                "since",
                "until",
                "budget-bytes",
                "format",
            ],
        ),
        "overview" | "errors" => Args::parse(
            tokens.into_iter(),
            &["pretty", "desc"],
            &["where", "since", "until", "top", "format"],
        ),
        "demo" => Args::parse(tokens.into_iter(), &[], &["orders"]),
        _ => {
            return Err(Error::usage(format!(
                "unknown command {command:?}; run latticelog --help"
            )));
        }
    }?;
    if command == "service" {
        return service_command(&args, output, diagnostics);
    }
    if command == "demo" {
        let [dir] = args.positional.as_slice() else {
            return Err(Error::usage("Usage: latticelog demo <dir> [--orders N]"));
        };
        let orders = match args.get("orders") {
            Some(text) => text
                .parse::<u64>()
                .ok()
                .filter(|n| (1..=1_000_000).contains(n))
                .ok_or_else(|| Error::usage("--orders takes a number from 1 to 1000000"))?,
            None => 2000,
        };
        write!(output, "{}", demo::run(Path::new(dir), orders)?)?;
        return Ok(0);
    }
    if command == "ui" {
        if !args.positional.is_empty() {
            return Err(Error::usage("ui takes no positional argument"));
        }
        let layout = catalog::Layout::resolve(args.get("config-dir").map(Path::new))?;
        return open_console(&layout, !args.has("no-open"), output, diagnostics);
    }
    if matches!(command, "roots" | "allow") {
        return folder_command(command, &args, output);
    }
    if command == "access" {
        return access_command(&args, output);
    }
    if command == "mcp"
        && let Some(url) = args.get("url")
    {
        if !args.positional.is_empty() {
            return Err(Error::usage("mcp --url takes no store or subcommand"));
        }
        let key = env::var("LATTICELOG_KEY").unwrap_or_default();
        let target = remote::Target::new(url, key, args.get("fingerprint"))?;
        remote::run(&target, io::stdin().lock(), &mut *output)?;
        return Ok(0);
    }
    if matches!(command, "setup" | "update")
        || command == "mcp"
            && matches!(
                args.positional.first().map(String::as_str),
                Some("install" | "uninstall")
            )
    {
        return install_command(command, &args, output);
    }
    if command == "migrate" {
        return migrate_command(&args, output);
    }
    if command == "sources" || command == "mcp" && args.positional.is_empty() {
        return catalog_command(command, &args, output, diagnostics);
    }
    let positionals = if matches!(command, "event" | "related" | "import" | "backup") {
        2
    } else {
        1
    };
    if args.positional.len() != positionals {
        return Err(Error::usage(format!(
            "{command} requires {positionals} positional argument(s)"
        )));
    }
    let named = if READS_A_SOURCE.contains(&command) {
        Some(store_or_source(&args.positional[0], diagnostics)?)
    } else {
        None
    };
    let path = named
        .as_deref()
        .unwrap_or_else(|| Path::new(&args.positional[0]));
    if command == "mcp" {
        let path = path.to_path_buf();
        mcp_stdio::run(
            || catalog::Catalog::bound(&path),
            "in-process",
            io::stdin().lock(),
            output,
        )?;
        return Ok(0);
    }
    if command == "import" {
        let source = Path::new(&args.positional[1]);
        let format = args.get("format").unwrap_or_default();
        if format == "llog-jsonl" {
            let result = local::import(path, source)?;
            writeln!(
                output,
                "imported {} record(s); last sequence {}",
                result["records"], result["last_sequence"]
            )?;
            return Ok(0);
        }
        let Some(kind) = local::ImportFormat::parse(format, args.has("preserve-raw")) else {
            return Err(Error::usage(
                "import requires --format llog-jsonl|otlp-json|jsonl|text",
            ));
        };
        let result = local::import_format(path, source, kind, args.get("service"))?;
        writeln!(
            output,
            "imported {} record(s) from {} ({format}); last sequence {}; mapping: {}",
            result["records"],
            source.display(),
            result["last_sequence"],
            result["mapping"].as_str().unwrap_or_default()
        )?;
        return Ok(0);
    }
    if command == "backup" {
        let destination = Path::new(&args.positional[1]);
        let data = local::backup(path, destination)?;
        writeln!(
            output,
            "{} segment(s), {} record(s), {} bytes copied to {}; verified: OK",
            data["segments"],
            data["records"],
            data["bytes"],
            std::path::absolute(destination)?.display()
        )?;
        return Ok(0);
    }
    let format = args.get("format").unwrap_or(
        if matches!(
            command,
            "schema" | "event" | "related" | "trace" | "context" | "overview" | "errors"
        ) {
            "json"
        } else {
            "text"
        },
    );
    let pretty = args.has("pretty");
    if command == "export" {
        return export(path, &args, format, output, diagnostics);
    }
    if !matches!(format, "json" | "text")
        && !(format == "jsonl" && matches!(command, "query" | "tail"))
        && !(format == "markdown"
            && matches!(
                command,
                "schema" | "event" | "related" | "trace" | "context" | "overview" | "errors"
            ))
    {
        return Err(Error::usage(format!(
            "unsupported format {format:?} for {command}"
        )));
    }
    match command {
        "repair" => {
            let report = local::repair_assisted(path, args.has("confirm"))?;
            if report["damaged_segments"]
                .as_array()
                .is_some_and(|damaged| !damaged.is_empty())
            {
                write_json(output, &report, true)?;
                return Ok(if report["applied"] == true { 0 } else { 3 });
            }
            let count = report["recovered_segments"].as_u64().unwrap_or(0);
            if count == 0 {
                writeln!(output, "Nothing to repair.")?;
            } else {
                writeln!(output, "Recovered {count} segment(s).")?;
            }
            return Ok(0);
        }
        "index" => {
            let report = local::block_index(path, args.has("rebuild"), args.has("check"))?;
            write_json(output, &report, true)?;
            let damaged = report["different"]
                .as_array()
                .is_some_and(|ids| !ids.is_empty());
            return Ok(if damaged { 3 } else { 0 });
        }
        "compact" => {
            let groups = local::compact(
                path,
                args.get("policy").unwrap_or("balanced"),
                args.number("target-mb")?.unwrap_or(256) as u64,
            )?;
            if groups.is_empty() {
                writeln!(output, "No adjacent sealed segments fit the target.")?;
            }
            for group in groups {
                write_json(output, &group, false)?;
            }
            return Ok(0);
        }
        "retention" => {
            let data = local::retention(
                path,
                args.get("max-age"),
                args.number("max-mb")?.map(|mb| mb as u64),
                args.has("dry-run"),
            )?;
            if format == "json" {
                write_json(output, &data, true)?;
            } else {
                for item in data["deleted"].as_array().into_iter().flatten() {
                    writeln!(
                        output,
                        "{} segment {}: {} records, {} bytes",
                        if args.has("dry-run") {
                            "would delete"
                        } else {
                            "deleted"
                        },
                        string(&item["segment_id"]),
                        item["records"],
                        item["bytes"]
                    )?;
                }
            }
            return Ok(0);
        }
        "init" => {
            let result = local::initialize(path)?;
            if format == "json" {
                write_json(output, &result, pretty)?;
            } else {
                writeln!(
                    output,
                    "Initialized store {} at {}",
                    string(&result["store_id"]),
                    string(&result["path"])
                )?;
            }
            return Ok(0);
        }
        "inspect" => {
            let data = local::inspect(path)?;
            if format == "json" {
                write_json(output, &data, pretty)?;
            } else {
                for segment in data["segments"].as_array().into_iter().flatten() {
                    let status = if segment["sealed"] == true {
                        "sealed"
                    } else {
                        "unsealed"
                    };
                    writeln!(
                        output,
                        "segment {} {status} {} bytes",
                        string(&segment["id"]),
                        segment["bytes"]
                    )?;
                }
            }
            return Ok(u8::from(
                data["issues"]
                    .as_array()
                    .is_some_and(|issues| !issues.is_empty())
                    || data["manifest_problems"]
                        .as_array()
                        .is_some_and(|issues| !issues.is_empty()),
            ) * 4);
        }
        "verify" => {
            let data = local::verify(path)?;
            let ok = data["ok"] == true;
            if format == "json" {
                write_json(output, &data, true)?;
            } else {
                for issue in data["issues"].as_array().into_iter().flatten() {
                    writeln!(
                        output,
                        "{} {} @{}: {}",
                        string(&issue["kind"]),
                        string(&issue["file"]),
                        issue["offset"],
                        string(&issue["message"])
                    )?;
                }
                for problem in data["manifest_problems"].as_array().into_iter().flatten() {
                    writeln!(output, "MANIFEST {}", string(problem))?;
                }
                writeln!(
                    output,
                    "{}: {} segment(s), {} record(s) verified",
                    if ok { "OK" } else { "ISSUES FOUND" },
                    data["segments"],
                    data["records"]
                )?;
            }
            return Ok(if ok { 0 } else { 3 });
        }
        _ => {}
    }
    let store = LocalStore::open(path)?;
    let mut selection = args.scope();
    match command {
        "query" | "tail" => {
            let tail = command == "tail";
            if tail && args.has("follow") && format == "json" {
                return Err(Error::usage("tail --follow supports text or JSONL"));
            }
            selection.descending |= tail;
            let limit = args
                .number(if tail { "lines" } else { "limit" })?
                .unwrap_or(if tail { 20 } else { 100 });
            let mut data = store.query(
                selection.clone(),
                args.get("cursor"),
                limit,
                args.has("explain"),
                !args.has("no-index"),
            )?;
            if tail {
                data["events"]
                    .as_array_mut()
                    .expect("query events")
                    .reverse();
            }
            print_query(output, diagnostics, &data, format, pretty, tail)?;
            if data["coverage"]["partial_results"] == true {
                return Ok(4);
            }
            if tail && args.has("follow") {
                return follow(path, &store, selection, format, output, diagnostics);
            }
            Ok(0)
        }
        "stats" => {
            let data = store.stats(
                selection,
                args.get("by"),
                args.get("bucket"),
                args.number("top")?.unwrap_or(50),
            )?;
            if format == "json" {
                write_json(output, &data, pretty)?;
            } else {
                for group in data["groups"].as_array().into_iter().flatten() {
                    writeln!(output, "{}  {}", string(&group["key"]), group["count"])?;
                }
                writeln!(diagnostics, "-- total {}", data["total"])?;
            }
            Ok(if data["partial"] == true { 4 } else { 0 })
        }
        _ => {
            if command == "context"
                && let Some(id) = args.get("trace-id")
            {
                if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Error::usage("--trace-id must be 32 hexadecimal digits"));
                }
                let trace = format!("trace_id = '{}'", id.to_ascii_lowercase());
                selection.filter = if selection.filter.is_empty() {
                    trace
                } else {
                    format!("({}) AND {trace}", selection.filter)
                };
            }
            let kind = match command {
                "schema" => Evidence::Schema,
                "overview" => Evidence::Overview,
                "errors" => Evidence::Errors,
                "context" => Evidence::Context,
                "trace" => Evidence::Trace(
                    args.get("trace-id")
                        .ok_or_else(|| Error::usage("--trace-id is required"))?,
                ),
                "event" => Evidence::Event(&args.positional[1]),
                "related" => Evidence::Related(&args.positional[1]),
                _ => unreachable!(),
            };
            if !matches!(format, "json" | "markdown") {
                return Err(Error::usage(
                    "evidence reports support --format json or markdown",
                ));
            }
            let data = store.evidence(
                kind,
                selection,
                args.number("limit")?,
                args.number("top")?,
                args.number("budget-bytes")?,
            )?;
            if format == "markdown" {
                writeln!(output, "{}", markdown::evidence(&data))?;
            } else {
                write_json(output, &data, pretty)?;
            }
            Ok(if data["coverage"]["partial_results"] == true {
                4
            } else {
                0
            })
        }
    }
}

/// `ui` and `service ui`: the console's address with the token in its #fragment, opened in the browser when asked.
/// `latticelog access`: remote access of the running service (started when needed).
fn access_command(args: &Args, output: &mut impl Write) -> Result<u8, Error> {
    use serde_json::json;
    let layout = catalog::Layout::resolve(args.get("config-dir").map(Path::new))?;
    let words: Vec<&str> = args.positional.iter().map(String::as_str).collect();
    let get = json!({"kind": "get"});
    let mut pem = false;
    let edit = match words[..] {
        [] | ["status"] | ["allow"] | ["allow", "list"] | ["keys"] | ["keys", "list"] => get,
        ["allow", action @ ("add" | "remove"), address] => {
            json!({"kind": "allow", "action": action, "address": address})
        }
        ["keys", "create", name] => json!({"kind": "create_key", "name": name}),
        ["keys", "revoke", id] => json!({"kind": "revoke_key", "id": id}),
        ["certificate", "renew"] => json!({"kind": "renew_certificate"}),
        ["certificate", "pem"] => {
            pem = true;
            get
        }
        ["certificate", "pfx", file] => {
            use base64::Engine;
            let bytes = fs::read(file)?;
            json!({"kind": "use_pfx", "pfx": base64::engine::general_purpose::STANDARD.encode(bytes),
                "password": env::var("LATTICELOG_PFX_PASSWORD").unwrap_or_default()})
        }
        _ => {
            return Err(Error::usage(
                "usage: access [status] | access allow add|remove <address|network> | access keys create <name> | \
                 access keys revoke <id|name> | access certificate renew|pem | access certificate pfx <file>",
            ));
        }
    };
    let mut log = |message: &str| {
        let _ = writeln!(io::stderr(), "{message}");
    };
    let endpoint = service::ensure_running(&layout, Duration::from_secs(30), &mut log).ok_or_else(|| {
        Error::already_running(
            "The service is not running and could not be started ('latticelog service status').",
        )
    })?;
    let reply = match service::connect(
        &endpoint,
        "access",
        Duration::from_secs(60),
        json!({"edit": edit}),
    ) {
        Ok((_, reply)) => reply,
        Err(service::ClientError::Refused(error, _)) if error == "unknown_op" => {
            return Err(Error::usage(
                "the running service predates remote access; run 'latticelog service restart'",
            ));
        }
        Err(error) => return Err(Error::usage(error.to_string())),
    };
    let access = &reply["access"];
    if pem {
        let dir = service::Paths::of(&layout)
            .endpoint
            .parent()
            .map(Path::to_path_buf);
        let file = dir.unwrap_or_default().join("tls-cert.pem");
        write!(output, "{}", fs::read_to_string(&file)?)?;
        return Ok(0);
    }
    if args.get("format") == Some("json") {
        let mut reply = reply.clone();
        if let Some(object) = reply.as_object_mut() {
            object.remove("ok");
        }
        writeln!(
            output,
            "{}",
            serde_json::to_string_pretty(&reply).map_err(io::Error::from)?
        )?;
        return Ok(0);
    }
    if let Some(secret) = reply["secret"].as_str() {
        writeln!(
            output,
            "Access key '{}' (shown once, store it now):\n\n  {secret}\n",
            reply["key"]["name"].as_str().unwrap_or_default()
        )?;
    }
    let listening = &access["listening"];
    let addresses: Vec<&str> = listening["addresses"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if listening["remote"] == true {
        writeln!(
            output,
            "Remote access: on, listening on {}",
            addresses.join(", ")
        )?;
    } else {
        writeln!(
            output,
            "Remote access: off, this machine only ({})",
            addresses.join(", ")
        )?;
    }
    if let Some(error) = listening["error"].as_str() {
        writeln!(output, "  error: {error}")?;
    }
    let allow: Vec<&str> = access["allow"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    writeln!(
        output,
        "Allowed: {} (this machine is always allowed)",
        if allow.is_empty() {
            "nothing else".to_owned()
        } else {
            allow.join(", ")
        }
    )?;
    let certificate = &access["certificate"];
    writeln!(
        output,
        "Certificate: {}, SHA-256 {}",
        certificate["kind"].as_str().unwrap_or("?"),
        certificate["fingerprint"].as_str().unwrap_or("?")
    )?;
    if let Some(names) = certificate["names"].as_array() {
        let names: Vec<&str> = names.iter().filter_map(Value::as_str).collect();
        writeln!(output, "  names: {}", names.join(", "))?;
    }
    if let Some(error) = certificate["error"].as_str() {
        writeln!(output, "  error: {error}")?;
    }
    let keys = access["keys"].as_array().cloned().unwrap_or_default();
    writeln!(
        output,
        "Keys: {}",
        if keys.is_empty() {
            "none".to_owned()
        } else {
            keys.len().to_string()
        }
    )?;
    for key in &keys {
        let used = match (key["last_used"].as_str(), key["last_address"].as_str()) {
            (Some(time), Some(address)) => format!("last used {time} from {address}"),
            _ => "never used".to_owned(),
        };
        writeln!(
            output,
            "  {}  {}  id {}  created {}  {used}",
            key["name"].as_str().unwrap_or_default(),
            key["hint"].as_str().unwrap_or_default(),
            key["id"].as_str().unwrap_or_default(),
            key["created"].as_str().unwrap_or_default()
        )?;
    }
    for url in access["urls"].as_array().into_iter().flatten() {
        writeln!(
            output,
            "Console {}  MCP {}",
            url["console"].as_str().unwrap_or_default(),
            url["mcp"].as_str().unwrap_or_default()
        )?;
    }
    Ok(0)
}

fn open_console(
    layout: &catalog::Layout,
    open: bool,
    output: &mut impl Write,
    diagnostics: &mut impl Write,
) -> Result<u8, Error> {
    let mut log = |message: &str| {
        let _ = writeln!(io::stderr(), "{message}");
    };
    let endpoint = service::ensure_running(layout, Duration::from_secs(30), &mut log).ok_or_else(|| {
        Error::already_running(
            "The service is not running and could not be started ('latticelog service status').",
        )
    })?;
    let url = format!("{}#token={}", endpoint.console(), endpoint.token);
    writeln!(output, "{url}")?;
    writeln!(
        diagnostics,
        "The link carries the service token (in the #fragment, never sent over the network); it reads every source of this user. Do not share it."
    )?;
    if open {
        let opened = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "start", "", &url])
                .status()
        } else if cfg!(target_os = "macos") {
            std::process::Command::new("open").arg(&url).status()
        } else {
            std::process::Command::new("xdg-open").arg(&url).status()
        };
        if opened.is_ok_and(|status| status.success()) {
            writeln!(
                diagnostics,
                "Opened in your browser. The page keeps the token and removes it from the address bar."
            )?;
        } else {
            writeln!(
                diagnostics,
                "Could not open a browser; open the link above."
            )?;
        }
    }
    Ok(0)
}

fn refresh_silently(found: &catalog::Catalog) -> Result<(), Error> {
    refresh(found, &mut io::sink())
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

/// `service run|start|stop|restart|status`: the per-user background service on 127.0.0.1.
fn service_command(
    args: &Args,
    output: &mut impl Write,
    diagnostics: &mut impl Write,
) -> Result<u8, Error> {
    let layout = catalog::Layout::resolve(args.get("config-dir").map(Path::new))?;
    let config_arg = args
        .get("config-dir")
        .map(|dir| catalog::absolute(Path::new(dir)))
        .transpose()?;
    let registration =
        || registration::Registration::for_this_user(config_arg.clone(), layout.data.clone());
    let action = match args
        .positional
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()[..]
    {
        [action] => action,
        _ => return Err(Error::usage("usage: service run|start|stop|restart|status")),
    };
    let mut log = |message: &str| {
        let _ = writeln!(io::stderr(), "{message}");
    };
    let port: Option<u16> = args
        .get("port")
        .map(|port| {
            port.parse()
                .map_err(|_| Error::usage("--port needs a number from 0 to 65535"))
        })
        .transpose()?;
    let start = |output: &mut dyn Write, log: &mut dyn FnMut(&str)| -> Result<u8, Error> {
        if let Some(endpoint) = service::running(&layout) {
            writeln!(
                output,
                "LatticeLog service already running (pid {}, 127.0.0.1:{}).",
                endpoint.pid, endpoint.port
            )?;
            if let Some(port) = port.filter(|&port| port != 0 && port != endpoint.port) {
                log(&format!(
                    "warning: it listens on port {}, not {port}; 'latticelog service restart --port {port}' moves it",
                    endpoint.port
                ));
            }
            return Ok(0);
        }
        match service::ensure_running_on(&layout, port, Duration::from_secs(30), log) {
            Some(endpoint) => {
                writeln!(
                    output,
                    "LatticeLog service running (pid {}, 127.0.0.1:{}).",
                    endpoint.pid, endpoint.port
                )?;
                Ok(0)
            }
            None => Err(Error::already_running(format!(
                "The LatticeLog service did not start; see {}.",
                service::Paths::of(&layout).log.display()
            ))),
        }
    };
    match action {
        "run" => {
            output.flush()?;
            service::run(
                layout,
                service::Options {
                    port: port.unwrap_or(service::DEFAULT_PORT),
                    version: install::VERSION.into(),
                    echo: args.has("verbose"),
                },
            )?;
            Ok(0)
        }
        "start" => start(output, &mut log),
        "stop" | "restart" => {
            let stopped = service::stop(&layout, Duration::from_secs(30));
            if action == "stop" {
                writeln!(
                    output,
                    "{}",
                    if stopped {
                        "LatticeLog service stopped."
                    } else {
                        "LatticeLog service was not running."
                    }
                )?;
                return Ok(0);
            }
            start(output, &mut log)
        }
        "status" => {
            let status = match service::probe(&layout) {
                service::Probe::Running(endpoint) => match service::request(&endpoint, "status") {
                    Ok(Some(reply)) => Some(reply["status"].clone()),
                    _ => None,
                },
                service::Probe::Refused(endpoint) => {
                    writeln!(
                        diagnostics,
                        "warning: a service answers on 127.0.0.1:{} but refuses this endpoint file's token",
                        endpoint.port
                    )?;
                    None
                }
                service::Probe::None => None,
            };
            let registered = registration().ok().and_then(|r| r.detect());
            if args.get("format") == Some("json") {
                let mut value = status.unwrap_or_else(|| serde_json::json!({"running": false}));
                value["registered"] = serde_json::json!(registered);
                write_json(output, &value, true)?;
                return Ok(0);
            }
            let Some(status) = status else {
                writeln!(
                    output,
                    "LatticeLog service: not running{}",
                    if registered.is_some() {
                        " (it is registered; 'latticelog service start' starts it now)"
                    } else {
                        ""
                    }
                )?;
                writeln!(
                    output,
                    "Registration:      {}",
                    registration::describe(registered)
                )?;
                return Ok(0);
            };
            let up = status["uptime_seconds"].as_u64().unwrap_or_default();
            writeln!(
                output,
                "LatticeLog service: running, pid {}, version {}, up {}h {}m, 127.0.0.1 only ({}){}",
                status["pid"],
                status["version"].as_str().unwrap_or("?"),
                up / 3600,
                up / 60 % 60,
                status["listen"].as_str().unwrap_or("?"),
                if status["implementation"] == "native" {
                    ", native"
                } else {
                    ""
                }
            )?;
            writeln!(
                output,
                "Registration:      {}",
                registration::describe(registered)
            )?;
            writeln!(
                output,
                "Web console:       {}   (open it: latticelog ui)",
                status["console"].as_str().unwrap_or("-")
            )?;
            let sessions = &status["sessions"];
            writeln!(
                output,
                "MCP sessions:      {} active, {} served since start",
                sessions["active"], sessions["served"]
            )?;
            writeln!(
                output,
                "Last refresh:      {} (every {} s); last maintenance: {}",
                status["last_refresh"].as_str().unwrap_or("-"),
                status["refresh_interval_seconds"],
                status["last_maintenance"].as_str().unwrap_or("-")
            )?;
            let disk = &status["disk"];
            let bytes = |key: &str| megabytes(disk[key].as_u64().unwrap_or_default());
            writeln!(
                output,
                "Data folder:       {}  {} (indexes {}, migrated {})",
                status["data_dir"].as_str().unwrap_or("?"),
                bytes("data_folder_bytes"),
                bytes("index_bytes"),
                bytes("migrated_bytes")
            )?;
            writeln!(
                output,
                "Config folder:     {}",
                status["config_dir"].as_str().unwrap_or("?")
            )?;
            if let Some(file) = status["log_file"].as_str() {
                writeln!(output, "Log:               {file}")?;
            }
            writeln!(output)?;
            writeln!(
                output,
                "{:<24} {:<13} {:>12} {:>10}  {:<24} STATUS",
                "SOURCE", "KIND", "RECORDS", "SIZE", "LAST INDEXED"
            )?;
            let sources = status["sources"].as_array().cloned().unwrap_or_default();
            for source in &sources {
                let text = |key: &str| source[key].as_str().unwrap_or("-").to_owned();
                let indexed = match source["last_indexed"].as_str() {
                    Some(time) => time.to_owned(),
                    None if source["kind"] == "dotnet-store" => "(read directly)".into(),
                    None => "-".into(),
                };
                let mut state = text("status");
                if let Some(error) = source["last_error"].as_str() {
                    state = format!("{state}; last error: {error}");
                }
                writeln!(
                    output,
                    "{:<24} {:<13} {:>12} {:>10}  {:<24} {state}",
                    text("name"),
                    text("kind"),
                    source["records"].as_u64().unwrap_or_default(),
                    megabytes(source["bytes"].as_u64().unwrap_or_default()),
                    indexed
                )?;
            }
            if sources.is_empty() {
                writeln!(
                    output,
                    "(no sources: 'latticelog roots add <folder>' registers a folder of service logs)"
                )?;
            }
            for warning in status["warnings"].as_array().into_iter().flatten() {
                writeln!(output, "warning: {}", warning.as_str().unwrap_or_default())?;
            }
            let errors = status["errors"].as_array().cloned().unwrap_or_default();
            if !errors.is_empty() {
                writeln!(output)?;
                writeln!(output, "Recent errors ({}, newest last):", errors.len())?;
                for error in errors.iter().rev().take(10).rev() {
                    writeln!(output, "  {}", error.as_str().unwrap_or_default())?;
                }
            }
            Ok(0)
        }
        "install" => {
            let registration = registration()?;
            let plan = registration.install_plan(args.get("method"))?;
            if args.has("dry-run") {
                writeln!(output, "Would register: {plan}")?;
                for (path, content, _) in &plan.write {
                    writeln!(output, "--- {}", path.display())?;
                    writeln!(output, "{content}")?;
                }
                return Ok(0);
            }
            if let Some(existing) = registration.detect().filter(|m| *m != plan.method) {
                writeln!(output, "Removing the previous registration ({existing})")?;
                registration.apply(&registration.uninstall_plan(existing)?)?;
            }
            writeln!(output, "Registering: {plan}")?;
            registration.apply(&plan)?;
            writeln!(
                output,
                "Service registered ({}, starts at logon, runs as {}, 127.0.0.1 only).",
                plan.method, registration.user_id
            )?;
            if args.has("no-start") {
                return Ok(0);
            }
            if let Some(endpoint) = service::running(&layout) {
                writeln!(
                    output,
                    "A service is already running (pid {}); 'latticelog service restart' switches to the registered one.",
                    endpoint.pid
                )?;
                return Ok(0);
            }
            let started = (!layout.explicit && registration.start_registered(&plan.method))
                .then(|| service::wait_running(&layout, Duration::from_secs(30)))
                .flatten()
                .or_else(|| service::ensure_running(&layout, Duration::from_secs(30), &mut log));
            match started {
                Some(endpoint) => writeln!(
                    output,
                    "Service running (pid {}, 127.0.0.1:{}).",
                    endpoint.pid, endpoint.port
                )?,
                None => writeln!(
                    output,
                    "Registered, but it did not answer within 30 s; see {}.",
                    service::Paths::of(&layout).log.display()
                )?,
            }
            Ok(0)
        }
        "uninstall" => {
            let registration = registration()?;
            let method = registration.detect();
            if args.has("dry-run") {
                match method {
                    None => writeln!(output, "Not registered; nothing to remove.")?,
                    Some(method) => writeln!(
                        output,
                        "Would run: {}",
                        registration.uninstall_plan(method)?
                    )?,
                }
                return Ok(0);
            }
            if service::stop(&layout, Duration::from_secs(30)) {
                writeln!(output, "Stopped the service.")?;
            }
            let Some(method) = method else {
                writeln!(output, "The service was not registered; nothing to remove.")?;
                return Ok(0);
            };
            registration.apply(&registration.uninstall_plan(method)?)?;
            writeln!(output, "Service unregistered ({method}).")?;
            writeln!(
                output,
                "Indexes and migrated sources stay in {}; your original log files were never changed.",
                layout.data.display()
            )?;
            Ok(0)
        }
        "ui" => open_console(&layout, args.has("open"), output, diagnostics),
        other => Err(Error::usage(format!(
            "unknown service action {other:?}; expected run, start, stop, restart or status"
        ))),
    }
}

/// Indexes new complete lines of SDK (Python) source folders into their stores.
/// Commands that only read a store, and so also take the name of a source (`store_or_source`).
const READS_A_SOURCE: [&str; 13] = [
    "inspect", "verify", "query", "tail", "stats", "export", "schema", "event", "related", "trace",
    "context", "overview", "errors",
];

/// The store a read command works on: the folder or file given, or, when nothing exists at that path, the store of the
/// source with that name (case ignored) as `latticelog sources` lists it, such as an SDK folder or a migrated log
/// under a registered root. That source is indexed first, so what its service wrote since the last pass is included.
fn store_or_source(argument: &str, diagnostics: &mut impl Write) -> Result<PathBuf, Error> {
    let path = Path::new(argument);
    if path.exists() {
        return Ok(path.to_path_buf());
    }
    let missing = || {
        Error::not_found(&format!(
            "{argument}: no such folder or file, and no source with that name (latticelog sources lists them)"
        ))
    };
    let layout = catalog::Layout::resolve(None).map_err(|_| missing())?;
    let mut found = catalog::Catalog::discover(&layout, None).map_err(|_| missing())?;
    let key = argument.to_lowercase();
    found
        .sources
        .retain(|source| source.name.to_lowercase() == key);
    if found.sources.is_empty() {
        return Err(missing());
    }
    refresh(&found, diagnostics)?;
    let source = &found.sources[0];
    if !source.has_store() {
        return Err(Error::not_found(&format!(
            "source {:?} has nothing indexed yet",
            source.name
        )));
    }
    Ok(source.store.clone())
}

fn refresh(found: &catalog::Catalog, diagnostics: &mut impl Write) -> Result<(), Error> {
    for source in &found.sources {
        if source.migration().is_some() {
            if source.indexed() {
                match migration::Migrator::update(source) {
                    Ok(0) => {}
                    Ok(count) => writeln!(
                        diagnostics,
                        "{}: indexed {count} new record(s)",
                        source.name
                    )?,
                    Err(error) => writeln!(
                        diagnostics,
                        "{}: indexed 0 new record(s) — {error}",
                        source.name
                    )?,
                }
            }
            continue;
        }
        let files = source.index_files();
        if files.is_empty() {
            continue;
        }
        let checkpoint = source.store.parent().map_or_else(
            || source.store.join("checkpoint.json"),
            |dir| dir.join("checkpoint.json"),
        );
        match local::index_sdk_files(&source.store, &checkpoint, &files) {
            Ok(0) => {}
            Ok(count) => writeln!(
                diagnostics,
                "{}: indexed {count} new record(s)",
                source.name
            )?,
            Err(error) => writeln!(
                diagnostics,
                "{}: indexed 0 new record(s) — {error}",
                source.name
            )?,
        }
    }
    Ok(())
}

/// `roots|allow add|remove|list [<folder>]`: per-user folders of the source catalog.
fn folder_command(command: &str, args: &Args, output: &mut impl Write) -> Result<u8, Error> {
    let layout = catalog::Layout::resolve(args.get("config-dir").map(Path::new))?;
    match args
        .positional
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()[..]
    {
        ["list"] | [] => {
            let config = layout.config_snapshot()?;
            for folder in config[command].as_array().into_iter().flatten() {
                writeln!(output, "{}", folder.as_str().unwrap_or_default())?;
            }
        }
        [action @ ("add" | "remove"), folder] => {
            let path = catalog::absolute(Path::new(folder))?;
            if action == "add" && !path.is_dir() {
                return Err(Error::not_found(&format!(
                    "Folder '{}' does not exist.",
                    path.display()
                )));
            }
            // Through the service when one runs: it applies the change to the config.json it reads.
            let edit = serde_json::json!({"kind": "folder", "list": command, "action": action, "folder": path});
            let (changed, file) = match service::edit_config(&layout, edit)? {
                Some(reply) => (
                    reply["changed"] == true,
                    reply["config"]["path"].as_str().map(str::to_owned),
                ),
                None => (layout.edit_folders(command, action, &path)?, None),
            };
            let file =
                file.unwrap_or_else(|| layout.config.join("config.json").display().to_string());
            let root = path.clone();
            let path = path.display();
            match (action, changed) {
                ("add", true) => writeln!(output, "Added {path} to {command} ({file}).")?,
                ("add", false) => writeln!(output, "{path} is already in {command}.")?,
                (_, true) => writeln!(output, "Removed {path} from {command}.")?,
                _ => {
                    writeln!(output, "{path} was not in {command}.")?;
                    return Ok(2);
                }
            }
            if action == "add" && command == "roots" {
                let found = catalog::Catalog::discover_file(&layout, None)?;
                let under: Vec<&str> = found
                    .sources
                    .iter()
                    .filter(|s| s.path.starts_with(&root))
                    .map(|s| s.name.as_str())
                    .collect();
                if under.is_empty() {
                    writeln!(output, "No sources found there yet.")?;
                } else {
                    writeln!(output, "Sources found there: {}", under.join(", "))?;
                }
            }
        }
        _ => {
            return Err(Error::usage(format!(
                "usage: {command} add|remove|list [<folder>]"
            )));
        }
    }
    Ok(0)
}

/// `setup`, `update` and `mcp install|uninstall`.
fn install_command(command: &str, args: &Args, output: &mut impl Write) -> Result<u8, Error> {
    let config_dir = args
        .get("config-dir")
        .map(|dir| catalog::absolute(Path::new(dir)))
        .transpose()?;
    let mut out: Vec<u8> = Vec::new();
    let code = match command {
        "update" => {
            if !args.positional.is_empty() {
                return Err(Error::usage("update takes no positional argument"));
            }
            install::update(
                &install::Update {
                    repository: args.get("repo"),
                    version: args.get("version"),
                    prerelease: args.has("prerelease"),
                    check: args.has("check"),
                    force: args.has("force"),
                    yes: args.has("yes"),
                    install_dir: args.get("install-dir"),
                    config_dir: args.get("config-dir"),
                },
                &mut out,
            )?
        }
        "setup" => {
            if !args.positional.is_empty() {
                return Err(Error::usage("setup takes no positional argument"));
            }
            let layout = catalog::Layout::resolve(config_dir.as_deref())?;
            if args.has("uninstall") {
                install::uninstall(
                    &install::Uninstall {
                        config_dir,
                        install_dir: args.get("install-dir"),
                        dry_run: args.has("dry-run"),
                        keep_files: args.has("keep-files"),
                        remove_data: args.has("remove-data"),
                    },
                    &layout,
                    &mut out,
                )?
            } else {
                install::setup(
                    &install::Setup {
                        config_dir,
                        install_dir: args.get("install-dir"),
                        clients: args.get("clients"),
                        method: args.get("method"),
                        yes: args.has("yes"),
                        dry_run: args.has("dry-run"),
                        no_service: args.has("no-service"),
                        no_path: args.has("no-path"),
                        updating: args.has("updating"),
                    },
                    &layout,
                    &mut out,
                )?
            }
        }
        _ => {
            let client = args.get("client").ok_or_else(|| {
                Error::usage(
                    "Usage: latticelog mcp install|uninstall --client claude-desktop|claude-code|cursor|vscode [--scope user|project]",
                )
            })?;
            if args.positional.len() != 1 {
                return Err(Error::usage(
                    "mcp install|uninstall takes no other positional argument",
                ));
            }
            if args.positional[0] == "install" {
                install::mcp_install(
                    &install::McpInstall {
                        client,
                        scope: args.get("scope"),
                        project: args.get("project"),
                        config_file: args.get("config-file"),
                        name: args.get("name"),
                        command: args.get("command"),
                        no_project: args.has("no-project"),
                        yes: args.has("yes"),
                        dry_run: args.has("dry-run"),
                    },
                    &mut out,
                )?
            } else {
                install::mcp_uninstall(
                    client,
                    args.get("scope"),
                    args.get("project"),
                    args.get("config-file"),
                    args.get("name"),
                    false,
                    &mut out,
                )?
            }
        }
    };
    output.write_all(&out)?;
    Ok(code)
}

/// Digits grouped by thousands (`12,345`), as the managed CLI prints counts.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `migrate <path|glob> --name SOURCE [--follow]` and `migrate <path|glob> --preview`.
fn migrate_command(args: &Args, output: &mut impl Write) -> Result<u8, Error> {
    let [path] = &args.positional[..] else {
        return Err(Error::usage(
            "Usage: latticelog migrate <path|glob> --name <source> [--follow] [--preview]",
        ));
    };
    let layout = catalog::Layout::resolve(args.get("config-dir").map(Path::new))?;
    let found = catalog::Catalog::discover(&layout, args.get("project").map(Path::new))?;
    let migrator = migration::Migrator::new(&found);
    if args.has("preview") {
        write_json(output, &migrator.preview(path)?, true)?;
        return Ok(0);
    }
    let name = args
        .get("name")
        .ok_or_else(|| Error::usage("migrate requires --name <source> (or --preview)."))?;
    let (report, created) = migrator.migrate(path, name, args.has("follow"))?;
    if args.get("format") == Some("json") {
        write_json(output, &report, true)?;
        return Ok(0);
    }
    let count = |key: &str| grouped(report[key].as_u64().unwrap_or_default());
    writeln!(
        output,
        "{} source '{}': {} record(s) imported, {} in total.",
        if created { "Created" } else { "Updated" },
        report["source"].as_str().unwrap_or(name),
        count("records_imported"),
        count("records_total")
    )?;
    writeln!(
        output,
        "Unparsed lines kept as text: {} (total {}); mapping: {}.",
        count("unparsed_lines_kept_as_text"),
        count("unparsed_lines_total"),
        report["loss_report"].as_str().unwrap_or_default()
    )?;
    writeln!(
        output,
        "Size: {} bytes of originals -> {} bytes after compaction; {:.1} s.",
        count("original_bytes"),
        count("final_store_bytes"),
        report["elapsed_ms"].as_f64().unwrap_or_default() / 1000.0
    )?;
    for warning in report["warnings"].as_array().into_iter().flatten() {
        writeln!(output, "warning: {}", warning.as_str().unwrap_or_default())?;
    }
    writeln!(
        output,
        "Originals were only read (not modified, moved or deleted)."
    )?;
    Ok(0)
}

fn retention_text(age: Option<&str>, mb: Option<u64>) -> String {
    [
        age.map(|a| format!("max age {a}")),
        mb.map(|m| format!("max {m} MiB")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// `sources retention [<name>|*] [--max-age 30d] [--max-mb N] [--clear]`: retention of LatticeLog's own copies.
fn retention_command(args: &Args, output: &mut impl Write) -> Result<u8, Error> {
    let layout = catalog::Layout::resolve(args.get("config-dir").map(Path::new))?;
    // Through the service when one runs: it applies the change to the config.json it reads.
    let edit = |edit: Value| -> Result<(bool, Value), Error> {
        if let Some(reply) = service::edit_config(&layout, edit.clone())? {
            return Ok((reply["changed"] == true, reply["config"].clone()));
        }
        let changed = match edit["kind"].as_str() {
            Some("retention") => layout.edit_retention(
                edit["name"].as_str().unwrap_or_default(),
                edit["max_age"].as_str(),
                edit["max_mb"].as_u64(),
                edit["clear"] == true,
            )?,
            _ => false,
        };
        Ok((changed, layout.config_snapshot()?))
    };
    let Some(name) = args.positional.get(1) else {
        let (_, config) = edit(serde_json::json!({"kind": "get"}))?;
        let mut entries: Vec<(String, Value)> = config["retention"]
            .as_object()
            .map(|table| table.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        if entries.is_empty() {
            writeln!(
                output,
                "No retention configured: LatticeLog's indexes and migrated sources keep everything."
            )?;
        }
        for (name, setting) in entries {
            let label = if name == "*" {
                "* (default)".to_owned()
            } else {
                name
            };
            writeln!(
                output,
                "{label:<24} {}",
                retention_text(setting["max_age"].as_str(), setting["max_mb"].as_u64())
            )?;
        }
        return Ok(0);
    };
    if args.has("clear") {
        let (removed, _) =
            edit(serde_json::json!({"kind": "retention", "name": name, "clear": true}))?;
        if removed {
            writeln!(output, "Retention for {name} removed.")?;
        } else {
            writeln!(output, "No retention was set for {name}.")?;
        }
        return Ok(0);
    }
    let age = args.get("max-age");
    let mb = args
        .get("max-mb")
        .map(|mb| {
            mb.parse::<u64>()
                .ok()
                .filter(|mb| *mb > 0)
                .ok_or_else(|| Error::usage("--max-mb must be positive."))
        })
        .transpose()?;
    if age.is_none() && mb.is_none() {
        return Err(Error::usage(
            "Usage: latticelog sources retention <name|*> --max-age 30d and/or --max-mb N (or --clear)",
        ));
    }
    if let Some(age) = age
        && !catalog::valid_duration(age)
    {
        return Err(Error::usage(format!(
            "'{age}' is not a duration like 90s, 15m, 2h or 30d."
        )));
    }
    edit(
        serde_json::json!({"kind": "retention", "name": name, "max_age": age, "max_mb": mb, "clear": false}),
    )?;
    writeln!(
        output,
        "Retention for {}: {}. Applied by the background service to LatticeLog's own copies (indexes, migrated sources), never to your original files or .NET stores.",
        if name == "*" {
            "all sources (default)"
        } else {
            name
        },
        retention_text(age, mb)
    )?;
    Ok(0)
}

/// `sources` and catalog-wide `mcp`: the named sources of the configured roots and project.
fn catalog_command(
    command: &str,
    args: &Args,
    output: &mut impl Write,
    diagnostics: &mut impl Write,
) -> Result<u8, Error> {
    if command == "sources" && args.positional.first().map(String::as_str) == Some("retention") {
        return retention_command(args, output);
    }
    if !args.positional.is_empty() {
        return Err(Error::usage(format!(
            "{command} takes no positional argument"
        )));
    }
    let layout = catalog::Layout::resolve(args.get("config-dir").map(Path::new))?;
    let project = args.get("project").map(Path::new);
    if command == "mcp" {
        let no_service = args.has("no-service")
            || env::var("LATTICELOG_NO_SERVICE").is_ok_and(|v| matches!(v.as_str(), "1" | "true"));
        if no_service {
            mcp_stdio::run(
                || {
                    let found = catalog::Catalog::discover(&layout, project)?;
                    refresh(&found, &mut io::sink())?;
                    Ok(found)
                },
                "in-process",
                io::stdin().lock(),
                output,
            )?;
            return Ok(0);
        }
        output.flush()?;
        shim::run(
            shim::Options {
                layout,
                project: project.map(Path::to_path_buf),
                no_service,
                refresh: refresh_silently,
            },
            io::stdin().lock(),
            Box::new(io::stdout()),
        )?;
        return Ok(0);
    }
    let found = catalog::Catalog::discover(&layout, project)?;
    if !args.has("no-refresh") {
        refresh(&found, diagnostics)?;
    }
    let rows: Vec<Value> = found
        .sources
        .iter()
        .map(catalog::Source::describe)
        .collect();
    let mut warnings = found.warnings.clone();
    warnings.dedup();
    match args.get("format").unwrap_or("text") {
        "json" => write_json(
            output,
            &serde_json::json!({"sources": rows, "warnings": warnings}),
            true,
        )?,
        "text" => {
            for row in &rows {
                let text = |key: &str| row[key].as_str().unwrap_or("-").to_owned();
                writeln!(
                    output,
                    "{:<24} {:<13} {:>12} records  {} .. {}  {}",
                    text("name"),
                    text("kind"),
                    row["records"].as_u64().unwrap_or_default(),
                    text("first_time"),
                    text("last_time"),
                    text("path"),
                )?;
            }
            for warning in &warnings {
                writeln!(diagnostics, "warning: {warning}")?;
            }
            let roots: Vec<String> = found
                .roots
                .iter()
                .map(|r| r.display().to_string())
                .collect();
            writeln!(
                diagnostics,
                "-- {} source(s); roots: {}",
                rows.len(),
                if roots.is_empty() {
                    "(none)".to_owned()
                } else {
                    roots.join("; ")
                }
            )?;
        }
        other => {
            return Err(Error::usage(format!(
                "unsupported format {other:?} for sources"
            )));
        }
    }
    Ok(0)
}

fn export(
    path: &Path,
    args: &Args,
    format: &str,
    output: &mut (impl Write + Send),
    diagnostics: &mut impl Write,
) -> Result<u8, Error> {
    let kind = match format {
        "llog-jsonl" => None,
        "otlp-json" => Some(local::ExportFormat::Otlp),
        "raw" => Some(local::ExportFormat::Raw),
        _ => {
            return Err(Error::usage(
                "export requires --format llog-jsonl|otlp-json|raw",
            ));
        }
    };
    if args.has("stdout") == args.has("output") || args.has("force") && args.has("stdout") {
        return Err(Error::usage(
            "export requires exactly one of --stdout or --output FILE [--force]",
        ));
    }
    let store = LocalStore::open(path)?;
    let run = |out: &mut (dyn Write + Send)| -> Result<(bool, Option<(u64, String)>), Error> {
        let mut out = out;
        match kind {
            None => Ok((store.export(args.scope(), &mut out)?, None)),
            Some(kind) => {
                let (partial, records, fidelity) =
                    store.export_format(args.scope(), kind, &mut out)?;
                Ok((partial, Some((records, fidelity))))
            }
        }
    };
    let (partial, summary) = if let Some(destination) = args.get("output") {
        let destination = Path::new(destination);
        let mut options = fs::OpenOptions::new();
        options.write(true);
        if args.has("force") {
            options.create(true).truncate(true);
        } else {
            options.create_new(true);
        }
        let mut file = BufWriter::new(options.open(destination)?);
        match run(&mut file).and_then(|outcome| {
            file.flush()?;
            Ok(outcome)
        }) {
            Ok(outcome) if !outcome.0 => outcome,
            outcome => {
                drop(file);
                fs::remove_file(destination)?;
                return outcome.map(|_| 4);
            }
        }
    } else {
        run(output)?
    };
    if let Some((records, fidelity)) = summary {
        writeln!(
            diagnostics,
            "exported {records} record(s) as {format}; fidelity: {fidelity}"
        )?;
    }
    Ok(if partial { 4 } else { 0 })
}

fn print_query(
    output: &mut impl Write,
    diagnostics: &mut impl Write,
    data: &Value,
    format: &str,
    pretty: bool,
    tail: bool,
) -> Result<(), Error> {
    if format == "json" {
        return write_json(output, data, pretty);
    }
    for event in data["events"].as_array().into_iter().flatten() {
        print_event(output, event, format)?;
    }
    let coverage = &data["coverage"];
    let partial = coverage["partial_results"] == true;
    if format == "jsonl" && (partial || !tail && coverage["truncated"] == true) {
        write_json(
            diagnostics,
            &serde_json::json!({
                "next_cursor": coverage["next_cursor"], "truncated": coverage["truncated"],
                "partial": partial, "partial_reason": coverage["partial_reason"],
            }),
            false,
        )?;
    } else if format == "text" {
        if !tail {
            writeln!(diagnostics, "-- {} event(s)", coverage["returned"])?;
            if let Some(cursor) = coverage["next_cursor"].as_str() {
                writeln!(diagnostics, "-- more results: --cursor {cursor}")?;
            }
        }
        if partial {
            writeln!(
                diagnostics,
                "-- PARTIAL: {}",
                string(&coverage["partial_reason"])
            )?;
        }
    }
    if let Some(plan) = data["plan"].as_str() {
        writeln!(diagnostics, "{plan}")?;
    }
    Ok(())
}

fn print_event(output: &mut impl Write, event: &Value, format: &str) -> io::Result<()> {
    if format == "jsonl" {
        serde_json::to_writer(&mut *output, event)?;
        return writeln!(output);
    }
    write!(
        output,
        "{} {:<5} ",
        string(&event["time"]),
        string(&event["severity"])
    )?;
    for key in [
        "service",
        "event",
        "message",
        "body",
        "attributes",
        "trace_id",
        "exception",
    ] {
        if key == "body" && !event["message"].is_null() {
            continue;
        }
        if let Some(value) = event.get(key) {
            let rendered = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            write!(output, "{} ", rendered.replace(['\r', '\n'], " "))?;
        }
    }
    writeln!(
        output,
        "#{}",
        string(&event["ref"]).rsplit('/').next().unwrap_or_default()
    )
}

fn follow(
    path: &Path,
    initial: &LocalStore,
    selection: Selection,
    format: &str,
    output: &mut (impl Write + Send),
    diagnostics: &mut impl Write,
) -> Result<u8, Error> {
    output.flush()?;
    let mut sequence = initial.last_sequence();
    loop {
        thread::sleep(Duration::from_millis(250));
        let current = LocalStore::open(path)?;
        if current.store_id() != initial.store_id() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "store identity changed while following",
            )
            .into());
        }
        if !current.partial() && current.last_sequence() <= sequence {
            continue;
        }
        let partial = current.read_after(selection.clone(), sequence, |event| {
            print_event(output, &event, format)
        })?;
        output.flush()?;
        if partial {
            writeln!(
                diagnostics,
                "-- PARTIAL: follow could not read the complete snapshot"
            )?;
            return Ok(4);
        }
        sequence = current.last_sequence();
    }
}

fn write_json(output: &mut impl Write, value: &Value, pretty: bool) -> Result<(), Error> {
    let result = if pretty {
        serde_json::to_writer_pretty(&mut *output, value)
    } else {
        serde_json::to_writer(&mut *output, value)
    };
    result.map_err(io::Error::from)?;
    writeln!(output)?;
    Ok(())
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
