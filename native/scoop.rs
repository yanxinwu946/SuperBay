use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{
    collections::{HashSet, VecDeque},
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
        out.push((
            Version {
                package: name.clone(),
                version: value,
                current,
                held: descriptor["hold"].as_bool().unwrap_or_default(),
                bucket: descriptor["bucket"].as_str().unwrap_or_default().into(),
                families,
                env,
            },
            installed_at,
        ));
    }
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
    Search,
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
            Self::Search => "搜索",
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
            Self::Search => {
                if value.trim().is_empty() || value.len() > 120 || value.starts_with('-') {
                    bail!("请输入有效的搜索关键词");
                }
                return Ok(vec!["search", value]);
            }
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

pub fn objects(root: &Path, operation: Operation, query: &str) -> Result<(Vec<ObjectRow>, String)> {
    let args = operation.arguments(query)?;
    let (value, details) = invoke_json(root, &args, false)?;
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
                latest: if operation == Operation::Status {
                    field("Latest Version")
                } else {
                    field("Version")
                }
                .to_owned(),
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
                "已完成"
            } else {
                "失败，查看命令输出"
            }
            .into();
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
    'search' {
        if ($args.Count -ne 2 -or $args[1] -ne 'python 3') { exit 7 }
        Write-Warning 'No matches found.'
        exit 1
    }
    'config' { [PSCustomObject]@{ url_replace=$false; 'aria2-options'=@('--quiet=true') } }
    'bucket' { exit 2 }
    'update' { if ($args[1] -eq 'bad') { exit 7 }; Write-Output 'done' }
    default { exit 7 }
}
"#).unwrap();
        let (rows, log) = objects(root, Operation::Status, "").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "python");
        assert_eq!(rows[0].latest, "3.13");
        assert!(rows[0].note.contains("a") && rows[0].note.contains("b"));
        assert!(log.contains("diagnostic message"));
        assert!(!log.contains("CLIXML"));
        assert!(!log.contains("module preparation"));
        assert!(
            objects(root, Operation::Search, "python 3")
                .unwrap()
                .0
                .is_empty()
        );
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
}
