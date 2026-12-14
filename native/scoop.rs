use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    env, fs,
    io::{BufRead, BufReader, Read},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

pub fn script(root: &Path) -> PathBuf {
    root.join("apps/scoop/current/bin/scoop.ps1")
}

pub fn detect(configured: Option<&str>) -> Option<PathBuf> {
    configured
        .map(PathBuf::from)
        .into_iter()
        .chain(env::var_os("SCOOP").map(PathBuf::from))
        .chain(
            env::var_os("PATH")
                .into_iter()
                .flat_map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
                .filter(|path| {
                    path.file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case("shims"))
                })
                .filter_map(|path| path.parent().map(Path::to_owned)),
        )
        .chain(env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("scoop")))
        .find(|root| script(root).is_file())
}

/// Logical environment group an installed package belongs to.
///
/// The hub only groups and surfaces Scoop installs; Scoop itself stays the
/// single source of truth for versions, install, update and cleanup.
#[derive(Clone, Copy, Eq, PartialEq, Debug, Hash, Default)]
pub enum Env {
    #[default]
    Other,
    Python,
    Node,
    Java,
    Go,
    Php,
    Nginx,
    Mysql,
    Mariadb,
    Postgres,
    Redis,
}

impl Env {
    pub const ALL: [Env; 10] = [
        Self::Python,
        Self::Node,
        Self::Java,
        Self::Go,
        Self::Php,
        Self::Nginx,
        Self::Mysql,
        Self::Mariadb,
        Self::Postgres,
        Self::Redis,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Python => "Python",
            Self::Node => "Node.js",
            Self::Java => "Java",
            Self::Go => "Go",
            Self::Php => "PHP",
            Self::Nginx => "Nginx",
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
            Self::Postgres => "PostgreSQL",
            Self::Redis => "Redis",
            Self::Other => "其他工具",
        }
    }
}

#[derive(Clone)]
pub struct Version {
    pub package: String,
    pub version: String,
    pub current: bool,
    pub held: bool,
    pub bucket: String,
    /// Detected runtime labels used for free-text search and entry binding.
    pub families: Vec<&'static str>,
    /// Evidence-based environment group assigned at scan time.
    pub env: Env,
    /// Installed folder size in bytes; computed during the inventory walk.
    pub size_bytes: u64,
    /// Manifest description from `manifest.json`.
    pub description: String,
    /// Project homepage from `manifest.json`.
    pub homepage: String,
    /// Install record modification time; `None` when the descriptor is missing.
    pub installed_at: Option<SystemTime>,
}

/// Static description of one runtime/service group.
///
/// Classification relies on concrete evidence rather than package-name
/// guessing: a package ships a known launcher executable, or its curated Scoop
/// slug is listed here. There is deliberately no substring matching on the
/// package name, which otherwise produces false positives (for instance
/// `vcredist` must not be filed under `redis`).
struct RuntimeSpec<'a> {
    env: Env,
    /// Launcher executables this runtime ships; matched by exact base name in
    /// the package root and `bin/` only — the scan never recurses into
    /// bundled directories such as `node_modules`.
    launchers: &'a [&'a str],
    /// Curated Scoop slugs for this group, matched exactly (lowercase) when no
    /// launcher is visible.
    slugs: &'a [&'a str],
}

const RUNTIME_SPECS: &[RuntimeSpec<'static>] = &[
    RuntimeSpec {
        env: Env::Python,
        launchers: &["python.exe", "pythonw.exe"],
        slugs: &[
            "python",
            "python3",
            "miniconda3",
            "anaconda3",
            "miniforge3",
            "conda",
        ],
    },
    RuntimeSpec {
        env: Env::Node,
        launchers: &["node.exe"],
        slugs: &["nodejs", "node", "ltsnode"],
    },
    RuntimeSpec {
        env: Env::Java,
        launchers: &["java.exe", "javaw.exe"],
        slugs: &[
            "openjdk",
            "temurin",
            "zulu",
            "corretto",
            "microsoft-openjdk",
            "liberica",
            "graalvm-jdk",
            "adoptopenjdk",
            "jdk",
            "jre",
        ],
    },
    RuntimeSpec {
        env: Env::Go,
        launchers: &["go.exe"],
        slugs: &["go", "golang"],
    },
    RuntimeSpec {
        env: Env::Php,
        launchers: &["php.exe"],
        slugs: &["php"],
    },
    RuntimeSpec {
        env: Env::Nginx,
        launchers: &["nginx.exe"],
        slugs: &["nginx"],
    },
    RuntimeSpec {
        env: Env::Mysql,
        launchers: &["mysqld.exe"],
        slugs: &["mysql"],
    },
    RuntimeSpec {
        env: Env::Mariadb,
        launchers: &["mariadbd.exe"],
        slugs: &["mariadb"],
    },
    RuntimeSpec {
        env: Env::Postgres,
        launchers: &["postgres.exe"],
        slugs: &["postgresql", "postgres"],
    },
    RuntimeSpec {
        env: Env::Redis,
        launchers: &["redis-server.exe"],
        slugs: &["redis"],
    },
];

/// Classify an installed version from the strongest available evidence, in
/// order: launchers declared by its manifest, launcher executables actually
/// shipped in the package, then an exact curated slug match. Anything
/// unrecognized falls back to [`Env::Other`].
pub fn classify(package: &str, manifest: Option<&Value>, folder: &Path) -> Env {
    let declared = manifest_launchers(manifest);
    let shipped = shallow_launchers(folder);
    let slug = package.to_ascii_lowercase();

    for spec in RUNTIME_SPECS {
        let ships = |name: &str| spec.launchers.contains(&name);
        if declared.iter().any(|name| ships(name)) || shipped.iter().any(|name| ships(name)) {
            return spec.env;
        }
    }
    for spec in RUNTIME_SPECS {
        if spec.slugs.contains(&slug.as_str()) {
            return spec.env;
        }
    }
    Env::Other
}

fn manifest_launchers(manifest: Option<&Value>) -> Vec<String> {
    let Some(bin) = manifest.and_then(|manifest| manifest.get("bin")) else {
        return Vec::new();
    };
    let mut launchers = Vec::new();
    match bin {
        Value::String(name) => launchers.push(launcher_name(name)),
        Value::Array(entries) => {
            for entry in entries {
                let name = entry
                    .as_str()
                    .or_else(|| entry.get(0).and_then(|value| value.as_str()));
                if let Some(name) = name {
                    launchers.push(launcher_name(name));
                }
            }
        }
        _ => {}
    }
    launchers
}

fn launcher_name(raw: &str) -> String {
    Path::new(raw)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(raw)
        .to_ascii_lowercase()
}

fn shallow_launchers(folder: &Path) -> HashSet<String> {
    let mut launchers = HashSet::new();
    for dir in [folder, &folder.join("bin")] {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_file())
                && let Some(name) = entry.file_name().to_str()
            {
                launchers.insert(name.to_ascii_lowercase());
            }
        }
    }
    launchers
}

