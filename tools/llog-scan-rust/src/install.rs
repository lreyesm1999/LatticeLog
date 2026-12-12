//! Installation commands, as the managed CLI has them: `mcp install|uninstall` (an entry in an MCP client's config
//! file), `setup` (this executable in a per-user folder, on PATH, with the service registered and MCP clients
//! configured), `setup --uninstall`, and `update` (the newest GitHub release, checksum verified, installed by its own
//! `setup`).
use crate::{catalog, registration, service};
use llog_scan::server::local::{Error, Json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, BufRead, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// The version this build reports: the release tag's when the release workflow sets `LATTICELOG_VERSION`.
pub const VERSION: &str = match option_env!("LATTICELOG_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

pub const CLIENTS: [&str; 4] = ["claude-desktop", "claude-code", "cursor", "vscode"];
pub const DEFAULT_REPOSITORY: &str = "lreyesm1999/LatticeLog";

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn home() -> PathBuf {
    env_dir(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default()
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "latticelog.exe"
    } else {
        "latticelog"
    }
}

fn stamp() -> String {
    chrono::DateTime::<chrono::Utc>::from(SystemTime::now())
        .format("%Y%m%d%H%M%S")
        .to_string()
}

/// Asks a yes/no question on the terminal; `default` when the answer is empty.
fn confirm(question: &str, default: bool) -> bool {
    print!("{question} [{}] ", if default { "Y/n" } else { "y/N" });
    let _ = io::stdout().flush();
    let mut answer = String::new();
    if io::stdin().lock().read_line(&mut answer).is_err() {
        return false;
    }
    match answer.trim().to_lowercase().as_str() {
        "" => default,
        "y" | "yes" => true,
        _ => false,
    }
}

// ------------------------------------------------------------------ mcp install / uninstall

/// The config file of an MCP client, the key holding its servers, and whether it uses VS Code's entry style.
pub fn resolve_client(
    client: &str,
    scope: &str,
    project: &Path,
) -> Result<(PathBuf, &'static str, bool), Error> {
    let home = home();
    let app_dir = |app: &str| {
        if cfg!(windows) {
            env_dir("APPDATA").unwrap_or_default().join(app)
        } else if cfg!(target_os = "macos") {
            home.join("Library").join("Application Support").join(app)
        } else {
            home.join(".config").join(app)
        }
    };
    Ok(match (client, scope) {
        ("claude-desktop", _) => (
            app_dir("Claude").join("claude_desktop_config.json"),
            "mcpServers",
            false,
        ),
        ("claude-code", "user") => (home.join(".claude.json"), "mcpServers", false),
        ("claude-code", _) => (project.join(".mcp.json"), "mcpServers", false),
        ("cursor", "project") => (
            project.join(".cursor").join("mcp.json"),
            "mcpServers",
            false,
        ),
        ("cursor", _) => (home.join(".cursor").join("mcp.json"), "mcpServers", false),
        ("vscode", "user") => (
            app_dir("Code").join("User").join("mcp.json"),
            "servers",
            true,
        ),
        ("vscode", _) => (project.join(".vscode").join("mcp.json"), "servers", true),
        _ => {
            return Err(Error::usage(
                "--client must be claude-desktop, claude-code, cursor or vscode.",
            ));
        }
    })
}

/// The command line that starts this build as an MCP server.
fn self_command() -> (String, Vec<String>) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("latticelog"));
    let stem = exe
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    // The windowless copy runs the service; MCP clients start the console executable next to it.
    let exe = if stem == "latticelogw" {
        exe.with_file_name(exe_name())
    } else {
        exe
    };
    if matches!(stem.as_str(), "latticelog" | "latticelogw") {
        (exe.display().to_string(), vec!["mcp".into()])
    } else {
        ("latticelog".into(), vec!["mcp".into()])
    }
}

/// Removes `//` and `/* */` comments and trailing commas outside strings (JSON with comments, as VS Code writes).
fn strip_jsonc(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut in_string) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 1;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        } else if c == ',' {
            // The next meaningful character, past whitespace and comments: a comma before } or ] is dropped.
            let mut j = i + 1;
            let next = loop {
                match (chars.get(j), chars.get(j + 1)) {
                    (Some(c), _) if c.is_whitespace() => j += 1,
                    (Some('/'), Some('/')) => {
                        while j < chars.len() && chars[j] != '\n' {
                            j += 1;
                        }
                    }
                    (Some('/'), Some('*')) => {
                        j += 2;
                        while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') {
                            j += 1;
                        }
                        j += 2;
                    }
                    (next, _) => break next.copied(),
                }
            };
            if !matches!(next, Some('}') | Some(']')) {
                out.push(c);
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// Reads a client config: `(root, had_comments)`; an empty object when the file does not exist.
fn read_config(file: &Path) -> Result<(Json, bool, bool), Error> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((Json::Object(Vec::new()), false, false));
        }
        Err(error) => return Err(error.into()),
    };
    let not_object = || Error::usage(format!("{} is not a JSON object.", file.display()));
    match Json::parse_document(text.as_bytes()) {
        Ok(root @ Json::Object(_)) => Ok((root, false, true)),
        Ok(_) => Err(not_object()),
        Err(_) => match Json::parse_document(strip_jsonc(&text).as_bytes()) {
            Ok(root @ Json::Object(_)) => Ok((root, true, true)),
            Ok(_) => Err(not_object()),
            Err(error) => Err(Error::usage(format!(
                "{} is not valid JSON ({error}); fix it or pass --config-file.",
                file.display()
            ))),
        },
    }
}

