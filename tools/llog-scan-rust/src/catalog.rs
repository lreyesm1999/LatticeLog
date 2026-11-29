use llog_scan::server::local::{Error, LocalStore};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    env,
    fs::{self, File, OpenOptions},
    io,
    path::{Component, Path, PathBuf},
};

const SOURCE_FILE: &str = "latticelog.source.json";
const MAX_DIRECTORIES: usize = 50_000;
const MAX_DEPTH: usize = 8;
const MAX_METADATA: u64 = 8 * 1024 * 1024;

#[derive(Clone)]
pub struct Layout {
    pub config: PathBuf,
    pub data: PathBuf,
    /// Whether `--config-dir`, `LATTICELOG_CONFIG_DIR` or `LATTICELOG_DATA_DIR` chose the folders. A service
    /// registered with the OS starts with the per-user defaults, so it serves only callers that did not.
    pub explicit: bool,
}

impl Layout {
    pub fn resolve(config: Option<&Path>) -> Result<Self, Error> {
        let explicit = config.is_some()
            || env_path("LATTICELOG_CONFIG_DIR").is_some()
            || env_path("LATTICELOG_DATA_DIR").is_some();
        let config = match config {
            Some(path) => absolute(path)?,
            None => absolute(&location("LATTICELOG_CONFIG_DIR", false)?)?,
        };
        let contents = read_config(&config)?;
        let data = match env_path("LATTICELOG_DATA_DIR")
            .or_else(|| contents["data_dir"].as_str().map(PathBuf::from))
        {
            Some(path) => absolute(&path)?,
            None => absolute(&location("LATTICELOG_DATA_DIR", true)?)?,
        };
        Ok(Self {
            config,
            data,
            explicit,
        })
    }

    pub fn rendezvous(&self) -> PathBuf {
        if cfg!(windows)
            && environment_default(true).is_some_and(|path| same_path(&path, &self.data))
            && let Some(profile) = env_path("USERPROFILE")
        {
            return profile.join(".latticelog").join("service");
        }
        self.data.join("service")
    }

    pub fn config_snapshot(&self) -> Result<Value, Error> {
        let mut value = read_config(&self.config)?;
        value["path"] = json!(self.config.join("config.json"));
        Ok(value)
    }

    pub fn edit_folders(&self, list: &str, action: &str, path: &Path) -> Result<bool, Error> {
        if !matches!(list, "roots" | "allow") || !matches!(action, "add" | "remove") {
            return Err(Error::usage("expected roots|allow add|remove <folder>"));
        }
        let path = absolute(path)?;
        self.locked_edit(|config| {
            let paths = config[list].as_array_mut().expect("validated folder list");
            let matches_path = |value: &Value| {
                value
                    .as_str()
                    .and_then(|old| absolute(Path::new(old)).ok())
                    .is_some_and(|old| same_path(&old, &path))
            };
            Ok(if action == "add" {
                if paths.iter().any(matches_path) {
                    false
                } else {
                    paths.push(json!(path));
                    true
                }
            } else {
                let count = paths.len();
                paths.retain(|value| !matches_path(value));
                paths.len() != count
            })
        })
    }

    /// Sets or clears the retention of a source name (`*` for every owned source without its own setting).
    pub fn edit_retention(
        &self,
        name: &str,
        max_age: Option<&str>,
        max_mb: Option<u64>,
        clear: bool,
    ) -> Result<bool, Error> {
        if name.is_empty() {
            return Err(Error::usage("'name' is required"));
        }
        if !clear {
            if max_age.is_none() && max_mb.is_none() {
                return Err(Error::usage("retention needs max_age and/or max_mb"));
            }
            if max_mb == Some(0) {
                return Err(Error::usage("max_mb must be positive"));
            }
            if let Some(age) = max_age
                && !valid_duration(age)
            {
                return Err(Error::usage(format!(
                    "invalid duration {age:?}: use a number followed by s, m, h or d"
                )));
            }
        }
        self.locked_edit(|config| {
            if !config["retention"].is_object() {
                config["retention"] = json!({});
            }
            let table = config["retention"].as_object_mut().unwrap();
            let existing = table
                .keys()
                .find(|key| key.eq_ignore_ascii_case(name))
                .cloned();
            if clear {
                return Ok(existing.is_some_and(|key| table.remove(&key).is_some()));
            }
            let mut setting = serde_json::Map::new();
            if let Some(age) = max_age {
                setting.insert("max_age".into(), json!(age));
            }
            if let Some(mb) = max_mb {
                setting.insert("max_mb".into(), json!(mb));
            }
            let setting = Value::Object(setting);
            let key = existing.unwrap_or_else(|| name.to_owned());
            Ok(table.insert(key, setting.clone()) != Some(setting))
        })
    }