pub fn inventory(root: &Path) -> Result<Vec<Version>> {
    if !script(root).is_file() {
        bail!("找不到 Scoop 安装：{}", root.display());
    }
    let package_dirs: Vec<PathBuf> = fs::read_dir(root.join("apps"))?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            valid_segment(&name)
                && !name.eq_ignore_ascii_case("scoop")
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
        })
        .map(|entry| entry.path())
        .collect();

    // 目录遍历以包为单位并行：本地元数据/IO 很轻，封顶线程数避免为每个包起一个线程。
    let mut collected: Vec<(Version, Option<SystemTime>)> = Vec::new();
    let workers = walk_parallelism();
    std::thread::scope(|scope| {
        let chunk_size = package_dirs.len().div_ceil(workers).max(1);
        let mut handles = Vec::with_capacity(workers);
        for chunk in package_dirs.chunks(chunk_size) {
            let chunk = chunk.to_vec();
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                for dir in &chunk {
                    local.extend(scan_package(dir));
                }
                local
            }));
        }
        for handle in handles {
            collected.extend(handle.join().unwrap_or_default());
        }
    });

    collected.sort_unstable_by(|(a, a_time), (b, b_time)| {
        a.package
            .cmp(&b.package)
            .then_with(|| b.current.cmp(&a.current))
            .then_with(|| b_time.cmp(a_time))
            .then_with(|| b.version.cmp(&a.version))
    });
    // Scoop uses the newest install record as its fallback when current has no junction.
    let mut start = 0;
    while start < collected.len() {
        collected[start].0.current = true;
        start += collected[start..]
            .partition_point(|(item, _)| item.package == collected[start].0.package);
    }
    Ok(collected.into_iter().map(|(version, _)| version).collect())
}

fn walk_parallelism() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8)
}

/// 读取单个包目录下的全部版本；包之间无共享状态，可在线程间并行。
fn scan_package(path: &Path) -> Vec<(Version, Option<SystemTime>)> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let name = name.to_owned();
    // current 是指向当前版本的 junction；读取联接目标的末级目录名即可判定当前版本，
    // 避免对每个版本再做一次 canonicalize（解析联接在冷缓存下开销明显）。
    let current_target = fs::read_link(path.join("current"))
        .ok()
        .and_then(|target| target.file_name().map(|n| n.to_string_lossy().into_owned()));
    let Ok(versions) = fs::read_dir(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for version in versions.flatten() {
        let Some(value) = version.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if value.eq_ignore_ascii_case("current") || !valid_segment(&value) {
            continue;
        }
        if !version.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let folder = version.path();
        let Some(manifest) = read_json(&folder, &["manifest.json", "scoop-manifest.json"]) else {
            continue;
        };
        let (descriptor, installed_at) =
            read_descriptor(&folder, &["scoop-install.json", "install.json"]);
        let families = [
            ("Python", "python.exe"),
            ("Java", "bin/java.exe"),
            ("Node", "node.exe"),
            ("Go", "bin/go.exe"),
            ("PHP", "php.exe"),
            ("Nginx", "nginx.exe"),
            ("MySQL", "bin/mysqld.exe"),
            ("MariaDB", "bin/mariadbd.exe"),
            ("PostgreSQL", "bin/postgres.exe"),
            ("Redis", "redis-server.exe"),
        ]
        .into_iter()
        .filter_map(|(family, file)| folder.join(file).is_file().then_some(family))
        .collect();
        let env = classify(&name, Some(&manifest), &folder);
        let current = current_target.as_deref() == Some(value.as_str());
        let description = manifest
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let homepage = manifest
            .get("homepage")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        out.push((
            Version {
                package: name.clone(),
                version: value,
                current,
                held: descriptor["hold"].as_bool().unwrap_or_default(),
                bucket: descriptor["bucket"].as_str().unwrap_or_default().into(),
                families,
                env,
                // 体积不在首屏扫描里递归统计：先出列表，后台体积回填（见 [`collect_sizes`]）。
                size_bytes: 0,
                description,
                homepage,
                installed_at,
            },
            installed_at,
        ));
    }
    out
}

/// 递归统计目录占用字节；跳过符号链接/联接，避免环回重复计数。
/// 单次 `metadata` 同时取类型与大小，避免额外的 `file_type` 系统调用。
fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            total += dir_size(&entry.path());
        } else {
            total += meta.len();
        }
    }
    total
}

/// 目录/文件的修改时间，换算成 Unix 毫秒；取不到时退回 0（等于「永远未命中」）。
fn mtime_millis(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// 单个版本目录的体积记录。
#[derive(Clone, Debug)]
pub struct SizeRow {
    pub package: String,
    pub version: String,
    pub path: String,
    /// 版本目录的修改时间（毫秒）：目录没动过就直接复用缓存字节数。
    pub stamp: i64,
    pub bytes: u64,
    /// 本次是否直接复用了缓存，调用方据此决定要不要回写。
    pub reused: bool,
}

/// 体积缓存行的形状：`(目录修改时间, 字节数, 统计时刻的 Unix 秒)`。
pub type CachedSize = (i64, u64, u64);

/// 后台体积回填：遍历已安装版本目录，命中 `cached` 的版本不再深递归。
/// 与首屏库存扫描解耦，避免深递归拖慢列表出现。
pub fn collect_sizes(root: &Path, cached: &HashMap<String, CachedSize>) -> Vec<SizeRow> {
    let Ok(package_dirs) = fs::read_dir(root.join("apps")) else {
        return Vec::new();
    };
    let package_dirs: Vec<PathBuf> = package_dirs
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            valid_segment(&name)
                && !name.eq_ignore_ascii_case("scoop")
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
        })
        .map(|entry| entry.path())
        .collect();

    let workers = walk_parallelism();
    let mut out = Vec::new();
    std::thread::scope(|scope| {
        let chunk_size = package_dirs.len().div_ceil(workers).max(1);
        let mut handles = Vec::with_capacity(workers);
        for chunk in package_dirs.chunks(chunk_size) {
            let chunk = chunk.to_vec();
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                for dir in &chunk {
                    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    let Ok(versions) = fs::read_dir(dir) else {
                        continue;
                    };
                    for version in versions.flatten() {
                        let value = version.file_name().to_string_lossy().into_owned();
                        if value.eq_ignore_ascii_case("current") || !valid_segment(value.as_str()) {
                            continue;
                        }
                        if !version.file_type().is_ok_and(|kind| kind.is_dir()) {
                            continue;
                        }
                        let path = version.path();
                        // 版本目录的时间戳没变就不用再往下走一遍文件树。
                        let Ok(meta) = version.metadata() else {
                            continue;
                        };
                        let stamp = mtime_millis(&meta);
                        let key = path.to_string_lossy().into_owned();
                        let (bytes, reused) = match cached.get(&key) {
                            Some((cached_stamp, cached_bytes, _)) if *cached_stamp == stamp => {
                                (*cached_bytes, true)
                            }
                            _ => (dir_size(&path), false),
                        };
                        local.push(SizeRow {
                            package: name.to_owned(),
                            version: value.to_owned(),
                            path: key,
                            stamp,
                            bytes,
                            reused,
                        });
                    }
                }
                local
            }));
        }
        for handle in handles {
            out.extend(handle.join().unwrap_or_default());
        }
    });
    out
}

fn read_json(folder: &Path, names: &[&str]) -> Option<Value> {
    names
        .iter()
        .map(|name| folder.join(name))
        .find(|path| path.is_file())
        .and_then(|path| fs::File::open(path).ok())
        .and_then(|file| serde_json::from_reader(file.take(64 * 1024)).ok())
}

fn read_descriptor(folder: &Path, names: &[&str]) -> (Value, Option<SystemTime>) {
    let path = names
        .iter()
        .map(|name| folder.join(name))
        .find(|path| path.is_file());
    let installed_at = path
        .as_ref()
        .and_then(|path| path.metadata().ok()?.modified().ok());
    let value = path
        .and_then(|path| fs::File::open(path).ok())
        .and_then(|file| serde_json::from_reader(file.take(64 * 1024)).ok())
        .unwrap_or_default();
    (value, installed_at)
}

/// Number of distinct installed packages (versions are collapsed per package).
pub fn package_count(versions: &[Version]) -> usize {
    versions
        .iter()
        .map(|item| item.package.as_str())
        .collect::<HashSet<_>>()
        .len()
}