/// Writes `root` over `file`, keeping the previous file as `<file>.latticelog-backup-<time>`. Returns the backup.
fn write_config(file: &Path, root: &Json, existed: bool) -> Result<Option<PathBuf>, Error> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut backup = None;
    if existed {
        let base = format!("{}.latticelog-backup-{}", file.display(), stamp());
        let mut candidate = PathBuf::from(&base);
        let mut n = 2;
        while candidate.exists() {
            candidate = PathBuf::from(format!("{base}-{n}"));
            n += 1;
        }
        fs::copy(file, &candidate)?;
        backup = Some(candidate);
    }
    let staging = PathBuf::from(format!("{}.latticelog-tmp", file.display()));
    fs::write(&staging, root.to_pretty() + "\n")?;
    fs::rename(&staging, file)?;
    Ok(backup)
}

pub struct McpInstall<'a> {
    pub client: &'a str,
    pub scope: Option<&'a str>,
    pub project: Option<&'a str>,
    pub config_file: Option<&'a str>,
    pub name: Option<&'a str>,
    pub command: Option<&'a str>,
    pub no_project: bool,
    pub yes: bool,
    pub dry_run: bool,
}

/// `mcp install --client X [--scope user|project]`: adds or replaces the LatticeLog entry of an MCP client.
pub fn mcp_install(o: &McpInstall<'_>, output: &mut dyn Write) -> Result<u8, Error> {
    let project = catalog::absolute(Path::new(o.project.unwrap_or(".")))?;
    let scope = o
        .scope
        .unwrap_or(if matches!(o.client, "claude-code" | "vscode") {
            "project"
        } else {
            "user"
        });
    let (mut file, key, vscode) = resolve_client(o.client, scope, &project)?;
    if let Some(config_file) = o.config_file {
        file = catalog::absolute(Path::new(config_file))?;
    }
    let server = o.name.unwrap_or("latticelog");
    let (command, mut args) = match o.command {
        Some(command) => (command.to_owned(), vec!["mcp".to_owned()]),
        None => self_command(),
    };
    // Clients that do not start the server in the project folder get it explicitly, so latticelog.toml is found.
    if (scope == "user" || o.client == "claude-desktop")
        && !o.no_project
        && let Ok(Some(toml)) = catalog::find_project(&project)
        && let Some(dir) = toml.parent()
    {
        args.push("--project".into());
        args.push(dir.display().to_string());
    }
    let mut entry = Json::Object(Vec::new());
    if vscode {
        entry.set("type", Json::string("stdio"));
    }
    entry.set("command", Json::string(&command));
    entry.set(
        "args",
        Json::Array(args.iter().map(|a| Json::string(a)).collect()),
    );
    let mut env = Json::Object(Vec::new());
    for name in ["LATTICELOG_CONFIG_DIR", "LATTICELOG_DATA_DIR"] {
        if let Ok(value) = std::env::var(name).map(|v| v.trim().to_owned())
            && !value.is_empty()
        {
            env.set(name, Json::string(&value));
        }
    }
    if env != Json::Object(Vec::new()) {
        entry.set("env", env);
    }
    let (mut root, had_comments, existed) = read_config(&file)?;
    match root.field(key) {
        None => {
            root.set(key, Json::Object(Vec::new()));
        }
        Some(Json::Object(_)) => {}
        Some(_) => {
            return Err(Error::usage(format!(
                "{}: '{key}' is not an object.",
                file.display()
            )));
        }
    }
    let current = root
        .field(key)
        .and_then(|servers| servers.field(server))
        .cloned();
    if current.as_ref() == Some(&entry) {
        writeln!(
            output,
            "'{server}' is already configured in {}; nothing to do.",
            file.display()
        )?;
        return Ok(0);
    }
    let needs_consent = current.is_some() || had_comments;
    root.field_mut(key).unwrap().set(server, entry.clone());
    if o.dry_run {
        let why = match (&current, had_comments) {
            (Some(_), _) => " (needs confirmation: replaces an existing entry)",
            (None, true) => " (needs confirmation: comments would be lost)",
            _ => "",
        };
        writeln!(output, "Would write {}{why}:", file.display())?;
        writeln!(output, "{}", root.to_pretty())?;
        return Ok(0);
    }
    if needs_consent && !o.yes {
        let why = match &current {
            Some(current) => format!(
                "{} already has an MCP server named '{server}':\n{}\nReplace it with:\n{}",
                file.display(),
                current.to_pretty(),
                entry.to_pretty()
            ),
            None => format!(
                "{} contains comments, which this JSON rewrite cannot keep (a backup is made).",
                file.display()
            ),
        };
        if !io::stdin().is_terminal() {
            return Err(Error::usage(format!(
                "{why}\nNot changed. Re-run with --yes to overwrite, or --name <other> to add a second entry."
            )));
        }
        println!("{why}");
        if !confirm("Overwrite?", false) {
            writeln!(output, "Not changed.")?;
            return Ok(0);
        }
    }
    let backup = write_config(&file, &root, existed)?;
    writeln!(
        output,
        "{} MCP server '{server}' in {}{}.",
        if current.is_none() {
            "Added"
        } else {
            "Replaced"
        },
        file.display(),
        backup.map_or(String::new(), |b| format!(
            " (previous file saved as {})",
            b.display()
        ))
    )?;
    writeln!(
        output,
        "Command: {command} {}. Restart {} to load it.",
        args.join(" "),
        o.client
    )?;
    Ok(0)
}

