//! Per-user registration of the background service, as `LatticeLog.Service.ServiceRegistration` does it (no
//! administrator rights, nothing system-wide):
//! - Windows: a Task Scheduler task started at the user's logon (`--method task`, default), or the per-user Run key
//!   (`--method run-key`). Both run `latticelogw.exe`, a copy of the executable marked as a GUI program, so no console
//!   window opens.
//! - Linux: a systemd user unit (`~/.config/systemd/user/latticelog.service`).
//! - macOS: a launchd agent (`~/Library/LaunchAgents/dev.latticelog.service.plist`).
//!
//! The service itself listens only on 127.0.0.1.
use llog_scan::server::local::Error;
use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub const TASK_NAME: &str = "LatticeLog";
pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const SYSTEMD_UNIT: &str = "latticelog.service";
pub const LAUNCHD_LABEL: &str = "dev.latticelog.service";

/// Runs an external command and returns its exit code and output (stdout then stderr, trimmed).
pub type Runner = dyn Fn(&str, &[String]) -> (i32, String);

pub fn run_command(file: &str, args: &[String]) -> (i32, String) {
    let mut command = Command::new(file);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    match command.output() {
        Ok(output) => (
            output.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
            .trim()
            .to_owned(),
        ),
        Err(error) => (-1, format!("{file}: {error}")),
    }
}

/// What install or uninstall does: files written or removed and commands run, in order.
pub struct Plan {
    pub method: String,
    pub description: String,
    /// Path, content, and whether the file is UTF-16 (Task Scheduler XML) rather than UTF-8.
    pub write: Vec<(PathBuf, String, bool)>,
    pub delete: Vec<PathBuf>,
    /// Program, arguments, and whether a failure is tolerated.
    pub commands: Vec<(String, Vec<String>, bool)>,
}

impl Plan {
    fn new(method: &str, description: String) -> Self {
        Self {
            method: method.into(),
            description,
            write: Vec::new(),
            delete: Vec::new(),
            commands: Vec::new(),
        }
    }
}

impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let quote = |s: &str| {
            if s.is_empty() || s.contains(' ') || s.contains('"') {
                format!("\"{}\"", s.replace('"', "\\\""))
            } else {
                s.to_owned()
            }
        };
        write!(f, "{}", self.description)?;
        for (path, _, _) in &self.write {
            write!(f, "\n  write  {}", path.display())?;
        }
        for (file, args, _) in &self.commands {
            let args: Vec<String> = args.iter().map(|a| quote(a)).collect();
            write!(f, "\n  run    {file} {}", args.join(" "))?;
        }
        for path in &self.delete {
            write!(f, "\n  delete {}", path.display())?;
        }
        Ok(())
    }
}

pub struct Registration {
    runner: Box<Runner>,
    pub command: PathBuf,
    pub config_dir: Option<PathBuf>,
    pub data_dir: PathBuf,
    pub platform: &'static str,
    pub home: PathBuf,
    pub user_id: String,
}

fn this_platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

impl Registration {
    /// The registration for this user and executable. `config_dir` is set only when it is not the default.
    pub fn for_this_user(config_dir: Option<PathBuf>, data_dir: PathBuf) -> Result<Self, Error> {
        let exe = std::env::current_exe()?;
        let command = if cfg!(windows) {
            windowless_copy(&exe).unwrap_or(exe)
        } else {
            exe
        };
        let platform = this_platform();
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        let home = PathBuf::from(var(if platform == "windows" {
            "USERPROFILE"
        } else {
            "HOME"
        }));
        let user_id = if platform == "windows" {
            format!("{}\\{}", var("USERDOMAIN"), var("USERNAME"))
        } else if !var("USER").is_empty() {
            var("USER")
        } else {
            run_command("id", &["-un".into()]).1
        };
        Ok(Self {
            runner: Box::new(run_command),
            command,
            config_dir,
            data_dir,
            platform,
            home,
            user_id,
        })
    }

