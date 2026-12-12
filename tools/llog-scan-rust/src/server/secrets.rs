//! The server's own secret store (ADR-0018): the secrets an administrator sets from the console, which never go in
//! `server.toml`. One file per secret in `secrets/` of the data folder:
//!
//! - Windows: the value encrypted with DPAPI for this machine (`CryptProtectData`, `CRYPTPROTECT_LOCAL_MACHINE`),
//!   in a folder only SYSTEM, Administrators and the server's own account may open. A copy of the file is useless on
//!   another machine; on this one the folder's permissions decide who reads it.
//! - Elsewhere: the value as text, in a folder (0700) and file (0600) of the server's user only, exactly what a
//!   `NAME_FILE` secret of Docker or systemd is.
//!
//! At start the store fills the environment variables the process was not given: the environment and `NAME_FILE`
//! always win, so a deployment that manages its secrets keeps managing them.
use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// The folder of the store in a data folder.
pub const DIR: &str = "secrets";

/// The secrets the console may set: the name the API uses and the environment variable it becomes.
pub const SECRETS: &[(&str, &str)] = &[
    ("s3_access_key", "AWS_ACCESS_KEY_ID"),
    ("s3_secret_key", "AWS_SECRET_ACCESS_KEY"),
    ("s3_session_token", "AWS_SESSION_TOKEN"),
    ("replica_token", "LATTICELOG_REPLICA_TOKEN"),
];

/// Longest secret accepted (an S3 session token is about 1-2 KB).
pub const MAX_LEN: usize = 8192;

/// Where a secret the server runs with came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The process environment or a `NAME_FILE`: the store cannot change it.
    Environment,
    Store,
    None,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Environment => "environment",
            Origin::Store => "store",
            Origin::None => "none",
        }
    }
}

static ORIGINS: OnceLock<BTreeMap<&'static str, Origin>> = OnceLock::new();

/// Where each secret came from when the server started (`load`); `None` before.
pub fn origin(variable: &str) -> Origin {
    ORIGINS
        .get()
        .and_then(|origins| origins.get(variable).copied())
        .unwrap_or_else(|| {
            if env::var_os(variable).is_some_and(|value| !value.is_empty()) {
                Origin::Environment
            } else {
                Origin::None
            }
        })
}

/// The environment variable of an API name.
pub fn variable(name: &str) -> Option<&'static str> {
    SECRETS
        .iter()
        .find(|(api, _)| *api == name)
        .map(|(_, variable)| *variable)
}

/// The file of a secret.
pub fn path(data: &Path, variable: &str) -> PathBuf {
    let name = variable.to_ascii_lowercase();
    if cfg!(windows) {
        data.join(DIR).join(format!("{name}.dpapi"))
    } else {
        data.join(DIR).join(name)
    }
}

/// Fills each variable the environment does not set from the store, and remembers where each came from. Call it
/// once, before any thread starts (it sets environment variables).
pub fn load(data: &Path) -> io::Result<()> {
    let mut origins = BTreeMap::new();
    for (_, variable) in SECRETS {
        let origin = if env::var_os(variable).is_some_and(|value| !value.is_empty()) {
            Origin::Environment
        } else if let Some(value) = read(data, variable)? {
            // SAFETY: called from main before the server starts any thread.
            unsafe { env::set_var(variable, value) };
            Origin::Store
        } else {
            Origin::None
        };
        origins.insert(*variable, origin);
    }
    let _ = ORIGINS.set(origins);
    Ok(())
}

/// The stored value of a secret; `None` when the store has none.
pub fn read(data: &Path, variable: &str) -> io::Result<Option<String>> {
    let file = path(data, variable);
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!("{}: {error}", file.display()),
            ));
        }
    };
    let plain = unprotect(&bytes)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", file.display())))?;
    let text = String::from_utf8(plain).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: not UTF-8", file.display()),
        )
    })?;
    let text = text.trim_end_matches(['\r', '\n']).to_owned();
    Ok((!text.is_empty()).then_some(text))
}

/// True when the store holds the secret.
pub fn stored(data: &Path, variable: &str) -> bool {
    path(data, variable).is_file()
}

/// Checks a value before it is stored: not empty, not too long, no control characters (a line break would end it
/// early when read as a `NAME_FILE`).
pub fn check(value: &str) -> Result<(), &'static str> {
    if value.is_empty() {
        return Err("is empty");
    }
    if value.len() > MAX_LEN {
        return Err("is too long");
    }
    if value.chars().any(char::is_control) {
        return Err("contains a control character");
    }
    Ok(())
}

/// Stores a secret, replacing the old value atomically.
pub fn write(data: &Path, variable: &str, value: &str) -> io::Result<()> {
    check(value).map_err(|why| io::Error::new(io::ErrorKind::InvalidInput, why))?;
    let dir = data.join(DIR);
    prepare(&dir)?;
    let bytes = protect(value.as_bytes())?;
    super::config::write_atomic(&path(data, variable), &bytes, true)
}

/// Removes a secret; false when there was none.
pub fn remove(data: &Path, variable: &str) -> io::Result<bool> {
    match fs::remove_file(path(data, variable)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Creates the folder with permissions for the server's account only (and, on Windows, SYSTEM and Administrators).
fn prepare(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(windows)]
    if let Err(error) = dpapi::restrict(dir) {
        // Never leave a folder with the inherited (possibly wider) permissions behind.
        let _ = fs::remove_dir(dir);
        return Err(error);
    }
    Ok(())
}

#[cfg(not(windows))]
fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
    Ok(plain.to_vec())
}

