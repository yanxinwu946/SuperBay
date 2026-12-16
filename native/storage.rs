use anyhow::{Context, Result, bail};
use rusqlite::{Connection, params};
use serde_yaml_ng::Value;
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};

use crate::catalog::Metadata;
use crate::scoop::{
    CachedSize, SizeRow,
    index::{CachedBucket, CachedManifest, Manifest},
};

/// 当前 Unix 秒：体积缓存用它判断「这条统计有多旧」。
fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowPlacement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl WindowPlacement {
    /// Reject corrupt or degenerate values so a broken config cannot strand the
    /// window off-screen or at a size the layout cannot render.
    pub fn sanitized(self) -> Option<Self> {
        if [self.x, self.y, self.width, self.height]
            .iter()
            .any(|value| !value.is_finite())
        {
            return None;
        }
        Some(Self {
            width: self.width.clamp(820., 8192.),
            height: self.height.clamp(530., 8192.),
            ..self
        })
    }
}

pub struct Settings {
    path: PathBuf,
    values: Value,
}

impl Settings {
    pub fn load() -> Result<Self> {
        let path = data_root()?.join("config").join("config.yaml");
        let values = match fs::read_to_string(&path) {
            Ok(text) => serde_yaml_ng::from_str(&text)
                .with_context(|| format!("无法读取设置 {}", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Value::Null,
            Err(error) => return Err(error.into()),
        };
        if !values.is_mapping() && !values.is_null() {
            bail!("设置文件应包含键值映射：{}", path.display());
        }
        Ok(Self { path, values })
    }

    pub fn database(&self) -> PathBuf {
        self.path.with_file_name("data.db")
    }

    pub fn window_placement(&self) -> Option<WindowPlacement> {
        let window = &self.values["window"];
        let number = |key: &str| {
            let value = &window[key];
            value
                .as_f64()
                .or_else(|| value.as_i64().map(|value| value as f64))
                .map(|value| value as f32)
        };
        WindowPlacement {
            x: number("x")?,
            y: number("y")?,
            width: number("width").or_else(|| number("w"))?,
            height: number("height").or_else(|| number("h"))?,
            maximized: window["maximized"].as_bool().unwrap_or(false),
        }
        .sanitized()
    }

    pub fn set_window_placement(&mut self, placement: WindowPlacement) -> Result<()> {
        let Some(placement) = placement.sanitized() else {
            bail!("窗口位置无效");
        };
        let mut window = serde_yaml_ng::Mapping::new();
        for (key, value) in [
            ("x", placement.x),
            ("y", placement.y),
            ("width", placement.width),
            ("height", placement.height),
        ] {
            window.insert(key.into(), Value::from(value.round() as i64));
        }
        window.insert("maximized".into(), Value::Bool(placement.maximized));
        let mut next = self.values.clone();
        next["window"] = Value::Mapping(window);
        self.save(next)
    }

    pub fn backend_logs(&self) -> PathBuf {
        self.path.with_file_name("backend-logs")
    }

    pub fn set_scoop_root(&mut self, root: &Path) -> Result<()> {
        self.set("scoop_root", root.to_string_lossy().as_ref())
    }

    pub fn workspace(&self) -> Option<PathBuf> {
        if let Some(path) = self.values["workspace_root"]
            .as_str()
            .filter(|value| !value.is_empty())
        {
            return Some(PathBuf::from(path));
        }
        let home = PathBuf::from(env::var_os("USERPROFILE")?);
        std::iter::once(home.join("Tools"))
            .chain(['C', 'D', 'E', 'F'].into_iter().flat_map(|drive| {
                [
                    PathBuf::from(format!("{drive}:\\Tools")),
                    PathBuf::from(format!("{drive}:\\Toolbox")),
                ]
            }))
            .chain([home.join("Desktop")])
            .find(|path| path.is_dir())
    }

    pub fn presets(&self) -> Vec<(String, PathBuf)> {
        self.values["workspace_presets"]
            .as_sequence()
            .into_iter()
            .flatten()
            .filter_map(|record| {
                let path = PathBuf::from(record["path"].as_str().filter(|path| !path.is_empty())?);
                let name = record["name"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| crate::catalog::file_name(&path));
                Some((name, path))
            })
            .collect()
    }

    pub fn scan_depth(&self) -> usize {
        self.values["scan_depth"]
            .as_i64()
            .or_else(|| self.values["scan_depth"].as_str()?.parse().ok())
            .unwrap_or(2)
            .clamp(1, 16) as usize
    }

    pub fn theme(&self) -> &str {
        self.values["theme"].as_str().unwrap_or("system")
    }

    pub fn terminal(&self) -> (&str, &str) {
        (
            self.values["terminal"].as_str().unwrap_or_default(),
            self.values["terminal_args"].as_str().unwrap_or_default(),
        )
    }

    /// 打开终端时默认使用的交互式 Shell（`cmd` / `powershell`）。
    pub fn terminal_shell(&self) -> &str {
        self.values["terminal_shell"]
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap_or("cmd")
    }

    pub fn set_terminal_shell(&mut self, shell: &str) -> Result<()> {
        self.set("terminal_shell", shell)
    }

    pub fn scoop_root(&self) -> Option<&str> {
        self.values["scoop_root"]
            .as_str()
            .filter(|value| !value.is_empty())
    }

    pub fn set_workspace(&mut self, root: &Path) -> Result<()> {
        self.set("workspace_root", root.to_string_lossy().as_ref())
    }

    pub fn add_workspace(&mut self, root: &Path) -> Result<()> {
        let key = path_key(&root.to_string_lossy());
        let mut presets = self.presets();
        if !presets
            .iter()
            .any(|(_, existing)| path_key(&existing.to_string_lossy()) == key)
        {
            presets.push((crate::catalog::file_name(root), root.into()));
        }
        let mut next = self.values.clone();
        next["workspace_root"] = root.to_string_lossy().as_ref().into();
        next["workspace_presets"] = preset_values(&presets);
        self.save(next)
    }

    pub fn named_only(&self) -> bool {
        self.values["named_directories_only"]
            .as_bool()
            .unwrap_or_default()
    }

    pub fn set_named_only(&mut self, enabled: bool) -> Result<()> {
        let mut next = self.values.clone();
        next["named_directories_only"] = Value::Bool(enabled);
        self.save(next)
    }

    pub fn hide_empty_categories(&self) -> bool {
        self.values["hide_empty_categories"]
            .as_bool()
            .unwrap_or(false)
    }

    pub fn set_hide_empty_categories(&mut self, enabled: bool) -> Result<()> {
        let mut next = self.values.clone();
        next["hide_empty_categories"] = Value::Bool(enabled);
        self.save(next)
    }

    pub fn close_action(&self) -> &str {
        self.values["close_action"].as_str().unwrap_or("ask")
    }

    pub fn set_close_action(&mut self, action: &str) -> Result<()> {
        self.set("close_action", action)
    }

    pub fn start_minimized(&self) -> bool {
        self.values["start_minimized"].as_bool().unwrap_or(false)
    }

    pub fn set_start_minimized(&mut self, enabled: bool) -> Result<()> {
        self.set_flag("start_minimized", enabled)
    }

    pub fn hotkey(&self) -> &str {
        self.values["tray_hotkey"]
            .as_str()
            .unwrap_or(crate::hotkey::DEFAULT)
    }

    pub fn set_hotkey(&mut self, hotkey: &str) -> Result<()> {
        self.set("tray_hotkey", hotkey)
    }

    pub fn tray_hint_shown(&self) -> bool {
        self.values["tray_hint_shown"].as_bool().unwrap_or(false)
    }

    pub fn set_tray_hint_shown(&mut self, shown: bool) -> Result<()> {
        self.set_flag("tray_hint_shown", shown)
    }

    pub fn guide_seen(&self) -> bool {
        self.values["guide_seen"].as_bool().unwrap_or(false)
    }

    pub fn set_guide_seen(&mut self, seen: bool) -> Result<()> {
        self.set_flag("guide_seen", seen)
    }

    pub fn set_theme(&mut self, theme: &str) -> Result<()> {
        self.set("theme", theme)
    }

    /// 自动检查更新默认开启；关闭后只有手动点「检查更新」才访问网络。
    pub fn auto_update(&self) -> bool {
        self.values["auto_update"].as_bool().unwrap_or(true)
    }

    pub fn set_auto_update(&mut self, enabled: bool) -> Result<()> {
        self.set_flag("auto_update", enabled)
    }

    pub fn result_sort(&self) -> &str {
        self.values["result_sort"].as_str().unwrap_or_default()
    }

    pub fn dense_results(&self) -> bool {
        self.values["result_density"].as_str() == Some("compact")
    }

    pub fn grid_results(&self) -> bool {
        self.values["view"].as_str() == Some("grid")
    }

    pub fn set_grid_results(&mut self, grid: bool) -> Result<()> {
        self.set("view", if grid { "grid" } else { "list" })
    }

    pub fn set_result_layout(&mut self, sort: &str, compact: bool) -> Result<()> {
        self.update(&[
            ("result_sort", sort),
            (
                "result_density",
                if compact { "compact" } else { "comfortable" },
            ),
        ])
    }

    pub fn set_terminal(&mut self, terminal: &str, arguments: &str) -> Result<()> {
        self.update(&[("terminal", terminal), ("terminal_args", arguments)])
    }

    pub fn set_presets(&mut self, presets: &[(String, PathBuf)]) -> Result<()> {
        let mut next = self.values.clone();
        next["workspace_presets"] = preset_values(presets);
        self.save(next)
    }

    /// 用户收藏置顶的软件包名列表（跨会话持久化）。
    pub fn favorite_packages(&self) -> Vec<String> {
        self.values["favorites"]
            .as_sequence()
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn set_favorite_packages(&mut self, packages: &[String]) -> Result<()> {
        let mut next = self.values.clone();
        next["favorites"] = Value::Sequence(
            packages
                .iter()
                .map(|package| Value::String(package.clone()))
                .collect(),
        );
        self.save(next)
    }

    fn set(&mut self, key: &str, value: &str) -> Result<()> {
        self.update(&[(key, value)])
    }

    fn set_flag(&mut self, key: &str, value: bool) -> Result<()> {
        let mut next = self.values.clone();
        next[key] = Value::Bool(value);
        self.save(next)
    }

    fn update(&mut self, pairs: &[(&str, &str)]) -> Result<()> {
        let mut next = self.values.clone();
        for &(key, value) in pairs {
            next[key] = Value::String(value.to_owned());
        }
        self.save(next)
    }

    fn save(&mut self, next: Value) -> Result<()> {
        atomic_write(&self.path, serde_yaml_ng::to_string(&next)?.as_bytes())?;
        self.values = next;
        Ok(())
    }
}

fn preset_values(presets: &[(String, PathBuf)]) -> Value {
    Value::Sequence(
        presets
            .iter()
            .map(|(name, path)| {
                let mut record = serde_yaml_ng::Mapping::new();
                record.insert("name".into(), name.as_str().into());
                record.insert("path".into(), path.to_string_lossy().as_ref().into());
                Value::Mapping(record)
            })
            .collect(),
    )
}

pub(crate) fn data_root() -> Result<PathBuf> {
    if let Some(path) = env::var_os("SUPERBAY_DATA_DIR") {
        return Ok(std::path::absolute(path)?);
    }
    let base = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .context("无法定位 Windows 本地应用数据目录")?;
    Ok(base.join("SuperBay"))
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("文件缺少父目录")?;
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    // 杀软与索引器会短暂持有刚写好的临时文件，改名偶发被拒；退让几次再放弃。
    let mut attempt = 0;
    let mut temporary = temporary;
    loop {
        match temporary.persist(path) {
            Ok(_) => return Ok(()),
            Err(error) if attempt < 8 => {
                attempt += 1;
                temporary = error.file;
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(error.error.into()),
        }
    }
}

/// A process-wide pool keeps one SQLite connection per database file.
///
/// The app opens the database on pin, recent-history and launch-recording
/// paths; re-opening it every time also re-ran the migration probe. Sharing
/// the connection removes that repeated work and keeps writes serialized.
static SHARED_STORES: OnceLock<Mutex<HashMap<String, Store>>> = OnceLock::new();

#[derive(Clone)]
pub struct Store {
    connection: Arc<Mutex<Connection>>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::connect(path).map(|connection| Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    /// Return the shared connection for `path`, opening it once on first use.
    pub fn shared(path: &Path) -> Result<Self> {
        let key = path_key(&path.to_string_lossy());
        let stores = SHARED_STORES.get_or_init(|| Mutex::new(HashMap::new()));
        let mut stores = stores
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(store) = stores.get(&key) {
            return Ok(store.clone());
        }
        let store = Self::open(path)?;
        stores.insert(key, store.clone());
        Ok(store)
    }

    fn connect(path: &Path) -> Result<Connection> {
        fs::create_dir_all(path.parent().context("数据库缺少父目录")?)?;
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(3))?;
        // WAL avoids blocking readers while a launch record is written, and
        // NORMAL keeps those small UI writes from forcing an fsync each time.
        connection.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version != SCHEMA_VERSION {
            Self::rebuild(&mut connection)?;
        }
        Ok(connection)
    }

    /// 只支持当前结构。版本不一致就清空重建，不做旧数据迁移。
    fn rebuild(connection: &mut Connection) -> Result<()> {
        let transaction =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        transaction.execute_batch(DROP_SCHEMA)?;
        transaction.execute_batch(SCHEMA)?;
        transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        transaction.commit()?;
        Ok(())
    }

    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 读取一个命名空间下的缓存块。表里的数据都可丢弃，调用方必须能接受 `None`。
    pub fn cache_get(&self, namespace: &str, key: &str) -> Result<Option<Vec<u8>>> {
        let connection = self.connection();
        let mut statement =
            connection.prepare_cached("SELECT value FROM cache WHERE namespace=?1 AND key=?2")?;
        let mut rows = statement.query(params![namespace, key])?;
        match rows.next()? {
            Some(row) => Ok(Some(row.get(0)?)),
            None => Ok(None),
        }
    }

    /// 写入缓存块。单条上限由调用方控制，这里只做存储。
    pub fn cache_put(&self, namespace: &str, key: &str, value: &[u8]) -> Result<()> {
        self.connection().execute(
            "INSERT INTO cache(namespace,key,value,updated_at) VALUES(?1,?2,?3,?4)
             ON CONFLICT(namespace,key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
            params![namespace, key, value, unix_seconds()],
        )?;
        Ok(())
    }

    pub fn cache_remove(&self, namespace: &str, key: &str) -> Result<()> {
        self.connection().execute(
            "DELETE FROM cache WHERE namespace=?1 AND key=?2",
            params![namespace, key],
        )?;
        Ok(())
    }

    pub fn metadata(&self) -> Result<HashMap<String, Metadata>> {
        let connection = self.connection();
        let mut statement = connection.prepare(
            "WITH paths AS (SELECT path FROM meta UNION SELECT path FROM stats)
             SELECT paths.path, COALESCE(pinned,0), COALESCE(tags,''), aliases, command,
                    COALESCE(shell_type,'cmd'), COALESCE(last_args,''), COALESCE(admin,0),
                    COALESCE(runs,0), COALESCE(last_run,''), COALESCE(recent_hidden,0), runtime_profile,
                    launch_plans, chosen_entry, COALESCE(terminal_shell,'')
             FROM paths LEFT JOIN meta USING(path) LEFT JOIN stats USING(path)",
        )?;
        let rows = statement.query_map([], |row| {
            let path: String = row.get(0)?;
            let aliases: Option<String> = row.get(3)?;
            let runtime: Option<String> = row.get(11)?;
            let plans: Option<String> = row.get(12)?;
            let chosen: Option<String> = row.get(13)?;
            Ok((
                path_key(&path),
                Metadata {
                    stored_path: Some(path.into()),
                    pinned: row.get(1)?,
                    tags: row.get(2)?,
                    aliases: aliases
                        .and_then(|value| serde_json::from_str(&value).ok())
                        .unwrap_or_default(),
                    command: row.get(4)?,
                    shell: row.get(5)?,
                    last_args: row.get(6)?,
                    admin: row.get(7)?,
                    runs: row.get(8)?,
                    last_run: row.get(9)?,
                    recent_hidden: row.get(10)?,
                    runtime: runtime
                        .and_then(|value| serde_json::from_str(&value).ok())
                        .unwrap_or_default(),
                    plans: plans
                        .and_then(|value| serde_json::from_str(&value).ok())
                        .unwrap_or_default(),
                    chosen_entry: chosen.filter(|value| !value.is_empty()).map(PathBuf::from),
                    terminal_shell: row.get(14)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn pin(&self, path: &Path, pinned: bool) -> Result<()> {
        self.connection().execute(
            "INSERT INTO meta(path,pinned) VALUES(?1,?2)
            ON CONFLICT(path) DO UPDATE SET pinned=excluded.pinned",
            params![path.to_string_lossy(), pinned],
        )?;
        Ok(())
    }

    pub fn pin_many(&self, paths: &[PathBuf], pinned: bool) -> Result<()> {
        let mut connection = self.connection();
        let transaction = connection.transaction()?;
        {
            let mut statement = transaction.prepare_cached(
                "INSERT INTO meta(path,pinned) VALUES(?1,?2)
                ON CONFLICT(path) DO UPDATE SET pinned=excluded.pinned",
            )?;
            for path in paths {
                statement.execute(params![path.to_string_lossy(), pinned])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn edit(
        &self,
        path: &Path,
        tags: &str,
        aliases: &[String],
        command: &str,
        shell: &str,
        admin: bool,
    ) -> Result<()> {
        self.connection().execute(
            "INSERT INTO meta(path,tags,aliases,command,shell_type,admin) VALUES(?1,?2,?3,NULLIF(?4,''),?5,?6)
             ON CONFLICT(path) DO UPDATE SET tags=excluded.tags, aliases=excluded.aliases,
             command=excluded.command, shell_type=excluded.shell_type, admin=excluded.admin",
            params![path.to_string_lossy(), tags, serde_json::to_string(aliases)?, command, shell, admin],
        )?;
        Ok(())
    }

    /// 全部清单缓存行，按清单绝对路径索引。
    pub fn scoop_manifests(&self) -> Result<HashMap<String, CachedManifest>> {
        let connection = self.connection();
        let mut statement = connection
            .prepare("SELECT path,size,mtime,name,version,bucket,summary FROM scoop_manifest")?;
        let rows = statement.query_map([], |row| {
            let size: i64 = row.get(1)?;
            Ok((
                row.get::<_, String>(0)?,
                (
                    size.max(0) as u64,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ),
            ))
        })?;
        let mut cached = HashMap::new();
        for row in rows {
            let (path, entry) = row?;
            cached.insert(path, entry);
        }
        Ok(cached)
    }

    /// 整表替换清单缓存：只在本次扫描出现未命中时才调用，没变化就不写库。
    pub fn replace_scoop_manifests(&self, manifests: &[Manifest]) -> Result<()> {
        let mut connection = self.connection();
        let transaction = connection.transaction()?;
        transaction.execute("DELETE FROM scoop_manifest", [])?;
        {
            let mut statement = transaction.prepare(
                "INSERT OR REPLACE INTO scoop_manifest(path,size,mtime,name,version,bucket,summary)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
            )?;
            for manifest in manifests {
                statement.execute(params![
                    manifest.path,
                    manifest.size as i64,
                    manifest.mtime,
                    manifest.name,
                    manifest.version,
                    manifest.bucket,
                    manifest.summary,
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// 全部体积缓存行，按版本目录绝对路径索引。
    pub fn scoop_sizes(&self) -> Result<HashMap<String, CachedSize>> {
        let connection = self.connection();
        let mut statement =
            connection.prepare("SELECT path,stamp,bytes,measured_at FROM scoop_size")?;
        let rows = statement.query_map([], |row| {
            let bytes: i64 = row.get(2)?;
            Ok((
                row.get::<_, String>(0)?,
                (row.get(1)?, bytes.max(0) as u64, row.get(3)?),
            ))
        })?;
        let mut cached = HashMap::new();
        for row in rows {
            let (path, entry) = row?;
            cached.insert(path, entry);
        }
        Ok(cached)
    }

    /// 整表替换体积缓存：行数等于已安装版本数，写一次不过几十行。
    pub fn replace_scoop_sizes(&self, rows: &[SizeRow]) -> Result<()> {
        let mut connection = self.connection();
        let transaction = connection.transaction()?;
        transaction.execute("DELETE FROM scoop_size", [])?;
        {
            let mut statement = transaction.prepare(
                "INSERT OR REPLACE INTO scoop_size(path,stamp,bytes,measured_at)
                 VALUES(?1,?2,?3,?4)",
            )?;
            let measured_at = unix_seconds();
            for row in rows {
                statement.execute(params![row.path, row.stamp, row.bytes as i64, measured_at])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// 全部来源目录指纹，按 `buckets/<名字>/bucket` 目录路径索引。
    pub fn scoop_buckets(&self) -> Result<HashMap<String, CachedBucket>> {
        let connection = self.connection();
        let mut statement =
            connection.prepare("SELECT path,stamp,rows,measured_at FROM scoop_bucket")?;
        let rows = statement.query_map([], |row| {
            let count: i64 = row.get(2)?;
            Ok((
                row.get::<_, String>(0)?,
                (row.get(1)?, count.max(0) as usize, row.get(3)?),
            ))
        })?;
        let mut cached = HashMap::new();
        for row in rows {
            let (path, entry) = row?;
            cached.insert(path, entry);
        }
        Ok(cached)
    }

    /// 整表替换来源指纹：最多七八行，全量重扫时顺手刷新。
    pub fn replace_scoop_buckets(&self, stamps: &[(String, i64, usize)]) -> Result<()> {
        let mut connection = self.connection();
        let transaction = connection.transaction()?;
        transaction.execute("DELETE FROM scoop_bucket", [])?;
        {
            let mut statement = transaction.prepare(
                "INSERT OR REPLACE INTO scoop_bucket(path,stamp,rows,measured_at)
                 VALUES(?1,?2,?3,?4)",
            )?;
            let measured_at = unix_seconds();
            for (path, stamp, rows) in stamps {
                statement.execute(params![path, stamp, *rows as i64, measured_at])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn record_run(&self, path: &Path, args: Option<&str>) -> Result<String> {
        let mut connection = self.connection();
        let transaction = connection.transaction()?;
        let time = transaction.query_row(
            "INSERT INTO stats(path,runs,last_run) VALUES(?1,1,datetime('now','localtime'))
             ON CONFLICT(path) DO UPDATE SET runs=runs+1,last_run=excluded.last_run,recent_hidden=0
             RETURNING last_run",
            [path.to_string_lossy()],
            |row| row.get(0),
        )?;
        if let Some(args) = args {
            transaction.execute(
                "INSERT INTO meta(path,last_args) VALUES(?1,?2)
                ON CONFLICT(path) DO UPDATE SET last_args=excluded.last_args",
                params![path.to_string_lossy(), args],
            )?;
        }
        transaction.commit()?;
        Ok(time)
    }

    pub fn hide_recent(&self, paths: &[PathBuf]) -> Result<usize> {
        if paths.is_empty() {
            return Ok(0);
        }
        let mut connection = self.connection();
        let transaction = connection.transaction()?;
        let mut hidden = 0;
        {
            let mut statement = transaction.prepare_cached(
                "UPDATE stats SET recent_hidden=1
                 WHERE path=?1 AND recent_hidden=0 AND last_run IS NOT NULL AND last_run <> ''",
            )?;
            for path in paths {
                hidden += statement.execute([path.to_string_lossy()])?;
            }
        }
        transaction.commit()?;
        Ok(hidden)
    }

    pub fn clear_recent(&self) -> Result<usize> {
        Ok(self.connection().execute(
            "UPDATE stats SET recent_hidden=1
             WHERE recent_hidden=0 AND last_run IS NOT NULL AND last_run <> ''",
            [],
        )?)
    }

    pub fn orphan_candidates(&self, roots: &[PathBuf]) -> Result<Vec<PathBuf>> {
        Self::orphan_candidates_from(&self.connection(), roots)
    }

    fn orphan_candidates_from(connection: &Connection, roots: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let mut paths = HashSet::new();
        {
            let mut statement =
                connection.prepare("SELECT path FROM meta UNION SELECT path FROM stats")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            for path in rows {
                paths.insert(PathBuf::from(path?));
            }
        }
        let roots: Vec<(String, bool)> = roots
            .iter()
            .map(|root| {
                let key = path_key(&root.to_string_lossy());
                (key.trim_end_matches('\\').to_owned(), root.exists())
            })
            .collect();
        Ok(paths
            .into_iter()
            .filter(|path| {
                if path.exists() {
                    return false;
                }
                let key = path_key(&path.to_string_lossy());
                roots.iter().any(|(root, exists)| {
                    *exists
                        && (key == *root
                            || key
                                .strip_prefix(root.as_str())
                                .is_some_and(|rest| rest.starts_with('\\')))
                })
            })
            .collect())
    }

    pub fn prune_orphans(&self, roots: &[PathBuf]) -> Result<usize> {
        let paths = self.orphan_candidates(roots)?;
        if paths.is_empty() {
            return Ok(0);
        }
        let mut connection = self.connection();
        let transaction = connection.transaction()?;
        {
            let mut meta = transaction.prepare_cached("DELETE FROM meta WHERE path=?1")?;
            let mut stats = transaction.prepare_cached("DELETE FROM stats WHERE path=?1")?;
            for path in &paths {
                meta.execute([path.to_string_lossy()])?;
                stats.execute([path.to_string_lossy()])?;
            }
        }
        transaction.commit()?;
        Ok(paths.len())
    }

    pub fn set_chosen_entry(&self, path: &Path, chosen: Option<&Path>) -> Result<()> {
        self.connection().execute(
            "INSERT INTO meta(path,chosen_entry) VALUES(?1,?2)
             ON CONFLICT(path) DO UPDATE SET chosen_entry=excluded.chosen_entry",
            params![
                path.to_string_lossy(),
                chosen.map(|chosen| chosen.to_string_lossy().into_owned())
            ],
        )?;
        Ok(())
    }

    /// 条目级终端偏好：`""` 表示跟随设置，`cmd` / `powershell` 表示固定 Shell。
    pub fn set_terminal_shell(&self, path: &Path, shell: &str) -> Result<()> {
        self.connection().execute(
            "INSERT INTO meta(path,terminal_shell) VALUES(?1,NULLIF(?2,''))
             ON CONFLICT(path) DO UPDATE SET terminal_shell=excluded.terminal_shell",
            params![path.to_string_lossy(), shell],
        )?;
        Ok(())
    }

    pub fn save_launch_field(&self, path: &Path, key: LaunchField, json: String) -> Result<()> {
        let sql = match key {
            LaunchField::Plans => {
                "INSERT INTO meta(path,launch_plans) VALUES(?1,?2)
                ON CONFLICT(path) DO UPDATE SET launch_plans=excluded.launch_plans"
            }
            LaunchField::Runtime => {
                "INSERT INTO meta(path,runtime_profile) VALUES(?1,?2)
                ON CONFLICT(path) DO UPDATE SET runtime_profile=excluded.runtime_profile"
            }
        };
        self.connection()
            .execute(sql, params![path.to_string_lossy(), json])?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub enum LaunchField {
    Plans,
    Runtime,
}

pub fn path_key(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

/// 结构版本。只维护当前一版；版本不一致时整库重建，不做迁移。
const SCHEMA_VERSION: i64 = 2;

/// 全部表结构。缓存表都可随时丢弃，删了只影响下次扫描速度。
const SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS meta(
    path TEXT PRIMARY KEY,
    pinned INTEGER DEFAULT 0,
    tags TEXT DEFAULT '',
    command TEXT,
    shell_type TEXT,
    last_args TEXT,
    admin INTEGER DEFAULT 0,
    runtime_profile TEXT DEFAULT '{}',
    aliases TEXT DEFAULT '[]',
    launch_plans TEXT DEFAULT '[]',
    chosen_entry TEXT,
    terminal_shell TEXT);
CREATE TABLE IF NOT EXISTS stats(
    path TEXT PRIMARY KEY,
    runs INTEGER DEFAULT 0,
    last_run TEXT,
    recent_hidden INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS scoop_manifest(
    path TEXT PRIMARY KEY,
    size INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    name TEXT NOT NULL,
    version TEXT NOT NULL,
    bucket TEXT NOT NULL,
    summary TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS scoop_size(
    path TEXT PRIMARY KEY,
    stamp INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    measured_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS scoop_bucket(
    path TEXT PRIMARY KEY,
    stamp INTEGER NOT NULL,
    rows INTEGER NOT NULL,
    measured_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS cache(
    namespace TEXT NOT NULL,
    key TEXT NOT NULL,
    value BLOB NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY(namespace, key));";

/// 版本不一致时先清空，再从 `SCHEMA` 建唯一一版结构。
const DROP_SCHEMA: &str = "\
DROP TABLE IF EXISTS meta;
DROP TABLE IF EXISTS stats;
DROP TABLE IF EXISTS scoop_manifest;
DROP TABLE IF EXISTS scoop_size;
DROP TABLE IF EXISTS scoop_bucket;
DROP TABLE IF EXISTS cache;";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_workspaces_persists_and_deduplicates_paths() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config.yaml");
        let mut settings = Settings {
            path: config.clone(),
            values: Value::Null,
        };
        let first = temp.path().join("Tools");
        let second = temp.path().join("Other");
        settings.add_workspace(&first).unwrap();
        settings.add_workspace(&second).unwrap();
        settings.add_workspace(&temp.path().join("tools")).unwrap();
        settings.set_named_only(true).unwrap();
        let restored = Settings {
            path: config.clone(),
            values: serde_yaml_ng::from_str(&fs::read_to_string(config).unwrap()).unwrap(),
        };
        assert_eq!(
            restored.presets(),
            [("Tools".into(), first), ("Other".into(), second)]
        );
        assert_eq!(
            restored.workspace().as_deref(),
            Some(temp.path().join("tools").as_path())
        );
        assert!(restored.named_only());
    }

    #[test]
    fn recent_entries_can_be_hidden_and_return_after_running() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(&temp.path().join("data.db")).unwrap();
        let tool = Path::new(r"D:\Tools\fscan");
        store.record_run(tool, None).unwrap();
        assert_eq!(store.hide_recent(&[tool.to_path_buf()]).unwrap(), 1);
        let key = path_key(&tool.to_string_lossy());
        assert!(
            store.metadata().unwrap()[&key].recent_hidden,
            "hidden entry should be marked in the database"
        );
        store.record_run(tool, None).unwrap();
        assert!(!store.metadata().unwrap()[&key].recent_hidden);
        store.record_run(tool, None).unwrap();
        assert_eq!(store.clear_recent().unwrap(), 1);
        assert!(store.metadata().unwrap()[&key].recent_hidden);
    }

    #[test]
    fn orphan_cleanup_only_removes_missing_paths_under_existing_roots() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("workspace");
        let existing = root.join("tool");
        fs::create_dir_all(&existing).unwrap();
        let missing = root.join("gone");
        let absent_root = temp.path().join("offline");
        let offline_tool = absent_root.join("tool");
        let store = Store::open(&temp.path().join("data.db")).unwrap();
        for path in [&existing, &missing, &offline_tool] {
            store.pin(path, true).unwrap();
            store.record_run(path, None).unwrap();
        }
        let candidates = store
            .orphan_candidates(std::slice::from_ref(&root))
            .unwrap();
        assert_eq!(candidates, std::slice::from_ref(&missing));
        assert_eq!(
            store
                .orphan_candidates(&[root.clone(), absent_root])
                .unwrap(),
            std::slice::from_ref(&missing)
        );
        assert_eq!(store.prune_orphans(&[root]).unwrap(), 1);
        let metadata = store.metadata().unwrap();
        assert!(metadata.contains_key(&path_key(&existing.to_string_lossy())));
        assert!(!metadata.contains_key(&path_key(&missing.to_string_lossy())));
        assert!(metadata.contains_key(&path_key(&offline_tool.to_string_lossy())));
    }

    #[test]
    fn version_mismatch_rebuilds_the_single_current_schema() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("data.db");
        {
            // 模拟旧版结构：缺列、版本号不同。
            let old = Connection::open(&path).unwrap();
            old.execute_batch(
                "CREATE TABLE meta(path TEXT PRIMARY KEY,pinned INTEGER DEFAULT 0,hidden INTEGER);
                 CREATE TABLE stats(path TEXT PRIMARY KEY,runs INTEGER DEFAULT 0,last_run TEXT);
                 INSERT INTO meta(path,pinned) VALUES('d:\\tools\\fscan',1);
                 INSERT INTO stats(path,runs,last_run) VALUES('d:\\tools\\fscan',3,'2026-01-02 03:04:05');",
            )
            .unwrap();
            old.pragma_update(None, "user_version", 9).unwrap();
        }

        let store = Store::open(&path).unwrap();
        let version: i64 = store
            .connection()
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);

        // 旧数据不迁移：重建后表是空的，但新结构可正常读写。
        assert!(store.metadata().unwrap().is_empty(), "旧数据应随重建清空");
        store
            .record_run(Path::new(r"D:\Tools\runner.exe"), Some("--help"))
            .unwrap();
        assert!(
            store
                .metadata()
                .unwrap()
                .contains_key(&path_key(r"D:\Tools\runner.exe"))
        );

        // 缓存表随同一版结构一起建好。
        store.cache_put("catalog", "root", b"ok").unwrap();
        assert_eq!(
            store.cache_get("catalog", "root").unwrap().as_deref(),
            Some(&b"ok"[..])
        );
    }

    #[test]
    fn cache_blocks_round_trip_and_replace_existing_keys() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(&temp.path().join("data.db")).unwrap();
        assert!(store.cache_get("catalog", "root").unwrap().is_none());
        store.cache_put("catalog", "root", b"one").unwrap();
        store.cache_put("catalog", "root", b"two").unwrap();
        assert_eq!(
            store.cache_get("catalog", "root").unwrap().as_deref(),
            Some(&b"two"[..])
        );
        store.cache_put("other", "root", b"three").unwrap();
        assert_eq!(
            store.cache_get("other", "root").unwrap().as_deref(),
            Some(&b"three"[..])
        );
        store.cache_remove("catalog", "root").unwrap();
        assert!(store.cache_get("catalog", "root").unwrap().is_none());
        assert!(store.cache_get("other", "root").unwrap().is_some());
    }

    #[test]
    fn scoop_caches_round_trip_and_replace_stale_rows() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(&temp.path().join("data.db")).unwrap();

        let manifest = Manifest {
            path: r"D:\scoop\buckets\main\bucket\git.json".into(),
            size: 128,
            mtime: 1_700_000_000_000,
            name: "git".into(),
            version: "2.51".into(),
            bucket: "main".into(),
            summary: "分布式版本控制".into(),
            reused: false,
        };
        store
            .replace_scoop_manifests(std::slice::from_ref(&manifest))
            .unwrap();
        let cached = store.scoop_manifests().unwrap();
        let entry = cached.get(&manifest.path).unwrap();
        assert_eq!(entry.0, 128);
        assert_eq!(entry.1, 1_700_000_000_000);
        assert_eq!(entry.3, "2.51");
        assert_eq!(entry.4, "main");

        let row = SizeRow {
            package: "git".into(),
            version: "2.51".into(),
            path: r"D:\scoop\apps\git\2.51".into(),
            stamp: 42,
            bytes: 4096,
            reused: false,
        };
        store
            .replace_scoop_sizes(std::slice::from_ref(&row))
            .unwrap();
        let sizes = store.scoop_sizes().unwrap();
        let (stamp, bytes, measured_at) = sizes.get(&row.path).unwrap();
        assert_eq!(*stamp, 42);
        assert_eq!(*bytes, 4096);
        assert!(*measured_at > 0);

        // 整表替换：旧行必须消失，不能留下悬空缓存。
        store.replace_scoop_sizes(&[]).unwrap();
        assert!(store.scoop_sizes().unwrap().is_empty());
    }

    #[test]
    fn chosen_entry_round_trips_through_the_database() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(&temp.path().join("data.db")).unwrap();
        let tool = Path::new(r"D:\Tools\fscan");
        let chosen = Path::new(r"D:\Tools\fscan\fscanPlus_amd64.exe");
        store.set_chosen_entry(tool, Some(chosen)).unwrap();
        let key = path_key(&tool.to_string_lossy());
        let metadata = store.metadata().unwrap();
        assert_eq!(
            metadata
                .get(&key)
                .and_then(|metadata| metadata.chosen_entry.as_deref()),
            Some(chosen)
        );
        store.set_chosen_entry(tool, None).unwrap();
        let metadata = store.metadata().unwrap();
        assert!(
            metadata
                .get(&key)
                .and_then(|metadata| metadata.chosen_entry.as_deref())
                .is_none()
        );
    }

    #[test]
    fn entry_terminal_shell_round_trips_and_clears_back_to_follow_settings() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(&temp.path().join("data.db")).unwrap();
        let tool = Path::new(r"D:\Tools\fscan");
        let key = path_key(&tool.to_string_lossy());
        assert_eq!(
            store
                .metadata()
                .unwrap()
                .get(&key)
                .map(|meta| meta.terminal_shell.as_str()),
            None,
            "未设置过的条目不应占用一行"
        );
        store.set_terminal_shell(tool, "powershell").unwrap();
        assert_eq!(store.metadata().unwrap()[&key].terminal_shell, "powershell");
        store.set_terminal_shell(tool, "").unwrap();
        assert!(
            store.metadata().unwrap()[&key].terminal_shell.is_empty(),
            "空值表示跟随设置"
        );
    }

    #[test]
    fn shared_store_reuses_the_same_connection() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("data.db");
        let first = Store::shared(&path).unwrap();
        let second = Store::shared(&path).unwrap();
        assert!(Arc::ptr_eq(&first.connection, &second.connection));
    }

    #[test]
    fn window_placement_round_trips_and_ignores_corrupt_values() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config.yaml");
        let mut settings = Settings {
            path: config.clone(),
            values: Value::Null,
        };
        let placement = WindowPlacement {
            x: -1200.,
            y: 64.,
            width: 1440.,
            height: 900.,
            maximized: true,
        };
        settings.set_window_placement(placement).unwrap();
        let restored = Settings {
            path: config.clone(),
            values: serde_yaml_ng::from_str(&fs::read_to_string(&config).unwrap()).unwrap(),
        };
        assert_eq!(restored.window_placement(), Some(placement));

        let mut broken = Value::default();
        broken["window"]["width"] = Value::from("wide");
        let settings = Settings {
            path: config,
            values: broken,
        };
        assert_eq!(settings.window_placement(), None);
    }

    #[test]
    fn tray_preferences_round_trip_and_default_safely() {
        let defaults = Settings {
            path: PathBuf::new(),
            values: Value::Null,
        };
        assert_eq!(defaults.close_action(), "ask");
        assert!(!defaults.start_minimized());
        assert_eq!(defaults.hotkey(), crate::hotkey::DEFAULT);
        assert!(!defaults.tray_hint_shown());
        assert!(!defaults.guide_seen());

        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("config.yaml");
        let mut settings = Settings {
            path: config.clone(),
            values: Value::Null,
        };
        settings.set_close_action("tray").unwrap();
        settings.set_start_minimized(true).unwrap();
        settings.set_hotkey("ctrl-alt-k").unwrap();
        settings.set_tray_hint_shown(true).unwrap();
        settings.set_guide_seen(true).unwrap();
        let restored = Settings {
            path: config,
            values: serde_yaml_ng::from_str(
                &fs::read_to_string(temp.path().join("config.yaml")).unwrap(),
            )
            .unwrap(),
        };
        assert_eq!(restored.close_action(), "tray");
        assert!(restored.start_minimized());
        assert_eq!(restored.hotkey(), "ctrl-alt-k");
        assert!(restored.tray_hint_shown());
        assert!(restored.guide_seen());
    }
}