    #[cfg(test)]
    fn with(
        runner: Box<Runner>,
        platform: &'static str,
        command: &str,
        config_dir: Option<&str>,
    ) -> Self {
        Self {
            runner,
            command: PathBuf::from(command),
            config_dir: config_dir.map(PathBuf::from),
            data_dir: PathBuf::from(if platform == "windows" {
                r"C:\Users\ana\AppData\Local\LatticeLog"
            } else {
                "/home/ana/.local/share/latticelog"
            }),
            platform,
            home: PathBuf::from(if platform == "windows" {
                r"C:\Users\ana"
            } else {
                "/home/ana"
            }),
            user_id: if platform == "windows" {
                r"PC\ana".into()
            } else {
                "ana".into()
            },
        }
    }

    fn run(&self, file: &str, args: &[&str]) -> (i32, String) {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        (self.runner)(file, &args)
    }

    pub fn default_method(&self) -> &'static str {
        match self.platform {
            "windows" => "task",
            "macos" => "launchd",
            _ => "systemd",
        }
    }

    pub fn systemd_unit_path(&self) -> PathBuf {
        self.home
            .join(".config")
            .join("systemd")
            .join("user")
            .join(SYSTEMD_UNIT)
    }

    pub fn launchd_plist_path(&self) -> PathBuf {
        self.home
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{LAUNCHD_LABEL}.plist"))
    }

    pub fn task_xml_path(&self) -> PathBuf {
        self.data_dir.join("service").join("latticelog-task.xml")
    }

    /// Arguments after the executable: `service run`, plus the config folder when it is not the default.
    pub fn run_args(&self) -> Vec<String> {
        let mut args = vec!["service".to_owned(), "run".to_owned()];
        if let Some(config) = &self.config_dir {
            args.push("--config-dir".into());
            args.push(config.display().to_string());
        }
        args
    }

    fn command_text(&self) -> String {
        self.command.display().to_string()
    }

    pub fn install_plan(&self, method: Option<&str>) -> Result<Plan, Error> {
        let method = method.unwrap_or(self.default_method());
        let args = self.run_args();
        Ok(match (self.platform, method) {
            ("windows", "task") => {
                let mut plan = Plan::new(
                    method,
                    format!(
                        "Task Scheduler task '{TASK_NAME}' for {}, started at logon (no administrator rights needed).",
                        self.user_id
                    ),
                );
                let xml = self.task_xml_path();
                plan.write.push((xml.clone(), self.task_xml(&args), true));
                plan.commands.push((
                    "schtasks".into(),
                    strings(&[
                        "/Create",
                        "/TN",
                        TASK_NAME,
                        "/XML",
                        &xml.display().to_string(),
                        "/F",
                    ]),
                    false,
                ));
                plan
            }
            ("windows", "run-key") => {
                let mut plan = Plan::new(
                    method,
                    format!("Per-user Run key value '{TASK_NAME}' (starts at logon)."),
                );
                let line: Vec<String> = std::iter::once(self.command_text())
                    .chain(args)
                    .map(|a| win_quote(&a))
                    .collect();
                plan.commands.push((
                    "reg".into(),
                    strings(&[
                        "add",
                        RUN_KEY,
                        "/v",
                        TASK_NAME,
                        "/t",
                        "REG_SZ",
                        "/d",
                        &line.join(" "),
                        "/f",
                    ]),
                    false,
                ));
                plan
            }
            ("linux", "systemd") => {
                let mut plan = Plan::new(
                    method,
                    format!(
                        "systemd user unit {SYSTEMD_UNIT} (systemctl --user), enabled at login."
                    ),
                );
                plan.write
                    .push((self.systemd_unit_path(), self.systemd_unit(&args), false));
                plan.commands.push((
                    "systemctl".into(),
                    strings(&["--user", "daemon-reload"]),
                    false,
                ));
                plan.commands.push((
                    "systemctl".into(),
                    strings(&["--user", "enable", SYSTEMD_UNIT]),
                    false,
                ));
                plan
            }
            ("macos", "launchd") => {
                let mut plan = Plan::new(
                    method,
                    format!("launchd agent {LAUNCHD_LABEL}, loaded at login."),
                );
                let plist = self.launchd_plist_path();
                plan.write
                    .push((plist.clone(), self.launchd_plist(&args), false));
                plan.commands.push((
                    "launchctl".into(),
                    strings(&[
                        "bootstrap",
                        &format!("gui/{}", self.uid()?),
                        &plist.display().to_string(),
                    ]),
                    false,
                ));
                plan
            }
            _ => {
                let alternative = if self.platform == "windows" {
                    " or run-key"
                } else {
                    ""
                };
                return Err(Error::usage(format!(
                    "Method '{method}' is not available on {} (use {}{alternative}).",
                    self.platform,
                    self.default_method()
                )));
            }
        })
    }

    pub fn uninstall_plan(&self, method: &str) -> Result<Plan, Error> {
        Ok(match (self.platform, method) {
            ("windows", "task") => {
                let mut plan = Plan::new(
                    method,
                    format!("Remove the Task Scheduler task '{TASK_NAME}'."),
                );
                plan.commands.push((
                    "schtasks".into(),
                    strings(&["/Delete", "/TN", TASK_NAME, "/F"]),
                    true,
                ));
                plan.delete.push(self.task_xml_path());
                plan
            }
            ("windows", "run-key") => {
                let mut plan = Plan::new(
                    method,
                    format!("Remove the per-user Run key value '{TASK_NAME}'."),
                );
                plan.commands.push((
                    "reg".into(),
                    strings(&["delete", RUN_KEY, "/v", TASK_NAME, "/f"]),
                    true,
                ));
                plan
            }
            ("linux", "systemd") => {
                let mut plan = Plan::new(
                    method,
                    format!("Disable and remove the systemd user unit {SYSTEMD_UNIT}."),
                );
                plan.commands.push((
                    "systemctl".into(),
                    strings(&["--user", "disable", "--now", SYSTEMD_UNIT]),
                    true,
                ));
                plan.delete.push(self.systemd_unit_path());
                plan.commands.push((
                    "systemctl".into(),
                    strings(&["--user", "daemon-reload"]),
                    true,
                ));
                plan
            }
            ("macos", "launchd") => {
                let mut plan = Plan::new(
                    method,
                    format!("Unload and remove the launchd agent {LAUNCHD_LABEL}."),
                );
                plan.commands.push((
                    "launchctl".into(),
                    strings(&["bootout", &format!("gui/{}/{LAUNCHD_LABEL}", self.uid()?)]),
                    true,
                ));
                plan.delete.push(self.launchd_plist_path());
                plan
            }
            _ => {
                return Err(Error::usage(format!(
                    "Method '{method}' is not available on {}.",
                    self.platform
                )));
            }
        })
    }

    /// Writes the plan's files and runs its commands; fails on the first required step that fails.
    pub fn apply(&self, plan: &Plan) -> Result<(), Error> {
        for (path, content, utf16) in &plan.write {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(path, file_bytes(content, *utf16))?;
        }
        for (file, args, may_fail) in &plan.commands {
            let (code, output) = (self.runner)(file, args);
            if code != 0 && !may_fail {
                return Err(Error::already_running(format!(
                    "'{file} {}' failed (exit {code}): {output}",
                    args.join(" ")
                )));
            }
        }
        for path in &plan.delete {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                // Best effort: a leftover file is rewritten by the next install.
                Err(_) => {}
            }
        }
        Ok(())
    }

    /// The installed method, or `None` when the service is not registered.
    pub fn detect(&self) -> Option<&'static str> {
        match self.platform {
            "windows" => {
                if self.run("schtasks", &["/Query", "/TN", TASK_NAME]).0 == 0 {
                    Some("task")
                } else if self.run("reg", &["query", RUN_KEY, "/v", TASK_NAME]).0 == 0 {
                    Some("run-key")
                } else {
                    None
                }
            }
            "macos" => self.launchd_plist_path().is_file().then_some("launchd"),
            _ => self.systemd_unit_path().is_file().then_some("systemd"),
        }
    }

    /// True when the plan's method is the one registered and every file the plan writes is already on disk with the
    /// same content: applying it again would change nothing. A plan that writes no file (run-key) is never current.
    pub fn is_current(&self, plan: &Plan) -> bool {
        self.detect() == Some(plan.method.as_str()) && files_match(plan)
    }

    /// Starts the registered service through its manager (outside the caller's process tree). False when the method
    /// cannot start on demand (run-key) or the manager refused.
    pub fn start_registered(&self, method: &str) -> bool {
        match method {
            "task" => self.run("schtasks", &["/Run", "/TN", TASK_NAME]).0 == 0,
            "systemd" => self.run("systemctl", &["--user", "start", SYSTEMD_UNIT]).0 == 0,
            "launchd" => match self.uid() {
                Ok(uid) => {
                    self.run(
                        "launchctl",
                        &["kickstart", &format!("gui/{uid}/{LAUNCHD_LABEL}")],
                    )
                    .0 == 0
                }
                Err(_) => false,
            },
            _ => false,
        }
    }

    fn uid(&self) -> Result<String, Error> {
        let (code, output) = self.run("id", &["-u"]);
        let uid = output.trim();
        if code == 0 && !uid.is_empty() {
            Ok(uid.to_owned())
        } else {
            Err(Error::usage("could not read the user id ('id -u')."))
        }
    }

    pub fn task_xml(&self, args: &[String]) -> String {
        let arguments: Vec<String> = args.iter().map(|a| win_quote(a)).collect();
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>LatticeLog background service: indexes local log sources and serves MCP clients on 127.0.0.1 only. Remove with 'latticelog service uninstall'.</Description>
    <URI>\{TASK_NAME}</URI>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>3</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>"#,
            user = xml_escape(&self.user_id),
            command = xml_escape(&self.command_text()),
            arguments = xml_escape(&arguments.join(" ")),
        )
    }

    pub fn systemd_unit(&self, args: &[String]) -> String {
        let quote = |s: &str| {
            format!(
                "\"{}\"",
                s.replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('%', "%%")
            )
        };
        let exec: Vec<String> = std::iter::once(self.command_text())
            .chain(args.iter().cloned())
            .map(|a| quote(&a))
            .collect();
        format!(
            "[Unit]\nDescription=LatticeLog background service (indexes local log sources, serves MCP clients on 127.0.0.1)\n\
             Documentation=https://github.com/lreyesm1999/LatticeLog\n\n[Service]\nType=simple\nExecStart={}\n\
             Restart=on-failure\nRestartSec=5\n\n[Install]\nWantedBy=default.target\n",
            exec.join(" ")
        )
    }

    pub fn launchd_plist(&self, args: &[String]) -> String {
        let items: Vec<String> = std::iter::once(self.command_text())
            .chain(args.iter().cloned())
            .map(|a| format!("    <string>{}</string>", xml_escape(&a)))
            .collect();
        let log = xml_escape(
            &self
                .data_dir
                .join("service")
                .join("launchd.log")
                .display()
                .to_string(),
        );
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LAUNCHD_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
{items}
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardOutPath</key>
  <string>{log}</string>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#,
            items = items.join("\n"),
        )
    }
}