#[cfg(not(windows))]
fn unprotect(stored: &[u8]) -> io::Result<Vec<u8>> {
    Ok(stored.to_vec())
}

#[cfg(windows)]
use dpapi::{protect, unprotect};

#[cfg(windows)]
mod dpapi {
    use std::{ffi::c_void, io, path::Path, process::Command, ptr};

    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    const CRYPTPROTECT_LOCAL_MACHINE: u32 = 0x4;
    /// Ties the blobs to this use: another program calling DPAPI without it cannot decrypt them by accident.
    const ENTROPY: &[u8] = b"LatticeLog server secret store v1";
    const SYSTEM_SID: &str = "S-1-5-18";
    const ADMINISTRATORS_SID: &str = "S-1-5-32-544";

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            data_in: *const Blob,
            description: *const u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *const c_void,
            flags: u32,
            data_out: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *const Blob,
            description: *mut *mut u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *const c_void,
            flags: u32,
            data_out: *mut Blob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    fn blob(bytes: &[u8]) -> Blob {
        Blob {
            len: bytes.len() as u32,
            data: bytes.as_ptr().cast_mut(),
        }
    }

    fn call(input: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
        let input = blob(input);
        let entropy = blob(ENTROPY);
        let mut output = Blob {
            len: 0,
            data: ptr::null_mut(),
        };
        // SAFETY: the blobs point to live slices for the call; DPAPI allocates the output with LocalAlloc, copied
        // and freed below.
        let ok = unsafe {
            if encrypt {
                CryptProtectData(
                    &input,
                    ptr::null(),
                    &entropy,
                    ptr::null_mut(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN | CRYPTPROTECT_LOCAL_MACHINE,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    ptr::null_mut(),
                    &entropy,
                    ptr::null_mut(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            }
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "DPAPI could not {} the secret ({error})",
                    if encrypt { "protect" } else { "unprotect" }
                ),
            ));
        }
        // SAFETY: DPAPI returned `len` bytes at `data`.
        let bytes =
            unsafe { std::slice::from_raw_parts(output.data, output.len as usize) }.to_vec();
        // SAFETY: allocated by DPAPI with LocalAlloc.
        unsafe { LocalFree(output.data.cast()) };
        Ok(bytes)
    }

    pub fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
        call(plain, true)
    }

    pub fn unprotect(stored: &[u8]) -> io::Result<Vec<u8>> {
        call(stored, false)
    }

    /// The SID of the account this process runs as (`whoami /user`), such as S-1-5-19 for LocalService.
    fn own_sid() -> io::Result<String> {
        let output = Command::new("whoami")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()?;
        let text = String::from_utf8_lossy(&output.stdout);
        text.split(',')
            .map(|field| field.trim().trim_matches('"'))
            .find(|field| field.starts_with("S-1-"))
            .map(str::to_owned)
            .ok_or_else(|| io::Error::other("whoami /user printed no SID"))
    }

    /// Only SYSTEM, Administrators and the server's own account, nothing inherited.
    pub fn restrict(dir: &Path) -> io::Result<()> {
        let grants = [
            format!("*{SYSTEM_SID}:(OI)(CI)F"),
            format!("*{ADMINISTRATORS_SID}:(OI)(CI)F"),
            format!("*{}:(OI)(CI)F", own_sid()?),
        ];
        let output = Command::new("icacls")
            .arg(dir.as_os_str())
            .args(["/inheritance:r", "/grant:r"])
            .args(&grants)
            .arg("/Q")
            .output()?;
        if output.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "icacls could not restrict {} ({}): {}",
                dir.display(),
                output.status,
                String::from_utf8_lossy(&output.stdout).trim()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_round_trip_are_private_and_never_plain_on_windows() {
        let data = env::temp_dir().join(format!("llog-secrets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(&data).unwrap();
        assert_eq!(read(&data, "AWS_ACCESS_KEY_ID").unwrap(), None);
        write(&data, "AWS_ACCESS_KEY_ID", "AKIA-test-value").unwrap();
        write(&data, "AWS_ACCESS_KEY_ID", "AKIA-second-value").unwrap();
        assert_eq!(
            read(&data, "AWS_ACCESS_KEY_ID").unwrap().as_deref(),
            Some("AKIA-second-value")
        );
        let raw = fs::read(path(&data, "AWS_ACCESS_KEY_ID")).unwrap();
        if cfg!(windows) {
            assert!(!raw.windows(6).any(|w| w == b"second"), "DPAPI encrypts");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&data.join(DIR)), 0o700);
            assert_eq!(mode(&path(&data, "AWS_ACCESS_KEY_ID")), 0o600);
        }
        assert!(write(&data, "AWS_ACCESS_KEY_ID", "two\nlines").is_err());
        assert!(write(&data, "AWS_ACCESS_KEY_ID", "").is_err());
        assert!(remove(&data, "AWS_ACCESS_KEY_ID").unwrap());
        assert!(!remove(&data, "AWS_ACCESS_KEY_ID").unwrap());
        assert_eq!(variable("replica_token"), Some("LATTICELOG_REPLICA_TOKEN"));
        assert_eq!(variable("listen"), None);
        fs::remove_dir_all(&data).unwrap();
    }
}