/// `mcp uninstall --client X [--scope user|project]`: removes the entry (a backup of the file is kept).
pub fn mcp_uninstall(
    client: &str,
    scope: Option<&str>,
    project: Option<&str>,
    config_file: Option<&str>,
    name: Option<&str>,
    quiet_when_missing: bool,
    output: &mut dyn Write,
) -> Result<u8, Error> {
    let project = catalog::absolute(Path::new(project.unwrap_or(".")))?;
    let scope = scope.unwrap_or(if matches!(client, "claude-code" | "vscode") {
        "project"
    } else {
        "user"
    });
    let (mut file, key, _) = resolve_client(client, scope, &project)?;
    if let Some(config_file) = config_file {
        file = catalog::absolute(Path::new(config_file))?;
    }
    let server = name.unwrap_or("latticelog");
    let (mut root, _, existed) = read_config(&file)?;
    let removed = existed
        && root
            .field_mut(key)
            .is_some_and(|servers| servers.remove_field(server).is_some());
    if !removed {
        if !quiet_when_missing {
            writeln!(
                output,
                "No MCP server named '{server}' in {}; nothing to do.",
                file.display()
            )?;
        }
        return Ok(0);
    }
    let backup = write_config(&file, &root, true)?.unwrap_or_default();
    writeln!(
        output,
        "Removed MCP server '{server}' from {} (previous file saved as {}).",
        file.display(),
        backup.display()
    )?;
    Ok(0)
}

// ------------------------------------------------------------------ setup

pub fn default_install_dir() -> PathBuf {
    if cfg!(windows) {
        env_dir("LOCALAPPDATA")
            .unwrap_or_default()
            .join("Programs")
            .join("LatticeLog")
    } else {
        home().join(".local").join("bin")
    }
}

/// The short command `llog` next to the executable: a .cmd and a tiny sh script on Windows, a symlink elsewhere.
fn write_short_alias(dir: &Path, output: &mut dyn Write) -> io::Result<()> {
    let made = if cfg!(windows) {
        fs::write(dir.join("llog.cmd"), "@\"%~dp0latticelog.exe\" %*\r\n").and_then(|()| {
            fs::write(
                dir.join("llog"),
                "#!/bin/sh\nexec \"$(dirname \"$0\")/latticelog.exe\" \"$@\"\n",
            )
        })
    } else {
        #[cfg(unix)]
        {
            let link = dir.join("llog");
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(exe_name(), &link)
        }
        #[cfg(not(unix))]
        Ok(())
    };
    match made {
        Ok(()) => writeln!(output, "Short command llog (same as latticelog)."),
        Err(error) => writeln!(
            output,
            "Could not create the short command 'llog' in {}: {error}. 'latticelog' still works.",
            dir.display()
        ),
    }
}

fn same_dir(a: &str, b: &Path) -> bool {
    let trim = |s: &str| s.trim_end_matches(['\\', '/']).to_owned();
    let (a, b) = (trim(a), trim(&b.display().to_string()));
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

/// The user's PATH from the registry (Windows), through PowerShell so the change is broadcast to new terminals.
fn user_path() -> Option<String> {
    let (code, text) = registration::run_command(
        "powershell.exe",
        &[
            "-NoProfile".into(),
            "-Command".into(),
            "[Environment]::GetEnvironmentVariable('Path','User')".into(),
        ],
    );
    (code == 0).then_some(text)
}

fn set_user_path(value: &str) -> bool {
    // The value travels in an environment variable, never in the command line (no quoting issues).
    let mut command = std::process::Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-Command",
            "[Environment]::SetEnvironmentVariable('Path', $env:LATTICELOG_NEW_PATH, 'User')",
        ])
        .env("LATTICELOG_NEW_PATH", value)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command.status().is_ok_and(|s| s.success())
}

fn ensure_on_path(dir: &Path, output: &mut dyn Write) -> io::Result<()> {
    if cfg!(windows) {
        let Some(user) = user_path() else {
            return writeln!(
                output,
                "Could not read your user PATH; add {} to it yourself.",
                dir.display()
            );
        };
        if user.split(';').any(|p| !p.is_empty() && same_dir(p, dir)) {
            return Ok(());
        }
        let value = if user.is_empty() {
            dir.display().to_string()
        } else {
            format!("{};{}", user.trim_end_matches(';'), dir.display())
        };
        if set_user_path(&value) {
            writeln!(output, "Added to your user PATH (new terminals see it).")
        } else {
            writeln!(
                output,
                "Could not change your user PATH; add {} to it yourself.",
                dir.display()
            )
        }
    } else {
        let path = std::env::var("PATH").unwrap_or_default();
        if path.split(':').any(|p| same_dir(p, dir)) {
            return Ok(());
        }
        writeln!(output, "{} is not on your PATH.", dir.display())?;
        writeln!(
            output,
            "Add it in your shell profile, for example: export PATH=\"{}:$PATH\"",
            dir.display()
        )
    }
}