/// Number of current packages marked as held (frozen from updates).
pub fn held_count(versions: &[Version]) -> usize {
    versions
        .iter()
        .filter(|item| item.current && item.held)
        .map(|item| item.package.as_str())
        .collect::<HashSet<_>>()
        .len()
}

fn valid_segment(value: &str) -> bool {
    !matches!(value, "" | "." | "..")
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
}

pub fn is_bucket_name(name: &str) -> bool {
    valid_segment(name)
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Operation {
    Status,
    Sync,
    Install,
    Update,
    Reset,
    Cleanup,
    Uninstall,
    Hold,
    Unhold,
}

impl Operation {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Status => "检查更新",
            Self::Sync => "同步软件源",
            Self::Install => "安装",
            Self::Update => "更新",
            Self::Reset => "切换当前版本",
            Self::Cleanup => "清理历史版本",
            Self::Uninstall => "卸载",
            Self::Hold => "冻结更新",
            Self::Unhold => "解除冻结",
        }
    }

    fn arguments(self, value: &str) -> Result<Vec<&str>> {
        let name = match self {
            Self::Status => return Ok(vec!["status", "--local"]),
            Self::Sync => return Ok(vec!["update"]),
            Self::Install => "install",
            Self::Update => "update",
            Self::Reset => "reset",
            Self::Cleanup => "cleanup",
            Self::Uninstall => "uninstall",
            Self::Hold => "hold",
            Self::Unhold => "unhold",
        };
        let valid = match self {
            Self::Install => {
                let (package, version) = value
                    .split_once('@')
                    .map_or((value, None), |(before, after)| (before, Some(after)));
                let valid_name = package.split_once('/').map_or_else(
                    || valid_segment(package),
                    |(bucket, app)| valid_segment(bucket) && valid_segment(app),
                );
                valid_name && version.is_none_or(valid_segment)
            }
            Self::Reset => value
                .split_once('@')
                .is_some_and(|(package, version)| valid_segment(package) && valid_segment(version)),
            _ => valid_segment(value),
        };
        if !valid {
            bail!("请输入有效的 Scoop 包名或版本");
        }
        Ok(vec![name, value])
    }
}

pub struct Output {
    pub success: bool,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct ObjectRow {
    pub name: String,
    pub latest: String,
    pub source: String,
    pub note: String,
}

/// Streaming events emitted by a running Scoop command.
#[derive(Clone, Debug)]
pub enum Event {
    /// One line of command output, already stripped of control sequences.
    Log(String),
    /// A batched package command finished; `index` refers to the submitted value.
    Progress { index: usize, failed: bool },
    /// The whole invocation finished; the UI pump can stop waiting.
    Finished,
}

const PROGRESS_MARKER: &str = "@@superbay-progress\t";

#[derive(Default)]
struct Capture {
    lines: VecDeque<String>,
    bytes: usize,
    truncated: bool,
}

impl Capture {
    const LIMIT: usize = 64 * 1024;

    fn push(&mut self, line: String) {
        self.bytes += line.len() + 1;
        self.lines.push_back(line);
        while self.bytes > Self::LIMIT {
            let Some(front) = self.lines.pop_front() else {
                self.bytes = 0;
                break;
            };
            self.bytes = self.bytes.saturating_sub(front.len() + 1);
            self.truncated = true;
        }
    }

    fn text(&self) -> String {
        let mut text = String::with_capacity(self.bytes + 4);
        if self.truncated {
            text.push_str("…\n");
        }
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                text.push('\n');
            }
            text.push_str(line);
        }
        text
    }
}

/// 读取已安装软件的最新版本；只跑一次 `scoop status --local`。
pub fn status(root: &Path) -> Result<(Vec<ObjectRow>, String)> {
    let (value, details) = invoke_json(root, &["status", "--local"], false)?;
    let rows = value
        .as_array()
        .context("Scoop 返回了无法识别的对象格式")?
        .iter()
        .filter_map(|row| {
            let field = |key| row[key].as_str().unwrap_or_default();
            let name = field("Name");
            if name.is_empty() {
                return None;
            }
            Some(ObjectRow {
                name: name.to_owned(),
                latest: field("Latest Version").to_owned(),
                source: field("Source").to_owned(),
                note: [
                    field("Info"),
                    field("Missing Dependencies"),
                    field("Binaries"),
                ]
                .into_iter()
                .filter(|item| !item.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
            })
        })
        .collect();
    Ok((rows, details))
}

#[allow(dead_code)]
pub fn execute_many(
    root: &Path,
    operation: Operation,
    values: &[String],
) -> Result<(Vec<ObjectRow>, String)> {
    execute_many_stream(root, operation, values, None)
}

/// Runs package operations in one Scoop session and reports each package as it
/// completes, so the manager can show live progress next to its existing list.
pub fn execute_many_stream(
    root: &Path,
    operation: Operation,
    values: &[String],
    events: Option<async_channel::Sender<Event>>,
) -> Result<(Vec<ObjectRow>, String)> {
    let mut commands = Vec::new();
    let mut rows = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let name = if value.is_empty() || operation == Operation::Sync {
            operation.label()
        } else {
            value
        };
        let mut row = ObjectRow {
            name: name.into(),
            latest: String::new(),
            source: String::new(),
            note: String::new(),
        };
        match operation.arguments(value) {
            Ok(args) => {
                row.note = "未收到执行结果".into();
                commands.push((index, args));
            }
            Err(error) => row.note = error.to_string(),
        }
        rows.push(row);
    }
    if commands.is_empty() {
        return Ok((rows, String::new()));
    }
    let batch = serde_json::to_string(&commands)?;
    let (results, details) = invoke_json_events(root, &["", &batch], false, events)?;
    for result in results.as_array().context("Scoop 没有返回软件包操作结果")? {
        let Some(index) = result["Name"]
            .as_str()
            .and_then(|value| value.parse::<usize>().ok())
        else {
            continue;
        };
        if let Some(row) = rows.get_mut(index) {
            row.note = if result["Info"] == "0" {
                "已完成".into()
            } else {
                classify_failure(&details).to_owned()
            };
        }
    }
    Ok((rows, details))
}

pub fn configured_values(root: &Path) -> Result<Value> {
    invoke_json(root, &["config"], true).map(|(value, _)| value)
}

pub fn buckets(root: &Path) -> Result<Vec<ObjectRow>> {
    let (value, _) = invoke_json(root, &["bucket", "list"], false)?;
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some(ObjectRow {
                name: row["Name"].as_str()?.to_owned(),
                source: row["Source"].as_str().unwrap_or_default().into(),
                latest: String::new(),
                note: [
                    row["Manifests"]
                        .as_str()
                        .map(|value| format!("{value} 个软件")),
                    row["Updated"].as_str().map(str::to_owned),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            })
        })
        .collect())
}

/// 缓存目录：优先取 Scoop 配置里的自定义 `cache_path`（绝对路径），否则回退 `<root>/cache`。
pub fn cache_dir(root: &Path) -> PathBuf {
    config_value(root, "cache_path")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| root.join("cache"))
}

/// 读取 Scoop 持久化配置文件中的字符串字段；配置缺失或类型不符时返回 `None`。
fn config_value(root: &Path, key: &str) -> Option<String> {
    let raw = fs::read_to_string(root.join("config").join("scoop-config.json")).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// `scoop checkup` 体检结果：一行一条，`ok` 为通过/提示，否则为待处理问题。
#[derive(Clone, Debug)]
pub struct CheckupLine {
    pub ok: bool,
    pub text: String,
}

/// 运行环境体检：返回逐条诊断（缺 7zip/git/aria2、PATH、依赖等），原始输出留作明细。
pub fn checkup(root: &Path) -> Result<Vec<CheckupLine>> {
    let (_, details) = invoke_json(root, &["checkup"], false)?;
    Ok(details
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            let ok = !(lower.contains("warn")
                || lower.contains("missing")
                || lower.contains("error")
                || lower.contains("not found")
                || lower.contains("建议"));
            CheckupLine {
                ok,
                text: line.to_owned(),
            }
        })
        .collect())
}