    /// Retention of a source: its own setting, else the `*` one. Returns `(max_age, max_mb)`.
    pub fn retention_for(&self, name: &str) -> Result<Option<Retention>, Error> {
        let config = read_config(&self.config)?;
        let Some(table) = config["retention"].as_object() else {
            return Ok(None);
        };
        let find = |key: &str| {
            table
                .iter()
                .find(|(candidate, value)| candidate.eq_ignore_ascii_case(key) && value.is_object())
                .map(|(_, value)| value)
        };
        Ok(find(name).or_else(|| find("*")).map(|value| {
            (
                value["max_age"].as_str().map(str::to_owned),
                value["max_mb"].as_u64(),
            )
        }))
    }

    /// Reads config.json under its lock, applies `edit` and writes it back when it reports a change.
    fn locked_edit(
        &self,
        edit: impl FnOnce(&mut Value) -> Result<bool, Error>,
    ) -> Result<bool, Error> {
        fs::create_dir_all(&self.config)?;
        let locked = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.config.join("config.lock"))?;
        locked.lock()?;
        let mut config = read_config(&self.config)?;
        let changed = edit(&mut config)?;
        if changed {
            atomic_json(&self.config.join("config.json"), &config, true)?;
        }
        Ok(changed)
    }
}

/// A retention age: a positive number followed by `s`, `m`, `h` or `d`.
pub fn valid_duration(text: &str) -> bool {
    text.split_at_checked(text.len().saturating_sub(1))
        .is_some_and(|(number, unit)| {
            matches!(unit, "s" | "m" | "h" | "d")
                && number
                    .parse::<f64>()
                    .is_ok_and(|n| n.is_finite() && n > 0.0)
        })
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn environment_default(data: bool) -> Option<PathBuf> {
    if cfg!(windows) {
        return env_path(if data { "LOCALAPPDATA" } else { "APPDATA" })
            .map(|path| path.join("LatticeLog"));
    }
    env_path(if data {
        "XDG_DATA_HOME"
    } else {
        "XDG_CONFIG_HOME"
    })
    .filter(|path| path.is_absolute())
    .or_else(|| {
        env_path("HOME").map(|home| home.join(if data { ".local/share" } else { ".config" }))
    })
    .map(|path| path.join("latticelog"))
}

fn location(name: &str, data: bool) -> Result<PathBuf, Error> {
    env_path(name)
        .or_else(|| environment_default(data))
        .ok_or_else(|| Error::usage(format!("set {name} to a per-user directory")))
}

pub fn absolute(path: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let mut result = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = result.pop();
            }
            _ => result.push(component),
        }
    }
    Ok(result)
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.to_uppercase()
    } else {
        text.into_owned()
    }
}

pub fn read_json(path: &Path) -> io::Result<Option<Value>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, MAX_METADATA + 1), &mut bytes)?;
    if bytes.len() as u64 > MAX_METADATA {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "metadata exceeds the supported size",
        ));
    }
    Ok(Some(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
    )?))
}

fn read_config(dir: &Path) -> Result<Value, Error> {
    let mut value = read_json(&dir.join("config.json"))?.unwrap_or_else(|| json!({}));
    if !value.is_object() {
        return Err(Error::usage("config.json must contain an object"));
    }
    value["format"] = json!("latticelog.config");
    value["version"] = json!(1);
    for key in ["roots", "allow"] {
        if value[key].is_null() {
            value[key] = json!([]);
        }
        if !value[key].as_array().is_some_and(|paths| {
            paths
                .iter()
                .all(|path| path.as_str().is_some_and(|path| !path.is_empty()))
        }) {
            return Err(Error::usage(format!(
                "config.json {key} must be a list of nonempty paths"
            )));
        }
    }
    Ok(value)
}

pub use llog_scan::server::local::atomic_json;

/// A source's retention: `(max_age, max_mb)`.
pub type Retention = (Option<String>, Option<u64>);