fn remove_from_path(dir: &Path, output: &mut dyn Write) -> io::Result<()> {
    if !cfg!(windows) {
        return Ok(());
    }
    let Some(user) = user_path() else {
        return Ok(());
    };
    let parts: Vec<&str> = user.split(';').filter(|p| !p.is_empty()).collect();
    let kept: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|p| !same_dir(p, dir))
        .collect();
    if kept.len() != parts.len() && set_user_path(&kept.join(";")) {
        writeln!(output, "Removed from your user PATH: {}", dir.display())?;
    }
    Ok(())
}

pub struct Setup<'a> {
    pub config_dir: Option<PathBuf>,
    pub install_dir: Option<&'a str>,
    pub clients: Option<&'a str>,
    pub method: Option<&'a str>,
    pub yes: bool,
    pub dry_run: bool,
    pub no_service: bool,
    pub no_path: bool,
    pub updating: bool,
}

fn choose_clients(list: Option<&str>, yes: bool) -> Result<Vec<String>, Error> {
    if let Some(list) = list {
        if list.is_empty() || list == "none" {
            return Ok(Vec::new());
        }
        let chosen: Vec<String> = list
            .split(',')
            .map(|c| c.trim().to_owned())
            .filter(|c| !c.is_empty())
            .collect();
        if let Some(unknown) = chosen.iter().find(|c| !CLIENTS.contains(&c.as_str())) {
            return Err(Error::usage(format!(
                "Unknown client '{unknown}'. Use a comma-separated list of {}, or none.",
                CLIENTS.join(", ")
            )));
        }
        return Ok(chosen);
    }
    if yes || !io::stdin().is_terminal() {
        return Ok(Vec::new());
    }
    println!(
        "Add LatticeLog to which MCP clients? (user-wide entries; existing files are backed up)"
    );
    let mut picked = Vec::new();
    for client in CLIENTS {
        let detected = resolve_client(client, "user", Path::new("."))
            .ok()
            .and_then(|(file, _, _)| file.parent().map(Path::is_dir))
            .unwrap_or(false);
        if confirm(
            &format!("  {client}{}?", if detected { " (found)" } else { "" }),
            detected,
        ) {
            picked.push(client.to_owned());
        }
    }
    Ok(picked)
}

/// `setup`: copies this executable to a per-user folder (and onto the user's PATH), registers and starts the
/// service, and adds LatticeLog to the MCP clients the user picks.
pub fn setup(o: &Setup<'_>, layout: &catalog::Layout, output: &mut dyn Write) -> Result<u8, Error> {
    let this = std::env::current_exe()?;
    let install_dir = match o.install_dir {
        Some(dir) => catalog::absolute(Path::new(dir))?,
        None => default_install_dir(),
    };
    let target = install_dir.join(exe_name());
    let clients = choose_clients(o.clients, o.yes)?;
    if !o.updating {
        writeln!(output, "LatticeLog setup {VERSION}")?;
        writeln!(output, "  Executable   {}", target.display())?;
        writeln!(
            output,
            "  Service      {}",
            if o.no_service {
                "not registered (--no-service)"
            } else {
                "per user, starts at logon, 127.0.0.1 only"
            }
        )?;
        writeln!(
            output,
            "  MCP clients  {}",
            if clients.is_empty() {
                "none".into()
            } else {
                clients.join(", ")
            }
        )?;
        writeln!(
            output,
            "  PATH         {}\n",
            if o.no_path {
                "unchanged (--no-path)".into()
            } else {
                install_dir.display().to_string()
            }
        )?;
    }
    if o.dry_run {
        writeln!(output, "Dry run: nothing changed.")?;
        return Ok(0);
    }
    // 1. copy (stop a running service first: on Windows its executable cannot be replaced while it runs)
    if !catalog::same_path(&catalog::absolute(&this)?, &target) {
        // Only a service running from the install folder holds the executable that is replaced.
        let runs_here = service::running(layout).is_some_and(|endpoint| {
            endpoint
                .exe
                .as_deref()
                .and_then(Path::parent)
                .is_some_and(|dir| catalog::same_path(dir, &install_dir))
        });
        if runs_here && service::stop(layout, Duration::from_secs(30)) {
            writeln!(output, "Stopped the service to replace its executable.")?;
        }
        fs::create_dir_all(&install_dir)?;
        let staging = install_dir.join(format!("{}.new", exe_name()));
        fs::copy(&this, &staging)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staging, fs::Permissions::from_mode(0o755))?;
        }
        let aside = registration::replace_file(&staging, &target)?;
        writeln!(
            output,
            "Installed {} {VERSION} in {}.",
            exe_name(),
            install_dir.display()
        )?;
        if aside {
            writeln!(
                output,
                "The previous version is still in use (probably by an MCP client): it was moved aside and the next setup removes it. Restart your AI tools to load the new version."
            )?;
        }
    }
    write_short_alias(&install_dir, output)?;
    // 2. PATH
    if !o.no_path {
        ensure_on_path(&install_dir, output)?;
    }
    // 3. service
    if !o.no_service {
        let command = if cfg!(windows) {
            registration::windowless_copy(&target).unwrap_or_else(|| target.clone())
        } else {
            target.clone()
        };
        let mut reg =
            registration::Registration::for_this_user(o.config_dir.clone(), layout.data.clone())?;
        reg.command = command;
        register(&reg, o.method, true, layout, output)?;
    }
    // 4. MCP clients
    let command = target.display().to_string();
    for client in &clients {
        let install = McpInstall {
            client,
            scope: Some("user"),
            project: None,
            config_file: None,
            name: None,
            command: Some(&command),
            no_project: true,
            yes: o.yes,
            dry_run: false,
        };
        if let Err(error) = mcp_install(&install, output) {
            writeln!(io::stderr(), "{client}: {error}")?;
        }
    }
    if o.updating {
        return Ok(0);
    }
    writeln!(output, "\nLatticeLog is ready ({VERSION}).")?;
    if !clients.is_empty() {
        writeln!(
            output,
            "Restart {} so they load the LatticeLog MCP server.",
            clients.join(", ")
        )?;
    }
    writeln!(output, "Next:")?;
    writeln!(
        output,
        "  llog roots add <folder>   register the folder your services write logs into"
    )?;
    writeln!(
        output,
        "  llog service status       sources, last indexed time, disk use, errors"
    )?;
    writeln!(
        output,
        "  llog ui                   web console in your browser (llog = latticelog)"
    )?;
    writeln!(
        output,
        "\nUninstall: llog setup --uninstall [--remove-data]"
    )?;
    Ok(0)
}