/// `scoop export`：把已安装包导出为 `name` 或 `name@version` 引用清单。
pub fn export_list(root: &Path) -> Result<Vec<String>> {
    let (value, _) = invoke_json(root, &["export"], false)?;
    let rows = value
        .as_array()
        .context("Scoop 导出格式无法识别")?
        .iter()
        .filter_map(|row| {
            let name = row["Name"].as_str()?;
            if name.is_empty() {
                return None;
            }
            let version = row["Version"].as_str().unwrap_or_default();
            Some(if version.is_empty() {
                name.to_owned()
            } else {
                format!("{name}@{version}")
            })
        })
        .collect::<Vec<_>>();
    let mut rows = rows;
    rows.sort();
    rows.dedup();
    Ok(rows)
}

/// 从导入文件内容解析包引用：支持 JSON 数组（`[{"Name":..,"Version":..}]`）或纯文本每行一个 `name[@version]`。
pub fn parse_import_content(content: &str) -> Vec<String> {
    if let Ok(value) = serde_json::from_str::<Value>(content) {
        let from_json: Vec<String> = match &value {
            Value::Array(items) => items
                .iter()
                .filter_map(|row| {
                    let name = row["Name"].as_str()?;
                    let version = row["Version"].as_str().unwrap_or_default();
                    Some(if version.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{name}@{version}")
                    })
                })
                .collect(),
            Value::Object(_) => {
                let name = value["Name"].as_str().unwrap_or_default();
                let version = value["Version"].as_str().unwrap_or_default();
                if name.is_empty() {
                    Vec::new()
                } else if version.is_empty() {
                    vec![name.to_owned()]
                } else {
                    vec![format!("{name}@{version}")]
                }
            }
            _ => Vec::new(),
        };
        if !from_json.is_empty() {
            return from_json;
        }
    }
    content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .flat_map(|line| line.split([',', '，', ';', '，', '\t', ' ']))
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

/// 按日志关键词把粗粒度失败归因为可操作的提示；无法判定时回退到通用失败话术。
pub fn classify_failure(log: &str) -> &'static str {
    let lower = log.to_ascii_lowercase();
    if lower.contains("hash") || lower.contains("checksum") || lower.contains("校验") {
        "下载校验失败：哈希不匹配，请检查网络后重试"
    } else if lower.contains("timeout") || lower.contains("timed out") || lower.contains("超时") {
        "网络超时：下载中断，请稍后重试"
    } else if lower.contains("being used")
        || lower.contains("locked")
        || lower.contains("占用")
        || lower.contains("denied")
    {
        "文件被占用：请关闭相关程序后重试"
    } else if lower.contains("7zip")
        || lower.contains("git")
        || lower.contains("missing dependency")
        || lower.contains("依赖")
    {
        "缺少依赖组件：可运行环境体检查看缺失项"
    } else {
        "操作失败，详见命令输出"
    }
}

/// 扫描下载缓存：返回 `(总字节数, 文件数)`。
pub fn cache_scan(root: &Path) -> (u64, usize) {
    let dir = cache_dir(root);
    let Ok(entries) = fs::read_dir(&dir) else {
        return (0, 0);
    };
    let mut total = 0u64;
    let mut count = 0usize;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        total += meta.len();
        count += 1;
    }
    (total, count)
}

/// 清理下载缓存：`package` 为 `None` 时清空全部，否则删除文件名前缀匹配的条目。
/// 返回 `(释放字节数, 删除文件数)`。
pub fn cache_clean(root: &Path, package: Option<&str>) -> (u64, usize) {
    let dir = cache_dir(root);
    let Ok(entries) = fs::read_dir(&dir) else {
        return (0, 0);
    };
    let prefix = package.map(|pkg| pkg.to_ascii_lowercase());
    let mut freed = 0u64;
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let matches = match &prefix {
            None => true,
            Some(prefix) => name.to_ascii_lowercase().starts_with(prefix.as_str()),
        };
        if matches && fs::remove_file(entry.path()).is_ok() {
            freed += meta.len();
            removed += 1;
        }
    }
    (freed, removed)
}

/// 本地软件源索引：直接读 `buckets/*/bucket/*.json` 清单，不启子进程、不联网，
/// 输入即出结果；安装与版本管理仍交由 Scoop 执行。
pub mod index {
    use super::*;

    /// 单次搜索的结果上限：再往后用户也不会翻，排序后直接截断。
    pub const LIMIT: usize = 300;

    #[derive(Clone, Debug)]
    pub struct Package {
        pub name: String,
        pub version: String,
        pub bucket: String,
        pub summary: String,
        /// 预先折叠大小写的名称与说明，避免每次按键都重新分配。
        lower_name: String,
        lower_summary: String,
    }

    impl Package {
        fn new(name: String, version: String, bucket: String, summary: String) -> Self {
            Self {
                lower_name: name.to_ascii_lowercase(),
                lower_summary: summary.to_ascii_lowercase(),
                name,
                version,
                bucket,
                summary,
            }
        }

        /// 安装目标：`bucket/name`，与 `scoop install` 的写法一致。
        pub fn target(&self) -> String {
            format!("{}/{}", self.bucket, self.name)
        }

        fn score(&self, tokens: &[&str]) -> Option<u32> {
            let mut total = 0;
            for token in tokens {
                total += if *token == self.lower_name {
                    120
                } else if self.lower_name.starts_with(token) {
                    100
                } else if self
                    .lower_name
                    .split(|ch: char| !ch.is_ascii_alphanumeric())
                    .any(|word| word.starts_with(token))
                {
                    // 连字符、下划线切开的分段命中也算强匹配（`lts` → `nodejs-lts`）。
                    90
                } else if self.lower_name.contains(token) {
                    80
                } else if self.bucket.eq_ignore_ascii_case(token) {
                    60
                } else if self.lower_summary.contains(token) {
                    35
                } else {
                    return None;
                };
            }
            Some(total)
        }
    }

    #[derive(Default, Clone, Debug)]
    pub struct Index {
        packages: Vec<Package>,
        buckets: usize,
    }

    /// 单个清单文件的指纹与解析结果。
    ///
    /// `reused` 表示本次扫描直接命中了缓存：调用方据此判断是否需要回写数据库，
    /// 没变化的启动因此一次写库都不做。
    #[derive(Clone, Debug)]
    pub struct Manifest {
        pub path: String,
        pub size: u64,
        pub mtime: i64,
        pub name: String,
        pub version: String,
        pub bucket: String,
        pub summary: String,
        pub reused: bool,
    }

    /// 清单缓存行的形状：`(大小, 修改时间, 名称, 版本, 来源, 说明)`。
    pub type CachedManifest = (u64, i64, String, String, String, String);

    /// 来源目录缓存行的形状：`(目录时间戳, 清单条数, 统计时间)`。
    pub type CachedBucket = (i64, usize, i64);

    /// 一次扫描的结果：解析出的清单 + 实际参与的来源个数。
    #[derive(Default, Debug)]
    pub struct Scan {
        pub manifests: Vec<Manifest>,
        pub buckets: usize,
        /// 每个来源目录的指纹：`(目录路径, 目录时间戳, 清单条数)`，供下次整源跳过枚举。
        pub stamps: Vec<(String, i64, usize)>,
    }