/// How the registration is described in `service status`.
pub fn describe(method: Option<&str>) -> &'static str {
    match method {
        Some("task") => "Task Scheduler task 'LatticeLog' (starts at logon)",
        Some("run-key") => "per-user Run key (starts at logon)",
        Some("systemd") => "systemd user unit latticelog.service",
        Some("launchd") => "launchd agent dev.latticelog.service",
        _ => "not registered ('latticelog service install' makes it start at logon)",
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Windows command-line quoting (CommandLineToArgvW rules).
pub fn win_quote(text: &str) -> String {
    if !text.is_empty() && !text.contains([' ', '\t', '"']) {
        return text.to_owned();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in text.chars() {
        if c == '\\' {
            backslashes += 1;
            continue;
        }
        if c == '"' {
            out.push_str(&"\\".repeat(backslashes * 2 + 1));
        } else {
            out.push_str(&"\\".repeat(backslashes));
        }
        out.push(c);
        backslashes = 0;
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

// ------------------------------------------------------------------ Windows: a console-less copy

/// `latticelogw.exe` next to `exe`: the same program with its PE subsystem set to GUI (like python.exe and
/// pythonw.exe), so the background service runs without a console window. Created or refreshed when missing or
/// older than the executable. `None` when it cannot be made (read-only folder, not a PE file).
pub fn windowless_copy(exe: &Path) -> Option<PathBuf> {
    if !cfg!(windows)
        || !exe
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    let stem = exe.file_stem()?.to_string_lossy();
    if stem.ends_with('w')
        && exe
            .with_file_name(format!("{}.exe", &stem[..stem.len() - 1]))
            .is_file()
    {
        return Some(exe.to_owned()); // already the windowless copy
    }
    let copy = exe.with_file_name(format!("{stem}w.exe"));
    let source = fs::metadata(exe).ok()?;
    let current = fs::metadata(&copy).ok().is_some_and(|target| {
        target.len() == source.len()
            && target
                .modified()
                .ok()
                .zip(source.modified().ok())
                .is_some_and(|(t, s)| t >= s)
    });
    if current {
        return Some(copy);
    }
    let made = (|| -> io::Result<bool> {
        let mut bytes = fs::read(exe)?;
        if !set_gui_subsystem(&mut bytes) {
            return Ok(false);
        }
        // One staging file per process: several clients may start the service at the same moment.
        let mut staging = copy.clone().into_os_string();
        staging.push(format!(".{}.tmp", std::process::id()));
        let staging = PathBuf::from(staging);
        fs::write(&staging, &bytes)?;
        replace_file(&staging, &copy)?;
        Ok(true)
    })();
    match made {
        Ok(true) => Some(copy),
        _ => copy.is_file().then_some(copy),
    }
}

/// Moves `new_file` over `target`. A running executable cannot be overwritten on Windows but it can be renamed:
/// the old file is moved aside as `<name>.old-<time>` and deleted by a later call once nothing runs it.
/// Returns whether the previous file was in use and moved aside.
pub fn replace_file(new_file: &Path, target: &Path) -> io::Result<bool> {
    if let Some(dir) = target.parent() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().contains(".old-") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    match fs::rename(new_file, target) {
        Ok(()) => Ok(false),
        Err(_) if target.is_file() => {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let mut aside = target.to_owned().into_os_string();
            aside.push(format!(".old-{stamp}"));
            fs::rename(target, &aside)?;
            fs::rename(new_file, target)?;
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

/// Sets the PE optional header's subsystem from console (3) to GUI (2). False when `pe` is not a console PE file.
pub fn set_gui_subsystem(pe: &mut [u8]) -> bool {
    if pe.len() < 0x40 || &pe[..2] != b"MZ" {
        return false;
    }
    let lfanew = i32::from_le_bytes(pe[0x3C..0x40].try_into().unwrap());
    let Ok(lfanew) = usize::try_from(lfanew) else {
        return false;
    };
    if lfanew == 0 || lfanew + 24 + 70 > pe.len() || &pe[lfanew..lfanew + 4] != b"PE\0\0" {
        return false;
    }
    let subsystem = lfanew + 24 + 68; // same offset in PE32 and PE32+ optional headers
    match (pe[subsystem], pe[subsystem + 1]) {
        (2, 0) => true,
        (3, 0) => {
            pe[subsystem] = 2;
            true
        }
        _ => false,
    }
}

/// The bytes `apply` writes for a file: UTF-8, or UTF-16 LE with a byte-order mark (Task Scheduler XML).
fn file_bytes(content: &str, utf16: bool) -> Vec<u8> {
    if utf16 {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(content.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    } else {
        content.as_bytes().to_vec()
    }
}

/// Every file the plan writes exists with exactly the bytes it would write (false for a plan without files).
fn files_match(plan: &Plan) -> bool {
    !plan.write.is_empty()
        && plan.write.iter().all(|(path, content, utf16)| {
            fs::read(path).is_ok_and(|bytes| bytes == file_bytes(content, *utf16))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn recorder(exit: i32) -> (Box<Runner>, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&calls);
        let runner = move |file: &str, args: &[String]| {
            seen.lock()
                .unwrap()
                .push(format!("{file} {}", args.join(" ")));
            if file == "id" {
                (0, "1000".into())
            } else {
                (exit, String::new())
            }
        };
        (Box::new(runner), calls)
    }

    #[test]
    fn windows_task_runs_the_windowless_copy_with_quoted_arguments() {
        let (runner, _) = recorder(0);
        let reg = Registration::with(
            runner,
            "windows",
            r"C:\Program Files\LatticeLog\latticelogw.exe",
            Some(r"D:\cfg dir"),
        );
        let plan = reg.install_plan(None).unwrap();
        assert_eq!(plan.method, "task");
        let (path, xml, utf16) = &plan.write[0];
        assert!(utf16);
        assert_eq!(path.file_name().unwrap(), "latticelog-task.xml");
        assert_eq!(path.parent().unwrap().file_name().unwrap(), "service");
        assert!(xml.contains(r"<Command>C:\Program Files\LatticeLog\latticelogw.exe</Command>"));
        assert!(
            xml.contains(
                r#"<Arguments>service run --config-dir &quot;D:\cfg dir&quot;</Arguments>"#
            ),
            "{xml}"
        );
        assert!(xml.contains(r"<UserId>PC\ana</UserId>"));
        assert_eq!(
            plan.commands[0].1[..4],
            strings(&["/Create", "/TN", "LatticeLog", "/XML"])
        );
        let key = reg.install_plan(Some("run-key")).unwrap();
        assert!(key.commands[0].1.contains(&r#""C:\Program Files\LatticeLog\latticelogw.exe" service run --config-dir "D:\cfg dir""#.to_owned()));
        assert!(reg.install_plan(Some("systemd")).is_err());
    }

    #[test]
    fn linux_and_macos_files_follow_the_managed_templates() {
        let (runner, calls) = recorder(0);
        let reg = Registration::with(runner, "linux", "/opt/latticelog/latticelog", None);
        let plan = reg.install_plan(None).unwrap();
        assert_eq!(
            plan.write[0].0,
            PathBuf::from("/home/ana/.config/systemd/user/latticelog.service")
        );
        assert!(
            plan.write[0]
                .1
                .contains("ExecStart=\"/opt/latticelog/latticelog\" \"service\" \"run\"\n")
        );
        reg.apply(&Plan {
            write: Vec::new(),
            ..plan
        })
        .unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            [
                "systemctl --user daemon-reload",
                "systemctl --user enable latticelog.service"
            ]
        );
        let (runner, _) = recorder(0);
        let mac = Registration::with(runner, "macos", "/usr/local/bin/latticelog", None);
        let plan = mac.install_plan(None).unwrap();
        assert!(
            plan.write[0]
                .1
                .contains("<string>/usr/local/bin/latticelog</string>")
        );
        assert_eq!(
            plan.commands[0].1[0..2],
            strings(&["bootstrap", "gui/1000"])
        );
    }

    #[test]
    fn a_failed_required_command_stops_the_plan() {
        let (runner, _) = recorder(1);
        let reg = Registration::with(runner, "linux", "/opt/latticelog/latticelog", None);
        let plan = reg.install_plan(None).unwrap();
        assert!(
            reg.apply(&Plan {
                write: Vec::new(),
                ..plan
            })
            .is_err()
        );
        let removal = reg.uninstall_plan("systemd").unwrap();
        assert!(reg.apply(&removal).is_ok(), "uninstall steps may fail");
    }

    #[test]
    fn quoting_follows_command_line_rules() {
        assert_eq!(win_quote("plain"), "plain");
        assert_eq!(win_quote(""), "\"\"");
        assert_eq!(win_quote(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(win_quote(r#"say "hi""#), r#""say \"hi\"""#);
    }

    #[test]
    fn gui_subsystem_is_set_only_on_console_pe_files() {
        let mut pe = vec![0u8; 0x200];
        pe[..2].copy_from_slice(b"MZ");
        pe[0x3C..0x40].copy_from_slice(&0x80i32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        let subsystem = 0x80 + 24 + 68;
        pe[subsystem] = 3;
        assert!(set_gui_subsystem(&mut pe));
        assert_eq!(pe[subsystem], 2);
        assert!(set_gui_subsystem(&mut pe), "already GUI");
        pe[subsystem] = 9;
        assert!(!set_gui_subsystem(&mut pe));
        assert!(!set_gui_subsystem(&mut b"not a pe file".to_vec()));
    }

    #[test]
    fn a_plan_whose_files_are_already_written_is_current() {
        let dir = std::env::temp_dir().join(format!("llog-reg-current-{}", std::process::id()));
        let task = dir.join("task.xml");
        let mut plan = Plan::new("task", "test".into());
        plan.write
            .push((task.clone(), "<Task>é</Task>".into(), true));
        assert!(!files_match(&plan), "nothing written yet");
        let reg = Registration::with(recorder(0).0, "windows", r"C:\x\latticelog.exe", None);
        reg.apply(&plan).unwrap();
        assert!(
            files_match(&plan),
            "same content, UTF-16 with its byte-order mark"
        );
        plan.write[0].1 = "<Task>other</Task>".into();
        assert!(!files_match(&plan), "changed content");
        assert!(
            !files_match(&Plan::new("run-key", "test".into())),
            "a plan without files is never current"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
