//! Windows packaged apps (MSIX, such as Claude desktop) get the AppData writes of the processes they start redirected
//! to a private copy under `%LOCALAPPDATA%\Packages\<name>\LocalCache`. Detected by effect, as in
//! `LatticeLog.Service.PackageIsolation`: such processes can be redirected while reporting no package identity.
use crate::catalog::{self, Layout};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn packages() -> Option<PathBuf> {
    env_dir("LOCALAPPDATA").map(|local| local.join("Packages"))
}

fn package_dirs() -> Vec<PathBuf> {
    packages()
        .and_then(|dir| fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The package whose private copy receives what this process creates under `data`, or `None` when its writes land
/// where they are aimed.
pub fn redirected_into(data: &Path) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let local = env_dir("LOCALAPPDATA")?;
    let probe = data
        .join("service")
        .join(format!(".redirect-probe-{}", std::process::id()));
    let relative = probe.strip_prefix(&local).ok()?.to_path_buf();
    let before = SystemTime::now() - Duration::from_secs(2);
    fs::write(&probe, b"").ok()?;
    let found = package_dirs().into_iter().find(|dir| {
        fs::metadata(dir.join("LocalCache").join("Local").join(&relative))
            .and_then(|meta| meta.modified())
            .is_ok_and(|time| time >= before)
    });
    let _ = fs::remove_file(&probe);
    found.map(|dir| name_of(&dir))
}

/// Merges into config.json what packaged processes wrote into their private copies of it (roots, allowlist,
/// retention), sets each copy aside as `config.json.adopted-<time>` so those processes read the real file again, and
/// deletes the endpoint files they left. Only for the per-user default folders and from a process whose writes are
/// not redirected. Returns one line per change for the service log.
pub fn adopt_private_copies(layout: &Layout, redirected: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let (Some(roaming), Some(local)) = (env_dir("APPDATA"), env_dir("LOCALAPPDATA")) else {
        return lines;
    };
    if !cfg!(windows) || redirected {
        return lines;
    }
    let default_config = roaming.join("LatticeLog");
    let default_data = local.join("LatticeLog");
    let adopt_config = catalog::same_path(&layout.config, &default_config);
    let adopt_endpoint = catalog::same_path(&layout.data, &default_data);
    if !adopt_config && !adopt_endpoint {
        return lines;
    }
    let stamp = chrono::DateTime::<chrono::Utc>::from(SystemTime::now()).format("%Y%m%d%H%M%S");
    for dir in package_dirs() {
        let package = name_of(&dir);
        let cache = dir.join("LocalCache");
        if adopt_config {
            let copy = cache.join("Roaming").join("LatticeLog").join("config.json");
            match catalog::read_json(&copy) {
                Ok(Some(copied)) => {
                    let mut added = merge(layout, &copied);
                    let mut aside = copy.clone().into_os_string();
                    aside.push(format!(".adopted-{stamp}"));
                    let aside = PathBuf::from(aside);
                    match fs::rename(&copy, &aside) {
                        Ok(()) => {
                            // Read again: had this process been redirected after all, the real file it now sees
                            // lacks what the copy held, and writing it back keeps nothing from being lost.
                            added.extend(merge(layout, &copied));
                            lines.push(if added.is_empty() {
                                format!(
                                    "set aside the config.json that {package} kept privately (nothing new in it): {}",
                                    aside.display()
                                )
                            } else {
                                format!(
                                    "adopted the config.json that {package} kept privately: added {}; its copy is now {}",
                                    added.join(", "),
                                    aside.display()
                                )
                            });
                        }
                        Err(error) => lines.push(format!(
                            "could not adopt what {package} kept privately ({error})"
                        )),
                    }
                }
                Ok(None) => {}
                Err(error) => lines.push(format!(
                    "could not adopt what {package} kept privately ({error})"
                )),
            }
        }
        if adopt_endpoint {
            let stale = cache
                .join("Local")
                .join("LatticeLog")
                .join("service")
                .join("service.json");
            if stale.is_file() {
                match fs::remove_file(&stale) {
                    Ok(()) => lines.push(format!(
                        "deleted the stale endpoint file {package} kept privately: {}",
                        stale.display()
                    )),
                    Err(error) => lines.push(format!(
                        "could not adopt what {package} kept privately ({error})"
                    )),
                }
            }
        }
    }
    lines
}

/// Adds the copy's roots, allowlist entries and retention settings the real config lacks; returns what was added.
fn merge(layout: &Layout, copy: &Value) -> Vec<String> {
    let mut added = Vec::new();
    for (list, label) in [("roots", "root"), ("allow", "allowed folder")] {
        for folder in copy[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if folder.is_empty() {
                continue;
            }
            if layout
                .edit_folders(list, "add", Path::new(folder))
                .unwrap_or(false)
            {
                added.push(format!("{label} {folder}"));
            }
        }
    }
    let existing = layout
        .config_snapshot()
        .ok()
        .and_then(|config| config["retention"].as_object().cloned())
        .unwrap_or_default();
    for (name, setting) in copy["retention"].as_object().into_iter().flatten() {
        if existing.keys().any(|key| key.eq_ignore_ascii_case(name)) {
            continue;
        }
        let (age, mb) = (setting["max_age"].as_str(), setting["max_mb"].as_u64());
        if (age.is_some() || mb.is_some())
            && layout.edit_retention(name, age, mb, false).unwrap_or(false)
        {
            added.push(format!("retention for {name}"));
        }
    }
    added
}