    impl Index {
        /// 无缓存扫描：测试专用，等价于「缓存全未命中」的那一次。
        #[cfg(test)]
        pub fn build(root: &Path) -> Self {
            Self::from_scan(scan_manifests(root, &HashMap::new(), &HashMap::new()))
        }

        pub fn from_scan(scan: Scan) -> Self {
            let mut packages: Vec<Package> = scan
                .manifests
                .into_iter()
                .map(|manifest| {
                    Package::new(
                        manifest.name,
                        manifest.version,
                        manifest.bucket,
                        manifest.summary,
                    )
                })
                .collect();
            packages.sort_unstable_by(|a, b| {
                a.name
                    .cmp(&b.name)
                    .then_with(|| bucket_rank(&a.bucket).cmp(&bucket_rank(&b.bucket)))
            });
            Self {
                packages,
                buckets: scan.buckets,
            }
        }

        pub fn len(&self) -> usize {
            self.packages.len()
        }

        pub fn buckets(&self) -> usize {
            self.buckets
        }

        /// 关键词需全部命中；按命中强度排序，同级时官方源优先、再按名称。
        pub fn search(&self, query: &str) -> Vec<Package> {
            let query = query.trim().to_ascii_lowercase();
            if query.is_empty() {
                return Vec::new();
            }
            let tokens: Vec<&str> = query.split_whitespace().collect();
            let mut hits: Vec<(u32, &Package)> = self
                .packages
                .iter()
                .filter_map(|package| package.score(&tokens).map(|score| (score, package)))
                .collect();
            hits.sort_unstable_by(|(a, a_package), (b, b_package)| {
                b.cmp(a)
                    .then_with(|| {
                        bucket_rank(&a_package.bucket).cmp(&bucket_rank(&b_package.bucket))
                    })
                    .then_with(|| a_package.name.cmp(&b_package.name))
            });
            hits.into_iter()
                .take(LIMIT)
                .map(|(_, package)| package.clone())
                .collect()
        }
    }

    /// 扫描全部分组清单；单个清单损坏只跳过该项，不影响整体可用。
    ///
    /// 命中 `cached` 的清单只做一次 stat 比对，不读文件、不解析 JSON——这是
    /// 第二次启动几乎瞬间出结果的关键；`reused` 为假的条目才需要调用方回写。
    pub fn scan_manifests(
        root: &Path,
        cached: &HashMap<String, CachedManifest>,
        buckets_cache: &HashMap<String, CachedBucket>,
    ) -> Scan {
        let mut buckets: Vec<(String, PathBuf)> = fs::read_dir(root.join("buckets"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_owned();
                Some((name, entry.path().join("bucket")))
            })
            .collect();
        // `main` 在前：同名包优先展示官方源版本，其余按名称稳定排序。
        buckets.sort_unstable_by(|(a, _), (b, _)| {
            bucket_rank(a).cmp(&bucket_rank(b)).then_with(|| a.cmp(b))
        });

        // 按来源把缓存行分好组：整源命中时一次性还原，不必逐文件比对。
        let mut by_bucket: HashMap<&str, Vec<(&String, &CachedManifest)>> = HashMap::new();
        for (path, entry) in cached {
            by_bucket
                .entry(entry.4.as_str())
                .or_default()
                .push((path, entry));
        }

        let mut scan = Scan::default();
        for (bucket, dir) in buckets {
            // 名字不合法的源装不上，直接不参与搜索，避免点了才报错。
            if !is_bucket_name(&bucket) {
                continue;
            }
            // 目录时间戳一变，说明有清单被增删改名，整个源才需要重新枚举。
            let dir_key = dir.to_string_lossy().into_owned();
            let stamp = fs::metadata(&dir).ok().map(|meta| mtime_millis(&meta));
            let rows = by_bucket.get(bucket.as_str());
            if let (Some(stamp), Some(rows)) = (stamp, rows)
                && let Some((cached_stamp, cached_rows, _)) = buckets_cache.get(&dir_key)
                && *cached_stamp == stamp
                && *cached_rows == rows.len()
            {
                scan.buckets += 1;
                let mut restored: Vec<Manifest> = rows
                    .iter()
                    .map(
                        |(path, (size, mtime, name, version, bucket, summary))| Manifest {
                            path: (*path).clone(),
                            size: *size,
                            mtime: *mtime,
                            name: name.clone(),
                            version: version.clone(),
                            bucket: bucket.clone(),
                            summary: summary.clone(),
                            reused: true,
                        },
                    )
                    .collect();
                restored.sort_unstable_by(|a, b| a.path.cmp(&b.path));
                scan.stamps.push((dir_key, stamp, restored.len()));
                scan.manifests.extend(restored);
                continue;
            }
            let Ok(files) = fs::read_dir(&dir) else {
                continue;
            };
            scan.buckets += 1;
            let before = scan.manifests.len();

            for file in files.flatten() {
                let path = file.path();
                if !path.is_file() {
                    continue;
                }
                if !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                {
                    continue;
                }
                let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
                    continue;
                };
                if !is_bucket_name(name) {
                    continue;
                }
                // 目录枚举已经带回大小与时间，命中缓存时全程不额外开文件。
                let Ok(meta) = file.metadata() else { continue };
                let (size, mtime) = (meta.len(), mtime_millis(&meta));
                let path_key = path.to_string_lossy().into_owned();
                if let Some((c_size, c_mtime, c_name, c_version, c_bucket, c_summary)) =
                    cached.get(&path_key)
                    && *c_size == size
                    && *c_mtime == mtime
                {
                    scan.manifests.push(Manifest {
                        path: path_key,
                        size,
                        mtime,
                        name: c_name.clone(),
                        version: c_version.clone(),
                        bucket: c_bucket.clone(),
                        summary: c_summary.clone(),
                        reused: true,
                    });
                    continue;
                }
                let Ok(raw) = fs::read(&path) else { continue };
                // 清单偶尔带 UTF-8 BOM，直接解析会整体失败。
                let raw = raw.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&raw);
                let Ok(value) = serde_json::from_slice::<Value>(raw) else {
                    continue;
                };
                let text = |key: &str| {
                    value
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_owned()
                };
                scan.manifests.push(Manifest {
                    path: path_key,
                    size,
                    mtime,
                    name: name.to_owned(),
                    version: text("version"),
                    bucket: bucket.clone(),
                    summary: text("description"),
                    reused: false,
                });
            }
            if let Some(stamp) = stamp {
                scan.stamps
                    .push((dir_key, stamp, scan.manifests.len() - before));
            }
        }
        scan
    }

    fn bucket_rank(name: &str) -> u8 {
        match name {
            "main" => 0,
            "extras" => 1,
            "versions" => 2,
            _ => 3,
        }
    }
}

pub const CONFIG_FIELDS: &[&str] = &[
    "proxy",
    "cache_path",
    "default_architecture",
    "aria2-enabled",
    "aria2-fallback-enabled",
    "aria2-warning-enabled",
    "aria2-split",
    "aria2-max-connection-per-server",
    "aria2-min-split-size",
    "aria2-retry-wait",
    "aria2-options",
    "use_sqlite_cache",
    "gh_proxy",
    "url_replace",
    "desktop_shortcut",
    "uninstall_shortcut",
    "scoop_repo",
    "scoop_branch",
    "use_git_history",
    "no_junction",
    "use_external_7zip",
    "use_lessmsi",
    "show_update_log",
    "show_manifest",
    "force_update",
    "autostash_on_conflict",
    "update_nightly",
    "ignore_running_processes",
    "use_isolated_path",
    "shim",
    "shim_auto_refresh",
    "debug",
    "hold_update_until",
];

