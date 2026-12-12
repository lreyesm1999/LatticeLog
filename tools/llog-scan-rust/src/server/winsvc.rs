//! `latticelog-server` as a Windows service: the counterpart of the systemd unit of `latticelog-server install` on
//! Linux, and what the Windows installer (`installer/windows-server`) registers.
//!
//! - The service is `LatticeLogServer` ("LatticeLog Server"), runs as `NT AUTHORITY\LocalService`, starts with
//!   Windows, and runs `latticelog-server service-run --data <dir>`. The service control manager's Stop and Shutdown
//!   stop the server as Ctrl+C does in a terminal.
//! - A service has no console: the server's output (stdout and stderr) goes to `<data>\logs\server.log`, which is
//!   moved to `server.log.1` when it passes 10 MiB.
//! - When the server fails, the process ends without telling the service control manager that it stopped, so the
//!   recovery actions (restart after 5 s, 10 s, then every 60 s) apply.
//!
//! `install`, `uninstall`, `start`, `stop`, `restart` and `logs` manage it from an administrator terminal.
use serde_json::{Value, json};
use std::{
    env,
    ffi::{OsStr, OsString, c_void},
    fs::{self, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::io::IntoRawHandle,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use windows_service::{
    define_windows_service,
    service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
        ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

pub const NAME: &str = "LatticeLogServer";
pub const DISPLAY_NAME: &str = "LatticeLog Server";
const DESCRIPTION: &str =
    "Receives logs from LatticeLog SDKs and serves searches, the web console and administration.";
/// The built-in account the service runs as: no password, no administrator rights, anonymous on the network.
pub const ACCOUNT: &str = r"NT AUTHORITY\LocalService";
/// `NT AUTHORITY\LocalService`, `NT AUTHORITY\SYSTEM` and `BUILTIN\Administrators`.
const LOCAL_SERVICE_SID: &str = "S-1-5-19";
const SYSTEM_SID: &str = "S-1-5-18";
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";
pub const FIREWALL_RULE: &str = "LatticeLog Server";
const LOG_DIR: &str = "logs";
const LOG_FILE: &str = "server.log";
const LOG_LIMIT: u64 = 10 * 1024 * 1024;

type Serve = Box<dyn FnOnce() -> io::Result<()> + Send>;

/// What `service_main` runs: set by `dispatch` before the dispatcher calls back on its own thread.
static SERVE: Mutex<Option<(PathBuf, Serve)>> = Mutex::new(None);

define_windows_service!(ffi_service_main, service_main);

/// The server's log file in a data folder.
pub fn log_path(data: &Path) -> PathBuf {
    data.join(LOG_DIR).join(LOG_FILE)
}

/// `latticelog-server service-run`: hands the process to the service control manager, which calls `serve`.
/// Fails at once when the process was not started by the service control manager (a terminal).
pub fn dispatch(data: PathBuf, serve: Serve) -> io::Result<()> {
    *SERVE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((data, serve));
    service_dispatcher::start(NAME, ffi_service_main).map_err(|error| {
        io::Error::other(format!(
            "service-run is started by Windows for the {NAME} service ({error}); in a terminal use `latticelog-server serve`"
        ))
    })
}

fn service_main(_arguments: Vec<OsString>) {
    let Some((data, serve)) = SERVE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
    else {
        return;
    };
    // Before anything is printed: from here on the server's output goes to the log file.
    if redirect_output(&data).is_err() {
        // Nowhere to say it but the exit code: the service control manager reports a failed start.
        std::process::exit(2);
    }
    eprintln!(
        "=== {} started as the {NAME} Windows service (pid {}) ===",
        super::time_text(super::now_nanos()),
        std::process::id()
    );
    let handler = |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown | ServiceControl::Preshutdown => {
            super::transport::request_stop();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let status = match service_control_handler::register(NAME, handler) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("could not register with the service control manager: {error}");
            std::process::exit(1);
        }
    };
    let report = |state, accepted, wait_hint| {
        let _ = status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accepted,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint,
            process_id: None,
        });
    };
    report(
        ServiceState::Running,
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        Duration::default(),
    );
    let result = serve();
    match result {
        Ok(()) => {
            eprintln!("=== {} stopped ===", super::time_text(super::now_nanos()));
            report(
                ServiceState::Stopped,
                ServiceControlAccept::empty(),
                Duration::default(),
            );
        }
        Err(error) => {
            // Ending without reporting Stopped is a failure to the service control manager: its recovery
            // actions restart the service.
            eprintln!(
                "=== {} failed: {error} ===",
                super::time_text(super::now_nanos())
            );
            std::process::exit(1);
        }
    }
}

unsafe extern "system" {
    fn SetStdHandle(which: u32, handle: *mut c_void) -> i32;
}