/// Registers the service with the OS (replacing a registration of another method) and starts it when asked.
pub fn register(
    reg: &registration::Registration,
    method: Option<&str>,
    start: bool,
    layout: &catalog::Layout,
    output: &mut dyn Write,
) -> Result<(), Error> {
    let plan = reg.install_plan(method)?;
    if let Some(existing) = reg.detect().filter(|m| *m != plan.method) {
        writeln!(output, "Removing the previous registration ({existing})")?;
        reg.apply(&reg.uninstall_plan(existing)?)?;
    }
    if reg.is_current(&plan) {
        // Registering again (schtasks /Create /F right after replacing the executable) is what antivirus behaviour
        // rules read as persistence; when nothing would change, leave the registration alone.
        writeln!(
            output,
            "Service already registered ({}, starts at logon, runs as {}, 127.0.0.1 only).",
            plan.method, reg.user_id
        )?;
    } else {
        writeln!(output, "Registering: {plan}")?;
        reg.apply(&plan)?;
        writeln!(
            output,
            "Service registered ({}, starts at logon, runs as {}, 127.0.0.1 only).",
            plan.method, reg.user_id
        )?;
    }
    if !start {
        return Ok(());
    }
    if let Some(endpoint) = service::running(layout) {
        writeln!(
            output,
            "A service is already running (pid {}); 'latticelog service restart' switches to the registered one.",
            endpoint.pid
        )?;
        return Ok(());
    }
    let mut log = |message: &str| {
        let _ = writeln!(io::stderr(), "{message}");
    };
    let started = (!layout.explicit && reg.start_registered(&plan.method))
        .then(|| service::wait_running(layout, Duration::from_secs(30)))
        .flatten()
        .or_else(|| service::ensure_running(layout, Duration::from_secs(30), &mut log));
    match started {
        Some(endpoint) => writeln!(
            output,
            "Service running (pid {}, 127.0.0.1:{}).",
            endpoint.pid, endpoint.port
        )?,
        None => writeln!(
            output,
            "Registered, but it did not answer within 30 s; see {}.",
            service::Paths::of(layout).log.display()
        )?,
    }
    Ok(())
}

pub struct Uninstall<'a> {
    pub config_dir: Option<PathBuf>,
    pub install_dir: Option<&'a str>,
    pub dry_run: bool,
    pub keep_files: bool,
    pub remove_data: bool,
}