pub fn set_config(root: &Path, key: &str, value: Option<&str>) -> Result<()> {
    if !CONFIG_FIELDS.contains(&key) {
        bail!("不支持的 Scoop 设置");
    }
    if key == "aria2-options"
        && let Some(value) = value
    {
        serde_json::from_str::<Vec<String>>(value).context("ARIA2 附加选项需要 JSON 字符串数组")?;
    }
    let args = if let Some(value) = value {
        vec!["config", key, value]
    } else {
        vec!["config", "rm", key]
    };
    invoke_json(root, &args, false).map(|_| ())
}

pub fn change_bucket(root: &Path, name: &str, source: Option<&str>) -> Result<()> {
    if !valid_segment(name) {
        bail!("请输入有效的 bucket 名称");
    }
    let args = match source {
        None => vec!["bucket", "rm", name],
        Some("") => vec!["bucket", "add", name],
        Some(url) if url.starts_with("https://") || url.starts_with("http://") => {
            vec!["bucket", "add", name, url]
        }
        _ => bail!("请输入 HTTP 或 HTTPS 仓库地址"),
    };
    invoke_json(root, &args, false)?;
    Ok(())
}

fn invoke_json(root: &Path, args: &[&str], config: bool) -> Result<(Value, String)> {
    invoke_json_events(root, args, config, None)
}

fn invoke_json_events(
    root: &Path,
    args: &[&str],
    config: bool,
    events: Option<async_channel::Sender<Event>>,
) -> Result<(Value, String)> {
    let script_path = script(root);
    if !script_path.is_file() {
        bail!("Scoop 安装不可用");
    }
    let temp = tempfile::tempdir()?;
    let result_path = temp.path().join("objects.json");
    let arguments_path = temp.path().join("arguments.json");
    fs::write(&arguments_path, serde_json::to_vec(args)?)?;
    let script = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$exe = $env:SUPERBAY_SCOOP_SCRIPT
[object[]]$argv = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($env:SUPERBAY_SCOOP_ARGUMENTS))
$global:LASTEXITCODE = 0
if ($argv[0] -eq '') {
    $items = @(foreach ($item in (ConvertFrom-Json -InputObject $argv[1])) {
        [object[]]$command = $item[1]
        [Console]::WriteLine(($command -join ' '))
        $global:LASTEXITCODE = 0
        try {
            & $exe @command | Out-Host
            $resultCode = $LASTEXITCODE
        } catch {
            [Console]::WriteLine($_.Exception.Message)
            $resultCode = 1
        }
        [Console]::WriteLine("@@superbay-progress`t$($item[0])`t$resultCode")
        [pscustomobject]@{ Name = $item[0]; Info = $resultCode }
    })
    $global:LASTEXITCODE = 0
} elseif ($argv.Count -eq 3 -and $argv[0] -eq 'config' -and $argv[1] -eq 'aria2-options') {
    . (Join-Path (Split-Path $exe) '../lib/core.ps1')
    [object[]]$options = ConvertFrom-Json -InputObject $argv[2]
    $items = @(set_config $argv[1] $options)
} else {
    $items = @(& $exe @argv)
}
$code = $LASTEXITCODE
if ($env:SUPERBAY_SCOOP_CONFIG -eq '1') {
    $out = @{}
    foreach ($item in $items) {
        foreach ($key in (ConvertFrom-Json $env:SUPERBAY_SCOOP_FIELDS)) {
            if ($null -ne $item.$key) { $out[$key] = $item.$key }
        }
    }
} else {
    $out = @(foreach ($item in $items) {
        if ($null -eq $item -or $null -eq $item.PSObject.Properties['Name']) {
            if ($item -is [string]) { [Console]::WriteLine($item) }
            continue
        }
        $row = @{}
        foreach ($key in @('Name', 'Installed Version', 'Latest Version', 'Version', 'Source', 'Info', 'Missing Dependencies', 'Binaries', 'Manifests', 'Updated')) {
            $value = $item.$key
            if ($null -ne $value) {
                if ($value -is [array]) { $row[$key] = $value -join ' · ' }
                elseif ($value -is [datetime]) { $row[$key] = $value.ToString('yyyy-MM-dd HH:mm') }
                else { $row[$key] = [string]$value }
            }
        }
        $row
    })
}
$json = ConvertTo-Json -InputObject $out -Depth 5 -Compress
[IO.File]::WriteAllText($env:SUPERBAY_SCOOP_RESULT, $json, [Text.UTF8Encoding]::new($false))
exit $code
"#;
    let mut child = powershell(script)
        .env("SCOOP", root)
        .env("SUPERBAY_SCOOP_SCRIPT", script_path)
        .env("SUPERBAY_SCOOP_ARGUMENTS", arguments_path)
        .env("SUPERBAY_SCOOP_CONFIG", if config { "1" } else { "0" })
        .env(
            "SUPERBAY_SCOOP_FIELDS",
            serde_json::to_string(CONFIG_FIELDS)?,
        )
        .env("SUPERBAY_SCOOP_RESULT", &result_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x08000000)
        .spawn()
        .context("无法启动 Scoop PowerShell")?;
    let capture = Arc::new(Mutex::new(Capture::default()));
    let stdout = child.stdout.take().context("无法读取 Scoop 输出")?;
    let stderr = child.stderr.take().context("无法读取 Scoop 输出")?;
    let (out_capture, out_events) = (capture.clone(), events.clone());
    let out = std::thread::spawn(move || pump(stdout, out_capture, out_events, true));
    let (err_capture, err_events) = (capture.clone(), events.clone());
    let err = std::thread::spawn(move || pump(stderr, err_capture, err_events, false));
    let read_only = matches!(
        args.first().copied(),
        Some("status") | Some("search") | Some("bucket") | Some("config")
    );
    // 只读查询（状态/搜索/源列表）给短预算；安装/更新/卸载等可能下载大包，给长预算。
    // 超时即中止子进程，避免 Scoop 在网络或交互提示上无限挂起。
    let budget = if read_only { 120 } else { 1200 };
    let status = wait_with_timeout(&mut child, Duration::from_secs(budget))?;
    let _ = out.join();
    let _ = err.join();
    let details = capture
        .lock()
        .map(|capture| capture.text())
        .unwrap_or_default();
    let allow_empty = matches!(args, ["bucket", "list"]) && status.code() == Some(2)
        || matches!(args.first(), Some(&"search"))
            && status.code() == Some(1)
            && details.contains("No matches found.");
    if !status.success() && !allow_empty {
        bail!(
            "Scoop 命令失败（{}）{}",
            status.code().unwrap_or_default(),
            if config || args.first() == Some(&"config") {
                String::new()
            } else {
                format!("\n{details}")
            }
        );
    }
    let result = fs::read_to_string(&result_path).context("Scoop 未返回结构化结果")?;
    Ok((
        serde_json::from_str(&result).context("无法解析 Scoop 对象")?,
        details,
    ))
}