/// Points stdout and stderr at `<data>\logs\server.log` (the standard library looks the handles up on every write).
fn redirect_output(data: &Path) -> io::Result<()> {
    let path = log_path(data);
    fs::create_dir_all(path.parent().expect("log folder"))?;
    if fs::metadata(&path).is_ok_and(|meta| meta.len() > LOG_LIMIT) {
        let _ = fs::rename(&path, path.with_extension("log.1"));
    }
    let file = OpenOptions::new().create(true).append(true).open(&path)?;
    let handle = file.into_raw_handle();
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: the handle stays open for the life of the process (it was taken out of its File).
        if unsafe { SetStdHandle(which, handle) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn manager(access: ServiceManagerAccess) -> io::Result<ServiceManager> {
    ServiceManager::local_computer(None::<&str>, access).map_err(denied)
}

/// Windows answers "access is denied" to anyone not elevated: say what to do about it.
fn denied(error: windows_service::Error) -> io::Error {
    let text = error.to_string();
    let elevated =
        matches!(&error, windows_service::Error::Winapi(inner) if inner.raw_os_error() == Some(5));
    if elevated {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "access denied: run this from a terminal opened as administrator",
        )
    } else {
        io::Error::other(text)
    }
}

fn missing(error: windows_service::Error) -> io::Error {
    // ERROR_SERVICE_DOES_NOT_EXIST
    if matches!(&error, windows_service::Error::Winapi(inner) if inner.raw_os_error() == Some(1060))
    {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("the {NAME} service is not installed (latticelog-server install --data <dir>)"),
        )
    } else {
        denied(error)
    }
}

/// The port of a listen URL, when it is not loopback (other computers may connect).
pub fn remote_port(listen: &str) -> Option<u16> {
    let rest = listen.split_once("://").map_or(listen, |(_, rest)| rest);
    let rest = rest.trim_end_matches('/');
    let (host, port) = rest.rsplit_once(':')?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let loopback = host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    (!loopback).then(|| port.parse().ok()).flatten()
}

/// The data folder's permissions: SYSTEM and Administrators full control, the service account modify, nothing
/// inherited from the parent (in ProgramData, every user could otherwise read the logs).
fn secure_folder(data: &Path) -> io::Result<()> {
    let target = data.as_os_str();
    let grants = [
        format!("*{SYSTEM_SID}:(OI)(CI)F"),
        format!("*{ADMINISTRATORS_SID}:(OI)(CI)F"),
        format!("*{LOCAL_SERVICE_SID}:(OI)(CI)M"),
    ];
    let mut command = Command::new("icacls");
    command.arg(target).args(["/inheritance:r", "/grant:r"]);
    command.args(&grants);
    command.arg("/Q");
    run(&mut command, "icacls")
}

fn run(command: &mut Command, what: &str) -> io::Result<()> {
    let output = command.output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{what} failed ({}): {}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

fn firewall_add(port: u16) -> io::Result<()> {
    let _ = firewall_remove();
    run(
        Command::new("netsh").args([
            "advfirewall",
            "firewall",
            "add",
            "rule",
            &format!("name={FIREWALL_RULE}"),
            "dir=in",
            "action=allow",
            "protocol=TCP",
            &format!("localport={port}"),
        ]),
        "netsh advfirewall",
    )
}

fn firewall_remove() -> io::Result<()> {
    run(
        Command::new("netsh").args([
            "advfirewall",
            "firewall",
            "delete",
            "rule",
            &format!("name={FIREWALL_RULE}"),
        ]),
        "netsh advfirewall",
    )
}

/// `latticelog-server install` on Windows: registers and starts the service for an initialized data folder.
pub fn install(data: &Path, listen: &str, dry_run: bool) -> io::Result<(Value, String)> {
    let executable = env::current_exe()?;
    let arguments = vec![
        OsString::from("service-run"),
        OsString::from("--data"),
        data.as_os_str().to_owned(),
    ];
    let port = remote_port(listen);
    let plan = json!({
        "service": NAME,
        "display_name": DISPLAY_NAME,
        "account": ACCOUNT,
        "executable": executable.display().to_string(),
        "arguments": arguments.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>(),
        "data": data.display().to_string(),
        "log": log_path(data).display().to_string(),
        "firewall_port": port,
    });
    if dry_run {
        let text = format!(
            "would register the {NAME} service ({ACCOUNT}, starts with Windows):\n  {} {}\nlog: {}{}",
            executable.display(),
            plan["arguments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
            log_path(data).display(),
            port.map(|p| format!("\nfirewall: allow inbound TCP {p}"))
                .unwrap_or_default()
        );
        let mut plan = plan;
        plan["dry_run"] = json!(true);
        return Ok((plan, text));
    }
    let manager = manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    secure_folder(data)?;
    let info = ServiceInfo {
        name: OsString::from(NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: executable.clone(),
        launch_arguments: arguments,
        dependencies: vec![],
        account_name: Some(OsString::from(ACCOUNT)),
        account_password: None,
    };
    let access = ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::STOP
        | ServiceAccess::CHANGE_CONFIG;
    let service = match manager.open_service(NAME, access) {
        Ok(service) => {
            // Already registered (an earlier install or the installer): point it at this executable and folder.
            stop_and_wait(&service)?;
            service.change_config(&info).map_err(denied)?;
            service
        }
        Err(_) => manager.create_service(&info, access).map_err(denied)?,
    };
    service.set_description(DESCRIPTION).map_err(denied)?;
    service
        .update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86_400)),
            reboot_msg: None,
            command: None,
            actions: Some(vec![restart_after(5), restart_after(10), restart_after(60)]),
        })
        .map_err(denied)?;
    if let Some(port) = port {
        firewall_add(port)?;
    }
    service.start(&[] as &[&OsStr]).map_err(denied)?;
    let running = wait_for(&service, ServiceState::Running, Duration::from_secs(30));
    let mut value = plan;
    value["started"] = json!(running);
    let text = format!(
        "installed the {NAME} service ({ACCOUNT}, starts with Windows){}\nlog: {}\n{}",
        port.map(|p| format!("; firewall allows inbound TCP {p}"))
            .unwrap_or_default(),
        log_path(data).display(),
        if running {
            "running (sc query LatticeLogServer; latticelog-server logs --data <dir>)".to_owned()
        } else {
            format!(
                "it did not reach Running within 30 s: see {}",
                log_path(data).display()
            )
        }
    );
    Ok((value, text))
}