#[derive(Clone)]
pub struct Source {
    pub name: String,
    pub path: PathBuf,
    pub store: PathBuf,
    kind: &'static str,
    origin: String,
    service: Option<String>,
    environment: Option<String>,
    processes: Option<usize>,
    migration: Option<Value>,
}

impl Source {
    pub fn describe(&self) -> Value {
        let mut value = json!({"name": self.name, "path": self.path, "kind": self.kind, "origin": self.origin, "records": 0});
        if let Some(service) = &self.service {
            value["service"] = json!(service);
        }
        if let Some(environment) = &self.environment {
            value["environment"] = json!(environment);
        }
        if let Some(processes) = self.processes {
            value["processes"] = json!(processes);
        }
        if let Some(migration) = &self.migration {
            value["follow"] = json!(migration["follow"] == true);
            value["migrated_from"] = migration["patterns"].clone();
        }
        if !self.has_store() {
            value["status"] = json!("nothing indexed yet");
            return value;
        }
        match LocalStore::open(&self.store) {
            Ok(store) => {
                let catalog = store.catalog();
                let segments = catalog["segments"].as_array().expect("catalog segments");
                let records = segments
                    .iter()
                    .filter_map(|segment| segment["records"].as_u64())
                    .sum::<u64>();
                let bytes = segments
                    .iter()
                    .filter_map(|segment| segment["bytes"].as_u64())
                    .sum::<u64>();
                value["store_id"] = json!(store.store_id());
                value["records"] = json!(records);
                value["bytes"] = json!(bytes);
                value["partial"] = json!(store.partial());
                value["status"] = json!(if store.partial() { "partial" } else { "ok" });
                if let Some(first) = segments
                    .iter()
                    .filter_map(|segment| segment["min_time"].as_str())
                    .min()
                {
                    value["first_time"] = json!(first);
                }
                if let Some(last) = segments
                    .iter()
                    .filter_map(|segment| segment["max_time"].as_str())
                    .max()
                {
                    value["last_time"] = json!(last);
                }
                if segments.iter().any(|segment| segment["sealed"] == false) {
                    value["records_note"] = json!(
                        "active segment counts are excluded; queries include complete frames"
                    );
                }
            }
            Err(error) => value["status"] = json!(format!("unreadable: {error}")),
        }
        value
    }

    /// Whether LatticeLog writes this store (SDK indexes, migrations) rather than an application.
    pub fn owned(&self) -> bool {
        self.kind != "dotnet-store"
    }

    /// The registration of a migrated source (`migration.json`), `None` for other kinds.
    pub fn migration(&self) -> Option<&Value> {
        self.migration.as_ref()
    }

    /// Whether the service indexes this source in the background (SDK folders, followed migrations).
    pub fn indexed(&self) -> bool {
        self.processes.is_some() || self.migration.as_ref().is_some_and(|m| m["follow"] == true)
    }

    pub fn has_store(&self) -> bool {
        self.store.join("STORE.json").is_file()
    }

    pub fn index_files(&self) -> Vec<PathBuf> {
        if self.processes.is_none() {
            return Vec::new();
        }
        process_folders(&self.path)
            .into_iter()
            .flat_map(|directory| {
                let mut files: Vec<_> = fs::read_dir(directory)
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                    .filter(|entry| {
                        entry.file_name().to_str().is_some_and(|name| {
                            name.starts_with("latticelog-") && name.ends_with(".jsonl")
                        })
                    })
                    .map(|entry| entry.path())
                    .collect();
                files.sort();
                files
            })
            .collect()
    }
}

#[derive(Clone, Default)]
pub struct Catalog {
    pub sources: Vec<Source>,
    pub roots: Vec<PathBuf>,
    pub warnings: Vec<String>,
    /// Bound to one store (`mcp <dir>`): read-only, no migration.
    pub bound: bool,
    /// Folders whose files may be previewed and migrated: roots and allowlist, of the user and the project.
    pub allowed: Vec<PathBuf>,
    pub data: PathBuf,
    pub project_file: Option<PathBuf>,
}

impl Catalog {
    pub fn bound(path: &Path) -> Result<Self, Error> {
        let path = absolute(path)?;
        LocalStore::open(&path)?;
        let source = describe(&path, None, None, "store".into(), &path).expect("opened store");
        Ok(Self {
            sources: vec![source],
            bound: true,
            ..Self::default()
        })
    }