/// 等待子进程退出；超过预算仍未结束则强制中止并返回错误。
fn wait_with_timeout(child: &mut Child, budget: Duration) -> Result<ExitStatus> {
    let deadline = Instant::now() + budget;
    loop {
        if let Some(status) = child.try_wait().context("无法等待 Scoop PowerShell")? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Scoop 命令超时（{}s），已中止", budget.as_secs());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn pump<R: Read>(
    stream: R,
    capture: Arc<Mutex<Capture>>,
    events: Option<async_channel::Sender<Event>>,
    progress: bool,
) {
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        while matches!(buffer.last(), Some(b'\n' | b'\r')) {
            buffer.pop();
        }
        let line = strip_ansi(&String::from_utf8_lossy(&buffer));
        if progress && let Some(rest) = line.strip_prefix(PROGRESS_MARKER) {
            let mut parts = rest.split('\t');
            let index = parts
                .next()
                .and_then(|value| value.trim().parse::<usize>().ok());
            let failed = parts.next().is_none_or(|code| code.trim() != "0");
            if let Some(index) = index {
                if let Some(events) = &events {
                    let _ = events.try_send(Event::Progress { index, failed });
                }
                continue;
            }
        }
        if let Ok(mut capture) = capture.lock() {
            capture.push(line.clone());
        }
        if let Some(events) = &events {
            let _ = events.try_send(Event::Log(line));
        }
    }
}

fn strip_ansi(text: &str) -> String {
    if !text.contains('\u{1b}') {
        return text.to_owned();
    }
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(&next) = chars.peek() {
                    chars.next();
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
        } else {
            output.push(ch);
        }
    }
    output
}

pub const INSTALLER_URL: &str = "https://raw.githubusercontent.com/xrgzs/scoop/9dd148b0f55f419ddecc7b79107fa558dd385604/bin/install.ps1";

pub struct InstallOptions {
    pub path: PathBuf,
    pub global_path: String,
    pub cache_path: String,
    pub github_proxy: String,
    pub packages: Vec<String>,
    pub slim: bool,
}

pub fn validate_install(options: &InstallOptions) -> Result<()> {
    if !options.path.is_absolute()
        || [&options.global_path, &options.cache_path]
            .iter()
            .any(|path| !path.is_empty() && !Path::new(path).is_absolute())
    {
        bail!("请使用绝对安装路径");
    }
    if detect(None).is_some() || script(&options.path).is_file() {
        bail!("检测到已安装的 Scoop，请先连接现有安装");
    }
    if !options.github_proxy.is_empty() && !options.github_proxy.starts_with("https://") {
        bail!("GitHub 代理需要使用 HTTPS 地址");
    }
    if options.slim && !options.packages.is_empty() {
        bail!("精简安装时请留空附加软件包");
    }
    for package in &options.packages {
        Operation::Install.arguments(package)?;
    }
    Ok(())
}

pub fn install(options: &InstallOptions) -> Result<Output> {
    validate_install(options)?;
    let temp = tempfile::tempdir()?;
    let installer = temp.path().join("install.ps1");
    let bootstrap = r#"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$ProgressPreference = 'SilentlyContinue'
if ([Net.ServicePointManager]::SecurityProtocol -ne [Net.SecurityProtocolType]::SystemDefault) {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
}
Invoke-WebRequest -UseBasicParsing -Uri $env:SUPERBAY_SCOOP_URL -OutFile $env:SUPERBAY_SCOOP_INSTALLER -ErrorAction Stop
$opts = @{ ScoopDir = $env:SUPERBAY_SCOOP_DIR; Slim = ($env:SUPERBAY_SCOOP_SLIM -eq '1') }
if ($env:SUPERBAY_SCOOP_GLOBAL) { $opts.ScoopGlobalDir = $env:SUPERBAY_SCOOP_GLOBAL }
if ($env:SUPERBAY_SCOOP_CACHE) { $opts.ScoopCacheDir = $env:SUPERBAY_SCOOP_CACHE }
if ($env:SUPERBAY_SCOOP_PROXY) { $opts.GitHubProxy = $env:SUPERBAY_SCOOP_PROXY }
$installer = [scriptblock]::Create([IO.File]::ReadAllText($env:SUPERBAY_SCOOP_INSTALLER))
& $installer @opts
if ($env:SUPERBAY_SCOOP_PACKAGES -and (Test-Path -LiteralPath $env:SUPERBAY_SCOOP_SCRIPT)) {
    $failed = $false
    foreach ($package in ($env:SUPERBAY_SCOOP_PACKAGES -split ' ')) {
        $global:LASTEXITCODE = 0
        & $env:SUPERBAY_SCOOP_SCRIPT install $package
        if ($LASTEXITCODE -ne 0) { $failed = $true }
    }
    if ($failed) { exit 1 }
}
"#;
    let log = tempfile::tempfile()?;
    let status = powershell(bootstrap)
        .env("SUPERBAY_SCOOP_URL", INSTALLER_URL)
        .env("SUPERBAY_SCOOP_INSTALLER", installer)
        .env("SUPERBAY_SCOOP_SCRIPT", script(&options.path))
        .env("SUPERBAY_SCOOP_DIR", &options.path)
        .env("SUPERBAY_SCOOP_GLOBAL", &options.global_path)
        .env("SUPERBAY_SCOOP_CACHE", &options.cache_path)
        .env("SUPERBAY_SCOOP_PROXY", &options.github_proxy)
        .env("SUPERBAY_SCOOP_PACKAGES", options.packages.join(" "))
        .env("SUPERBAY_SCOOP_SLIM", if options.slim { "1" } else { "0" })
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .creation_flags(0x08000000)
        .status()
        .context("无法运行 xrgzs/scoop 安装脚本")?;
    Ok(Output {
        success: status.success() && script(&options.path).is_file(),
        text: tail(log)?,
    })
}

fn powershell(script: &str) -> Command {
    let mut command = Command::new("powershell.exe");
    // Windows PowerShell serializes redirected host streams when using -EncodedCommand.
    command.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        script,
    ]);
    command
}