/// `setup --uninstall`: stops and unregisters the service, removes the MCP client entries, the PATH entry and the
/// files; keeps the data folder unless `--remove-data`.
pub fn uninstall(
    o: &Uninstall<'_>,
    layout: &catalog::Layout,
    output: &mut dyn Write,
) -> Result<u8, Error> {
    let install_dir = match o.install_dir {
        Some(dir) => catalog::absolute(Path::new(dir))?,
        None => default_install_dir(),
    };
    writeln!(
        output,
        "LatticeLog uninstall{}",
        if o.dry_run { " (dry run)" } else { "" }
    )?;
    writeln!(output, "  From  {}\n", install_dir.display())?;
    if o.dry_run {
        writeln!(
            output,
            "  stop the service, remove its registration, remove 'latticelog' from {} user configs,",
            CLIENTS.join("/")
        )?;
        writeln!(
            output,
            "  remove {} from PATH{}{}.",
            install_dir.display(),
            if o.keep_files {
                String::new()
            } else {
                format!(", delete {}", install_dir.join(exe_name()).display())
            },
            if o.remove_data {
                format!(", delete the data folder {}", layout.data.display())
            } else {
                String::new()
            }
        )?;
        return Ok(0);
    }
    if service::stop(layout, Duration::from_secs(30)) {
        writeln!(output, "Stopped the service.")?;
    }
    let reg = registration::Registration::for_this_user(o.config_dir.clone(), layout.data.clone())?;
    match reg.detect() {
        Some(method) => {
            reg.apply(&reg.uninstall_plan(method)?)?;
            writeln!(output, "Service unregistered ({method}).")?;
        }
        None => writeln!(output, "The service was not registered.")?,
    }
    for client in CLIENTS {
        if let Err(error) = mcp_uninstall(client, Some("user"), None, None, None, true, output) {
            writeln!(io::stderr(), "{client}: {error}")?;
        }
    }
    remove_from_path(&install_dir, output)?;
    if o.keep_files {
        // The Windows installer (MSI) removes the files itself, after this command; deleting them here would race it.
        writeln!(output, "Left the files in place (--keep-files).")?;
    } else {
        delete_installed_files(&install_dir, output)?;
    }
    if o.remove_data {
        if layout.data.is_dir() {
            fs::remove_dir_all(&layout.data)?;
            writeln!(
                output,
                "Deleted the data folder {} (indexes and migrated sources; your original logs were never inside it).",
                layout.data.display()
            )?;
        }
    } else {
        writeln!(
            output,
            "Kept your data: {}, {} (--remove-data deletes the data folder).",
            layout.data.display(),
            layout.config.display()
        )?;
    }
    writeln!(output, "\nLatticeLog is uninstalled.")?;
    Ok(0)
}

fn delete_installed_files(dir: &Path, output: &mut dyn Write) -> io::Result<()> {
    let mut names: Vec<String> = vec![exe_name().into(), "llog".into()];
    if cfg!(windows) {
        names.extend(["latticelogw.exe".into(), "llog.cmd".into()]);
    }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains(".old-") {
            names.push(name);
        }
    }
    let this = std::env::current_exe().ok();
    let mut later = Vec::new();
    for file in names.iter().map(|n| dir.join(n)).filter(|f| f.is_file()) {
        let running = this.as_ref().is_some_and(|t| catalog::same_path(t, &file));
        if running && cfg!(windows) {
            later.push(file);
            continue;
        }
        match fs::remove_file(&file) {
            Ok(()) => writeln!(output, "Deleted {}", file.display())?,
            Err(_) => later.push(file),
        }
    }
    if later.is_empty() {
        return Ok(());
    }
    if cfg!(windows) {
        // This executable is running: delete it (and the folder, if left empty) right after this process exits.
        let files: Vec<String> = later
            .iter()
            .map(|f| format!("\"{}\"", f.display()))
            .collect();
        let script = format!(
            "ping -n 3 127.0.0.1 >nul & del /f /q {} & rmdir \"{}\" 2>nul",
            files.join(" "),
            dir.display()
        );
        let mut command = std::process::Command::new("cmd.exe");
        command
            .args(["/d", "/c", &script])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000 | 0x0000_0008);
        }
        let _ = command.spawn();
        writeln!(
            output,
            "Scheduled for deletion a few seconds after this command exits: {}",
            files.join(", ")
        )
    } else {
        writeln!(
            output,
            "Delete manually: {}",
            later
                .iter()
                .map(|f| f.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

// ------------------------------------------------------------------ update

/// The release asset of the native build for this OS and architecture; `None` when none is built.
pub fn asset_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("latticelog-win-x64.exe"),
        ("linux", "x86_64") => Some("latticelog-linux-x64"),
        _ => None,
    }
}

/// The hash `sha256sum` recorded for `file` in a SHA256SUMS text.
pub fn expected_hash(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let line = line.trim();
        let (hash, name) = line.split_at_checked(64)?;
        (name.starts_with(' ') && name.trim_start_matches([' ', '*']) == file)
            .then(|| hash.to_lowercase())
    })
}

/// Semantic Versioning 2.0 precedence (build metadata ignored); invalid versions rank lowest.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn parse(v: &str) -> Option<([u64; 3], Vec<String>)> {
        let v = v.trim().trim_start_matches('v');
        let v = v.split('+').next()?;
        let (main, pre) = match v.split_once('-') {
            Some((main, pre)) => (main, pre.split('.').map(str::to_owned).collect::<Vec<_>>()),
            None => (v, Vec::new()),
        };
        let parts: Vec<&str> = main.split('.').collect();
        if parts.len() != 3 || pre.iter().any(String::is_empty) {
            return None;
        }
        let mut core = [0; 3];
        for (slot, part) in core.iter_mut().zip(parts) {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *slot = part.parse().ok()?;
        }
        Some((core, pre))
    }
    match (parse(a), parse(b)) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some((ca, pa)), Some((cb, pb))) => {
            ca.cmp(&cb)
                .then_with(|| match (pa.is_empty(), pb.is_empty()) {
                    (true, true) => Ordering::Equal,
                    // A release ranks above its pre-releases: 1.2.0 > 1.2.0-beta.1.
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    _ => {
                        for (x, y) in pa.iter().zip(&pb) {
                            let order = match (x.parse::<u64>(), y.parse::<u64>()) {
                                (Ok(x), Ok(y)) => x.cmp(&y),
                                (Ok(_), Err(_)) => Ordering::Less,
                                (Err(_), Ok(_)) => Ordering::Greater,
                                _ => x.cmp(y),
                            };
                            if order != Ordering::Equal {
                                return order;
                            }
                        }
                        pa.len().cmp(&pb.len())
                    }
                })
        }
    }
}