    pub fn discover(layout: &Layout, project: Option<&Path>) -> Result<Self, Error> {
        let default_project = env::current_dir()?;
        let file = find_project(project.unwrap_or(&default_project))?;
        Self::discover_file(layout, file.as_deref())
    }

    /// The catalog of `project_file` (a `latticelog.toml`), or the per-user catalog when it is `None`.
    pub fn discover_file(layout: &Layout, project_file: Option<&Path>) -> Result<Self, Error> {
        let config = read_config(&layout.config)?;
        let mut catalog = Self::default();
        let mut paths = HashSet::new();
        let mut roots = Vec::new();
        for path in config["roots"].as_array().unwrap() {
            roots.push(("root", absolute(Path::new(path.as_str().unwrap()))?));
        }
        if let Some(file) = project_file {
            let text = fs::read_to_string(file)?;
            let project: Project = toml::from_str(&text)
                .map_err(|error| Error::usage(format!("{}: {error}", file.display())))?;
            let dir = file.parent().unwrap();
            for (name, source) in project.sources {
                let (stored, environment) = match source {
                    ProjectSource::Path(path) => (path, None),
                    ProjectSource::Options { path, environment } => (path, environment),
                };
                let path = absolute(&dir.join(stored))?;
                if let Some(source) = describe(
                    &path,
                    Some(name.clone()),
                    environment,
                    format!("toml:{}", file.display()),
                    &layout.data,
                ) {
                    if paths.insert(path_key(&path)) {
                        catalog.sources.push(source);
                    }
                } else {
                    catalog.warnings.push(format!(
                        "source {name:?} has no LatticeLog store or manifest"
                    ));
                }
            }
            for root in project.roots {
                roots.push(("toml-root", absolute(&dir.join(root))?));
            }
            for folder in project.migrate.allow {
                catalog.allowed.push(absolute(&dir.join(folder))?);
            }
            catalog.project_file = Some(absolute(file)?);
        }
        let real_data = layout.data.canonicalize().ok();
        for (kind, root) in roots {
            let origin = format!("{kind}:{}", root.display());
            catalog.roots.push(root.clone());
            if !root.is_dir() {
                catalog
                    .warnings
                    .push(format!("root '{}' does not exist", root.display()));
                continue;
            }
            let root_data = root
                .canonicalize()
                .ok()
                .zip(real_data.as_ref())
                .is_some_and(|(candidate, data)| candidate.starts_with(data));
            if root_data {
                continue;
            }
            let mut queue = VecDeque::from([(root.clone(), 0)]);
            for _ in 0..MAX_DIRECTORIES {
                let Some((dir, depth)) = queue.pop_front() else {
                    break;
                };
                if same_path(&dir, &layout.data) {
                    continue;
                }
                if let Some(source) = describe(&dir, None, None, origin.clone(), &layout.data) {
                    if paths.insert(path_key(&dir)) {
                        catalog.sources.push(source);
                    }
                    continue;
                }
                if depth < MAX_DEPTH {
                    queue.extend(
                        child_directories(&dir)
                            .into_iter()
                            .map(|path| (path, depth + 1)),
                    );
                }
            }
            if !queue.is_empty() {
                catalog.warnings.push(format!(
                    "root '{}' exceeds {MAX_DIRECTORIES} directories",
                    root.display()
                ));
            }
        }
        for path in child_directories(&layout.data.join("migrated")) {
            if let Ok(Some(migration)) = read_json(&path.join("migration.json"))
                && migration["format"] == "latticelog.migration"
                && migration["version"] == 1
                && let Some(name) = migration["name"].as_str().filter(|name| !name.is_empty())
                && paths.insert(path_key(&path))
            {
                catalog.sources.push(Source {
                    name: name.into(),
                    store: path.join("store"),
                    kind: "migrated",
                    service: Some(name.into()),
                    environment: None,
                    processes: None,
                    migration: Some(migration),
                    origin: "migrated".into(),
                    path,
                });
            }
        }
        catalog.assign_names();
        catalog.data = layout.data.clone();
        let mut allowed = catalog.roots.clone();
        for folder in config["allow"].as_array().into_iter().flatten() {
            allowed.push(absolute(Path::new(folder.as_str().unwrap_or_default()))?);
        }
        allowed.append(&mut catalog.allowed);
        for folder in allowed {
            if !catalog
                .allowed
                .iter()
                .any(|known| same_path(known, &folder))
            {
                catalog.allowed.push(folder);
            }
        }
        Ok(catalog)
    }