fn restart_after(seconds: u64) -> ServiceAction {
    ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(seconds),
    }
}

fn state(service: &windows_service::service::Service) -> io::Result<ServiceState> {
    Ok(service.query_status().map_err(denied)?.current_state)
}

fn wait_for(
    service: &windows_service::service::Service,
    wanted: ServiceState,
    limit: Duration,
) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        match state(service) {
            Ok(current) if current == wanted => return true,
            Ok(_) => thread::sleep(Duration::from_millis(250)),
            Err(_) => return false,
        }
    }
    false
}

/// Stops a running service and waits until it has stopped (the server finishes its writers first).
fn stop_and_wait(service: &windows_service::service::Service) -> io::Result<()> {
    if state(service)? == ServiceState::Stopped {
        return Ok(());
    }
    let _ = service.stop();
    if wait_for(service, ServiceState::Stopped, Duration::from_secs(60)) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("the {NAME} service did not stop within 60 s"),
        ))
    }
}

/// `latticelog-server uninstall` on Windows: stops and removes the service and its firewall rule; the data stays.
pub fn uninstall(dry_run: bool) -> io::Result<bool> {
    if dry_run {
        return Ok(false);
    }
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    let removed = match manager.open_service(
        NAME,
        ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
    ) {
        Ok(service) => {
            stop_and_wait(&service)?;
            service.delete().map_err(denied)?;
            true
        }
        Err(error) => {
            let error = missing(error);
            if error.kind() != io::ErrorKind::NotFound {
                return Err(error);
            }
            false
        }
    };
    let _ = firewall_remove();
    Ok(removed)
}

/// `start`, `stop` and `restart` on Windows.
pub fn control(command: &str) -> io::Result<String> {
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    let service = manager
        .open_service(
            NAME,
            ServiceAccess::QUERY_STATUS | ServiceAccess::START | ServiceAccess::STOP,
        )
        .map_err(missing)?;
    if command == "stop" || command == "restart" {
        stop_and_wait(&service)?;
    }
    if command == "start" || command == "restart" {
        if state(&service)? != ServiceState::Running {
            service.start(&[] as &[&OsStr]).map_err(denied)?;
        }
        if !wait_for(&service, ServiceState::Running, Duration::from_secs(30)) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the {NAME} service did not reach Running within 30 s: see latticelog-server logs --data <dir>"
                ),
            ));
        }
    }
    Ok(format!(
        "{NAME}: {}",
        if command == "stop" {
            "stopped"
        } else {
            "running"
        }
    ))
}

/// `latticelog-server logs --data <dir> [-f]` on Windows: the last 200 lines of the log, then (with `-f`) what
/// is appended.
pub fn logs(data: &Path, follow: bool) -> io::Result<()> {
    let path = log_path(data);
    let mut file = fs::File::open(&path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
    // The last 256 KiB is plenty for 200 lines; lossy, since the cut may fall inside a character.
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(256 * 1024)))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = io::stdout().lock();
    for line in &lines[lines.len().saturating_sub(200)..] {
        writeln!(out, "{line}")?;
    }
    out.flush()?;
    drop(out);
    if !follow {
        return Ok(());
    }
    let mut position = file.seek(SeekFrom::End(0))?;
    loop {
        thread::sleep(Duration::from_millis(500));
        let length = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        if length < position {
            // Moved to server.log.1 and started again.
            file = fs::File::open(&path)?;
            position = 0;
        }
        if length > position {
            file.seek(SeekFrom::Start(position))?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            position += bytes.len() as u64;
            let mut out = io::stdout().lock();
            out.write_all(&bytes)?;
            out.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_listeners_open_the_firewall_and_loopback_does_not() {
        assert_eq!(remote_port("https://0.0.0.0:7400"), Some(7400));
        assert_eq!(remote_port("https://10.0.0.5:7401/"), Some(7401));
        assert_eq!(remote_port("https://[::]:7400"), Some(7400));
        assert_eq!(remote_port("http://127.0.0.1:7400"), None);
        assert_eq!(remote_port("http://localhost:7400"), None);
        assert_eq!(remote_port("http://[::1]:7400"), None);
    }
}