struct Release {
    tag: String,
    version: String,
    page: String,
    prerelease: bool,
    assets: Vec<(String, String)>,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .into()
}

fn get(agent: &ureq::Agent, url: &str) -> Result<ureq::http::Response<ureq::Body>, Error> {
    // GitHub requires a User-Agent; a generic one, nothing about this user or machine.
    let response = agent
        .get(url)
        .header("User-Agent", "latticelog-updater/1")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| Error::usage(format!("Could not reach {url}: {e}")))?;
    match response.status().as_u16() {
        200..=299 => Ok(response),
        404 => Err(Error::not_found(&format!("Not found: {url}"))),
        status => Err(Error::usage(format!("GitHub answered {status} for {url}."))),
    }
}

fn get_json(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value, Error> {
    let text = get(agent, url)?
        .body_mut()
        .with_config()
        .limit(16 << 20)
        .read_to_string()
        .map_err(|e| Error::usage(format!("Could not read {url}: {e}")))?;
    serde_json::from_str(&text).map_err(|e| Error::usage(format!("{url}: {e}")))
}

fn release(value: &serde_json::Value) -> Release {
    let tag = value["tag_name"].as_str().unwrap_or_default().to_owned();
    Release {
        version: tag.trim_start_matches('v').to_owned(),
        page: value["html_url"].as_str().unwrap_or_default().to_owned(),
        prerelease: value["prerelease"] == true,
        assets: value["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                Some((
                    a["name"].as_str()?.to_owned(),
                    a["browser_download_url"].as_str()?.to_owned(),
                ))
            })
            .collect(),
        tag,
    }
}

/// This executable's folder when it is a `setup` install (the `llog` alias is next to it).
fn installed_dir() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_owned();
    (dir.join("llog").is_file() || dir.join("llog.cmd").is_file()).then_some(dir)
}

pub struct Update<'a> {
    pub repository: Option<&'a str>,
    pub version: Option<&'a str>,
    pub prerelease: bool,
    pub check: bool,
    pub force: bool,
    pub yes: bool,
    pub install_dir: Option<&'a str>,
    pub config_dir: Option<&'a str>,
}