    fn assign_names(&mut self) {
        let mut names = HashSet::new();
        self.sources.sort_by_key(|source| source.kind != "migrated");
        for source in &mut self.sources {
            if names.insert(source.name.to_lowercase()) {
                continue;
            }
            let base = source.name.clone();
            if let Some(env) = &source.environment {
                let alternative = format!("{base}@{env}");
                if names.insert(alternative.to_lowercase()) {
                    source.name = alternative;
                }
            }
            if source.name == base {
                for index in 2.. {
                    let alternative = format!("{base}#{index}");
                    if names.insert(alternative.to_lowercase()) {
                        source.name = alternative;
                        break;
                    }
                }
            }
            self.warnings.push(format!(
                "duplicate source {base:?} listed as {:?}",
                source.name
            ));
        }
        self.sources
            .sort_by_key(|source| source.name.to_lowercase());
    }

    pub fn select(&self, names: &Value) -> Result<Vec<&Source>, Error> {
        if names.is_null() || names == "*" {
            return Ok(self.sources.iter().collect());
        }
        let names: Vec<_> = match names {
            Value::String(name) => vec![name.as_str()],
            Value::Array(values) => values
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .ok_or_else(|| Error::usage("source names must be strings"))
                })
                .collect::<Result<_, _>>()?,
            _ => return Err(Error::usage("source must be a name or a list of names")),
        };
        if names.contains(&"*") {
            return Ok(self.sources.iter().collect());
        }
        if names.is_empty() {
            return Err(Error::usage("source list is empty"));
        }
        let mut selected: Vec<&Source> = Vec::new();
        for name in names {
            let key = name.to_lowercase();
            let source = self
                .sources
                .iter()
                .find(|source| source.name.to_lowercase() == key)
                .ok_or_else(|| Error::usage(format!("unknown source {name:?}")))?;
            if !selected.iter().any(|item| std::ptr::eq(*item, source)) {
                selected.push(source);
            }
        }
        selected.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(selected)
    }

    pub fn document(&self, served_by: &str) -> Value {
        let mut value = json!({"served_by": served_by, "sources": self.sources.iter().map(Source::describe).collect::<Vec<_>>(),
            "roots": self.roots, "warnings": self.warnings});
        if !self.bound {
            value["migration_allowed_in"] = json!(self.allowed);
            value["data_folder"] = json!(self.data);
            if let Some(file) = &self.project_file {
                value["project_file"] = json!(file);
            }
        }
        value
    }

    /// `None` when `path` may be read for migration; otherwise the reason, phrased for the user.
    pub fn check_allowed(&self, path: &Path) -> Option<String> {
        if self.bound {
            return Some("Migration is not available when the MCP server is bound to a single store (start 'latticelog mcp' without a store).".into());
        }
        let full = absolute(path).unwrap_or_else(|_| path.to_owned());
        // Compared as the file system resolves them: short names (RUNNER~1), links and /var → /private/var on
        // macOS would otherwise make the same folder look different.
        let real = real_path(&full);
        let under = |folder: &Path| is_under(&full, folder) || is_under(&real, &real_path(folder));
        if under(&self.data) {
            return Some(format!(
                "'{}' is inside the LatticeLog data folder; only original log files can be migrated.",
                full.display()
            ));
        }
        if self.allowed.iter().any(|folder| under(folder)) {
            return None;
        }
        let listed: Vec<String> = self
            .allowed
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        Some(format!(
            "'{}' is outside the registered roots and the migration allowlist, so it was not read. Ask the user to run 'latticelog roots add <folder>' or 'latticelog allow add <folder>' (or add it to [migrate] allow in latticelog.toml).{}",
            full.display(),
            if listed.is_empty() {
                " No folder is registered yet.".to_owned()
            } else {
                format!(" Allowed: {}", listed.join("; "))
            }
        ))
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Project {
    roots: Vec<PathBuf>,
    sources: BTreeMap<String, ProjectSource>,
    migrate: ProjectMigrate,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ProjectMigrate {
    allow: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ProjectSource {
    Path(PathBuf),
    Options {
        path: PathBuf,
        environment: Option<String>,
    },
}

pub fn find_project(path: &Path) -> io::Result<Option<PathBuf>> {
    let path = absolute(path)?;
    if path
        .file_name()
        .is_some_and(|name| name == "latticelog.toml")
        && path.is_file()
    {
        return Ok(Some(path));
    }
    if !path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "project folder does not exist",
        ));
    }
    Ok(path
        .ancestors()
        .map(|dir| dir.join("latticelog.toml"))
        .find(|path| path.is_file()))
}