fn tail(mut reader: fs::File) -> Result<String> {
    use std::io::{Seek, SeekFrom};
    let end = reader.seek(SeekFrom::End(0))?;
    let limit = 64 * 1024;
    reader.seek(SeekFrom::Start(end.saturating_sub(limit)))?;
    let mut bytes = Vec::new();
    reader.take(limit).read_to_end(&mut bytes)?;
    let output = String::from_utf8_lossy(&bytes);
    let text = if end > limit {
        format!("…\n{output}")
    } else {
        output.into_owned()
    };
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operations_use_explicit_package_arguments() {
        assert_eq!(
            Operation::Install.arguments("main/python@3.13.0").unwrap(),
            ["install", "main/python@3.13.0"]
        );
        assert_eq!(
            Operation::Reset.arguments("python@3.13.0").unwrap(),
            ["reset", "python@3.13.0"]
        );
        for bad in [
            "-g",
            "../python",
            "python;whoami",
            "python@-g",
            "a/b/c",
            "https://example.com",
        ] {
            assert!(Operation::Install.arguments(bad).is_err());
        }
        assert!(Operation::Uninstall.arguments("*").is_err());
    }

    #[test]
    fn windows_powershell_keeps_arguments_and_objects_separate() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let fake = script(root);
        fs::create_dir_all(fake.parent().unwrap()).unwrap();
        fs::write(fake, r#"
switch ($args[0]) {
    'status' {
        if ($args.Count -ne 2 -or $args[1] -ne '--local') { exit 7 }
        Write-Progress -Activity 'module preparation' -Status 'working'
        Write-Host 'progress message'
        Write-Output 'diagnostic message'
        [PSCustomObject]@{ Name='python'; 'Installed Version'='3.12'; 'Latest Version'='3.13'; 'Missing Dependencies'=@('a', 'b') }
    }
    'config' { [PSCustomObject]@{ url_replace=$false; 'aria2-options'=@('--quiet=true') } }
    'bucket' { exit 2 }
    'update' { if ($args[1] -eq 'bad') { exit 7 }; Write-Output 'done' }
    default { exit 7 }
}
"#).unwrap();
        let (rows, log) = status(root).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "python");
        assert_eq!(rows[0].latest, "3.13");
        assert!(rows[0].note.contains("a") && rows[0].note.contains("b"));
        assert!(log.contains("diagnostic message"));
        assert!(!log.contains("CLIXML"));
        assert!(!log.contains("module preparation"));
        assert!(buckets(root).unwrap().is_empty());
        let config = configured_values(root).unwrap();
        assert_eq!(config["url_replace"], false);
        assert_eq!(config["aria2-options"][0], "--quiet=true");
        let (rows, log) =
            execute_many(root, Operation::Update, &["bad".into(), "good".into()]).unwrap();
        assert!(rows[0].note.contains("失败"));
        assert_eq!(rows[1].note, "已完成");
        assert!(log.contains("done"));
    }

    #[test]
    fn classify_matches_a_shipped_launcher() {
        let root = tempfile::tempdir().unwrap();
        let pkg = root.path().join("python/3.13.0");
        fs::create_dir_all(&pkg).unwrap();
        fs::write(pkg.join("python.exe"), "").unwrap();
        assert_eq!(classify("python", None, &pkg), Env::Python);

        let jdk = root.path().join("zulu21-jdk/21.0.0/bin");
        fs::create_dir_all(&jdk).unwrap();
        fs::write(jdk.join("java.exe"), "").unwrap();
        assert_eq!(
            classify("zulu21-jdk", None, jdk.parent().unwrap()),
            Env::Java
        );
    }

    #[test]
    fn classify_matches_the_manifest_declared_bin() {
        let root = tempfile::tempdir().unwrap();
        let pkg = root.path().join("go/1.26.0");
        fs::create_dir_all(pkg.join("bin")).unwrap();
        let manifest = serde_json::json!({ "bin": ["bin/go.exe", "bin/gofmt.exe"] });
        assert_eq!(classify("go", Some(&manifest), &pkg), Env::Go);
    }

    #[test]
    fn classify_falls_back_to_an_exact_slug() {
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(classify("temurin", None, empty.path()), Env::Java);
        assert_eq!(classify("nodejs", None, empty.path()), Env::Node);
        assert_eq!(classify("mariadb", None, empty.path()), Env::Mariadb);
    }

    #[test]
    fn classify_never_matches_by_name_substring() {
        let empty = tempfile::tempdir().unwrap();
        // `vcredist2022` shares the substring "redis" but is a redistributable,
        // not the Redis server; it must stay in `Other`.
        assert_eq!(classify("vcredist2022", None, empty.path()), Env::Other);
        assert_eq!(classify("7zip", None, empty.path()), Env::Other);
        assert_eq!(
            classify("completionpredictor", None, empty.path()),
            Env::Other
        );
    }

    #[test]
    fn inventory_reads_manifests_and_runtime_families() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let scoop = script(root);
        fs::create_dir_all(scoop.parent().unwrap()).unwrap();
        fs::write(scoop, "").unwrap();
        let python = root.join("apps/python/3.13.0");
        fs::create_dir_all(&python).unwrap();
        fs::write(python.join("manifest.json"), "{}").unwrap();
        fs::write(python.join("install.json"), r#"{"bucket":"main"}"#).unwrap();
        fs::write(python.join("python.exe"), "").unwrap();
        let versions = inventory(root).unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].families, ["Python"]);
        assert_eq!(versions[0].env, Env::Python);
        assert_eq!(versions[0].bucket, "main");
    }

    #[test]
    fn manifest_index_ranks_exact_names_and_reads_descriptions() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        for (bucket, app, body) in [
            (
                "extras",
                "python-launcher",
                r#"{"version":"1.0","description":"Launch Python tools"}"#,
            ),
            (
                "main",
                "python",
                r#"{"version":"3.13","description":"A programming language"}"#,
            ),
            ("extras", "broken", "{\"version\":"),
        ] {
            let dir = root.join("buckets").join(bucket).join("bucket");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(format!("{app}.json")), body).unwrap();
        }
        let catalog = index::Index::build(root);
        assert_eq!(catalog.len(), 2);
        assert_eq!(catalog.buckets(), 2);

        let hits = catalog.search("python");
        assert_eq!(hits[0].name, "python");
        assert_eq!(hits[0].target(), "main/python");
        assert_eq!(hits[0].version, "3.13");
        assert_eq!(hits[1].name, "python-launcher");
        // 说明文字也参与匹配，但权重低于包名。
        assert!(
            catalog
                .search("programming")
                .iter()
                .any(|hit| hit.name == "python")
        );
        assert!(catalog.search("no-such-package").is_empty());
        assert!(catalog.search("  ").is_empty());
    }

    #[test]
    fn second_scan_reuses_every_manifest_and_detects_edits() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("buckets").join("main").join("bucket");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("git.json"), r#"{"version":"2.51"}"#).unwrap();

        let first = index::scan_manifests(root, &HashMap::new(), &HashMap::new());
        assert_eq!(first.manifests.len(), 1);
        assert!(!first.manifests[0].reused);

        let cached: HashMap<String, index::CachedManifest> = first
            .manifests
            .iter()
            .map(|manifest| {
                (
                    manifest.path.clone(),
                    (
                        manifest.size,
                        manifest.mtime,
                        manifest.name.clone(),
                        manifest.version.clone(),
                        manifest.bucket.clone(),
                        manifest.summary.clone(),
                    ),
                )
            })
            .collect();
        let second = index::scan_manifests(root, &cached, &HashMap::new());
        assert!(second.manifests[0].reused);

        // 改写清单后大小/时间变化，缓存必须失效，读到新版本号。
        fs::write(
            dir.join("git.json"),
            r#"{"version":"2.52","description":"新版"}"#,
        )
        .unwrap();
        let third = index::scan_manifests(root, &cached, &HashMap::new());
        assert!(!third.manifests[0].reused);
        assert_eq!(third.manifests[0].version, "2.52");
    }

    #[test]
    fn bucket_stamp_restores_whole_source_and_notices_new_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("buckets").join("main").join("bucket");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("git.json"), r#"{"version":"2.51"}"#).unwrap();
        fs::write(dir.join("7zip.json"), r#"{"version":"24.09"}"#).unwrap();

        let first = index::scan_manifests(root, &HashMap::new(), &HashMap::new());
        assert_eq!(first.manifests.len(), 2);
        assert_eq!(first.stamps.len(), 1);
        assert_eq!(first.stamps[0].2, 2);
        assert!(first.manifests.iter().all(|manifest| !manifest.reused));

        let cached: HashMap<String, index::CachedManifest> = first
            .manifests
            .iter()
            .map(|manifest| {
                (
                    manifest.path.clone(),
                    (
                        manifest.size,
                        manifest.mtime,
                        manifest.name.clone(),
                        manifest.version.clone(),
                        manifest.bucket.clone(),
                        manifest.summary.clone(),
                    ),
                )
            })
            .collect();
        let stamps: HashMap<String, index::CachedBucket> = first
            .stamps
            .iter()
            .map(|(path, stamp, rows)| (path.clone(), (*stamp, *rows, 0)))
            .collect();

        let second = index::scan_manifests(root, &cached, &stamps);
        assert_eq!(second.manifests.len(), 2);
        assert!(second.manifests.iter().all(|manifest| manifest.reused));
        assert_eq!(second.buckets, 1);

        // 新增清单会改动目录时间戳，整源缓存必须失效并看到新包。
        fs::write(dir.join("ripgrep.json"), r#"{"version":"14.1"}"#).unwrap();
        let third = index::scan_manifests(root, &cached, &stamps);
        assert_eq!(third.manifests.len(), 3);
        assert!(
            third
                .manifests
                .iter()
                .any(|manifest| manifest.name == "ripgrep" && !manifest.reused)
        );
    }
}