/// `update`: installs the newest GitHub release of the native build over this one.
pub fn update(o: &Update<'_>, output: &mut dyn Write) -> Result<u8, Error> {
    let repository = o
        .repository
        .map(str::to_owned)
        .or_else(|| {
            std::env::var("LATTICELOG_UPDATE_REPO")
                .ok()
                .filter(|r| !r.is_empty())
        })
        .unwrap_or_else(|| DEFAULT_REPOSITORY.into());
    let valid = repository.split_once('/').is_some_and(|(owner, name)| {
        owner
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
            && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    });
    if !valid {
        return Err(Error::usage(format!(
            "'{repository}' is not an owner/name repository."
        )));
    }
    let asset = asset_name().ok_or_else(|| {
        Error::usage("There is no release build for this platform; build from source and run 'latticelog setup'.")
    })?;
    let agent = agent();
    let found = match o.version {
        Some(version) => {
            let tag = if version.starts_with('v') {
                version.to_owned()
            } else {
                format!("v{version}")
            };
            release(&get_json(
                &agent,
                &format!("https://api.github.com/repos/{repository}/releases/tags/{tag}"),
            )?)
        }
        None => {
            let list = get_json(
                &agent,
                &format!("https://api.github.com/repos/{repository}/releases?per_page=30"),
            )?;
            let all: Vec<Release> = list
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["draft"] != true)
                .map(release)
                // Only releases that carry the native build.
                .filter(|r| r.assets.iter().any(|(name, _)| name == asset))
                .filter(|r| compare_versions(&r.version, "0.0.0-0") != std::cmp::Ordering::Less)
                .collect();
            let stable = all.iter().any(|r| !r.prerelease);
            all.into_iter()
                .filter(|r| o.prerelease || !stable || !r.prerelease)
                .max_by(|a, b| compare_versions(&a.version, &b.version))
                .ok_or_else(|| {
                    Error::not_found(&format!("No release with {asset} found in {repository}."))
                })?
        }
    };
    let newer = compare_versions(&found.version, VERSION);
    writeln!(output, "LatticeLog update")?;
    writeln!(output, "  Installed  {VERSION}")?;
    writeln!(
        output,
        "  {:<9}  {}{}",
        if o.version.is_none() {
            "Latest"
        } else {
            "Requested"
        },
        found.version,
        if found.prerelease {
            "  pre-release"
        } else {
            ""
        }
    )?;
    writeln!(output, "  Release    {}\n", found.page)?;
    if o.check {
        if newer == std::cmp::Ordering::Greater {
            writeln!(output, "An update is available: run 'llog update'.")?;
        } else {
            writeln!(output, "Up to date.")?;
        }
        return Ok(0);
    }
    if o.version.is_none() && newer != std::cmp::Ordering::Greater && !o.force {
        writeln!(output, "Up to date: nothing to install.")?;
        return Ok(0);
    }
    let url = |name: &str| {
        found
            .assets
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, u)| u.clone())
    };
    let (Some(asset_url), Some(sums_url)) = (url(asset), url("SHA256SUMS")) else {
        return Err(Error::not_found(&format!(
            "Release {} has no {asset} or SHA256SUMS.",
            found.tag
        )));
    };
    let question = format!(
        "Install {} now? The service restarts; data and settings are kept.",
        found.version
    );
    if !o.yes && io::stdin().is_terminal() && !confirm(&question, true) {
        writeln!(output, "Nothing changed.")?;
        return Ok(0);
    }
    let work = std::env::temp_dir().join(format!("latticelog-update-{}", std::process::id()));
    fs::create_dir_all(&work)?;
    let outcome = (|| -> Result<u8, Error> {
        let exe = work.join(exe_name());
        let mut response = get(&agent, &asset_url)?;
        let mut reader = response.body_mut().with_config().limit(1 << 30).reader();
        let mut file = fs::File::create(&exe)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0; 1 << 16];
        let mut size = 0u64;
        loop {
            let n = reader.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hasher.update(&buffer[..n]);
            file.write_all(&buffer[..n])?;
            size += n as u64;
        }
        drop(file);
        writeln!(
            output,
            "Downloaded {asset} ({:.1} MB).",
            size as f64 / 1_048_576.0
        )?;
        let sums = get(&agent, &sums_url)?
            .body_mut()
            .read_to_string()
            .map_err(|e| Error::usage(format!("Could not read SHA256SUMS: {e}")))?;
        let expected = expected_hash(&sums, asset).ok_or_else(|| {
            Error::usage(format!(
                "SHA256SUMS of {} has no line for {asset}.",
                found.tag
            ))
        })?;
        let actual = hex_digest(&hasher.finalize(), false);
        if expected != actual {
            return Err(Error::usage(format!(
                "Checksum mismatch for {asset}: expected {expected}, got {actual}. Nothing was installed."
            )));
        }
        writeln!(output, "Checksum verified (SHA-256 {}…).", &actual[..16])?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
        }
        // The new version installs itself: same install folder as this one, no change to the MCP client entries.
        let mut command = std::process::Command::new(&exe);
        command.args(["setup", "--yes", "--updating", "--clients", "none"]);
        if let Some(dir) = o
            .install_dir
            .map(|d| catalog::absolute(Path::new(d)))
            .transpose()?
            .or_else(installed_dir)
        {
            command.arg("--install-dir").arg(dir);
        }
        if let Some(config) = o.config_dir {
            command
                .arg("--config-dir")
                .arg(catalog::absolute(Path::new(config))?);
        }
        let status = command.status()?;
        if status.success() {
            writeln!(
                output,
                "\nUpdated to LatticeLog {} ({VERSION} -> {}).",
                found.version, found.version
            )?;
            writeln!(output, "Restart your AI tools to load the new MCP server.")?;
        }
        Ok(status.code().map_or(10, |c| c as u8))
    })();
    if let Err(error) = fs::remove_dir_all(&work) {
        writeln!(io::stderr(), "(left {}: {error})", work.display())?;
    }
    outcome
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    fn versions_follow_semver_precedence() {
        assert_eq!(
            compare_versions("0.1.0-alpha.12", "0.1.0-alpha.9"),
            Ordering::Greater
        );
        assert_eq!(compare_versions("1.0.0", "1.0.0-rc.1"), Ordering::Greater);
        assert_eq!(compare_versions("v1.2.3", "1.2.3+build"), Ordering::Equal);
        assert_eq!(
            compare_versions("1.0.0-alpha", "1.0.0-alpha.1"),
            Ordering::Less
        );
        assert_eq!(compare_versions("1.0.0-1", "1.0.0-alpha"), Ordering::Less);
        assert_eq!(compare_versions("garbage", "0.0.1"), Ordering::Less);
    }

    #[test]
    fn checksums_are_found_by_file_name() {
        let hash = "a".repeat(64);
        let sums = format!(
            "{hash}  latticelog-win-x64.exe\n{}  other\n",
            "b".repeat(64)
        );
        assert_eq!(expected_hash(&sums, "latticelog-win-x64.exe"), Some(hash));
        assert_eq!(expected_hash(&sums, "missing"), None);
    }

    #[test]
    fn json_with_comments_and_trailing_commas_parses() {
        let text = "{\n  // servers\n  \"servers\": {\"a\": [1, 2,],}, /* end */\n}";
        let stripped = strip_jsonc(text);
        let root = Json::parse_document(stripped.as_bytes()).unwrap();
        assert!(root.field("servers").is_some());
        assert_eq!(
            strip_jsonc("{\"url\": \"http://x//y\"}"),
            "{\"url\": \"http://x//y\"}"
        );
    }
}