fn child_directories(path: &Path) -> Vec<PathBuf> {
    let mut directories: Vec<_> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
        })
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            !name.starts_with('.')
                && !matches!(
                    name.as_str(),
                    "node_modules" | "__pycache__" | "site-packages" | "venv" | "env"
                )
        })
        .map(|entry| entry.path())
        .collect();
    directories.sort();
    directories
}

fn process_folders(path: &Path) -> Vec<PathBuf> {
    let mut processes: Vec<_> = child_directories(path)
        .into_iter()
        .filter_map(|path| {
            let process = path
                .file_name()?
                .to_str()?
                .strip_prefix("p-")?
                .parse::<u64>()
                .ok()?;
            Some((process, path))
        })
        .collect();
    processes.sort_by_key(|(id, _)| *id);
    processes.into_iter().map(|(_, path)| path).collect()
}

fn describe(
    path: &Path,
    alias: Option<String>,
    environment: Option<String>,
    origin: String,
    data: &Path,
) -> Option<Source> {
    let manifest = read_json(&path.join(SOURCE_FILE))
        .ok()
        .flatten()
        .filter(|manifest| {
            manifest["format"] == "latticelog.source"
                && manifest["version"] == 1
                && manifest["service"]
                    .as_str()
                    .is_some_and(|name| !name.is_empty())
        });
    let service = manifest
        .as_ref()
        .and_then(|value| value["service"].as_str())
        .map(str::to_owned);
    let environment = environment.or_else(|| {
        manifest
            .as_ref()?
            .get("environment")?
            .as_str()
            .map(str::to_owned)
    });
    let (store, kind, processes) = if path.join("STORE.json").is_file() {
        (path.to_owned(), "dotnet-store", None)
    } else {
        let name = service.as_deref()?;
        let slug: String = name
            .encode_utf16()
            .take(48)
            .map(|unit| {
                char::from_u32(u32::from(unit))
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                    .unwrap_or('_')
            })
            .collect();
        let id = Sha256::digest(path_key(path).as_bytes());
        let index = data.join("index").join(format!(
            "{slug}-{}",
            id[..6]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        ));
        let producer = manifest
            .as_ref()
            .and_then(|value| value["producer"].as_str());
        let kind = match producer {
            Some("latticelog-rust") => "rust-local",
            Some("latticelog-typescript") => "typescript-local",
            _ => "python-local",
        };
        (index.join("store"), kind, Some(process_folders(path).len()))
    };
    let name = alias.or_else(|| service.clone()).unwrap_or_else(|| {
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned()
    });
    Some(Source {
        name,
        path: path.to_owned(),
        store,
        kind,
        origin,
        service,
        environment,
        processes,
        migration: None,
    })
}

/// Whether `path` is `folder` or inside it (case-insensitive on Windows).
pub fn is_under(path: &Path, folder: &Path) -> bool {
    let key = |p: &Path| {
        let text = p.to_string_lossy().trim_end_matches(['\\', '/']).to_owned();
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        }
    };
    let (path, folder) = (key(path), key(folder));
    path == folder
        || path
            .strip_prefix(&folder)
            .is_some_and(|rest| rest.starts_with(['\\', '/']))
}

/// `path` as the file system resolves it (links, short names), without the `\?\` prefix Windows adds; the path
/// itself when it does not exist.
pub fn real_path(path: &Path) -> PathBuf {
    match fs::canonicalize(path) {
        Ok(real) => {
            let text = real.to_string_lossy();
            match text.strip_prefix(r"\?\UNC\") {
                Some(rest) => PathBuf::from(format!(r"\{rest}")),
                None => PathBuf::from(text.strip_prefix(r"\?\").unwrap_or(&text)),
            }
        }
        Err(_) => path.to_owned(),
    }
}
