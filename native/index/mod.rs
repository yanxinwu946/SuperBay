//! Persistent catalog snapshots.
//!
//! A snapshot is the *scan result* only: pins, tags and launch plans stay in
//! the database and are re-applied by `catalog::merge` after a cache hit. That
//! keeps cached pages from serving stale user data.
//!
//! Storage is the generic `cache` table owned by `storage::Store`; this module
//! only chooses a namespace and a JSON encoding.
//!
//! The UI wires `load`/`fresh`/`save` into the workspace refresh path.

use crate::catalog::{Catalog, Category, Entry, Kind};
use crate::storage::Store;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const NAMESPACE: &str = "catalog";
const SNAPSHOT_VERSION: u32 = 2;
const SCANNER_VERSION: u32 = 1;
const MAX_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;
const MAX_DIR_STAMPS: usize = 8192;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    pub root: PathBuf,
    pub fingerprint: Fingerprint,
    pub categories: Vec<CategorySnapshot>,
    pub entries: Vec<EntrySnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fingerprint {
    pub root_mtime_ms: i64,
    #[serde(default)]
    pub root_entries: u64,
    pub max_mtime_ms: i64,
    pub entry_count: u64,
    pub scanner_version: u32,
    #[serde(default)]
    pub dirs: Vec<DirStamp>,
    #[serde(default)]
    pub dirs_truncated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DirStamp {
    pub path: PathBuf,
    pub mtime_ms: i64,
    #[serde(default)]
    pub entries: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CategorySnapshot {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub has_launchable_entries: bool,
    pub workspace_root: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntrySnapshot {
    pub path: PathBuf,
    pub name: String,
    pub category: usize,
    pub workspace: String,
    pub directory: bool,
    pub file_size: Option<u64>,
    pub modified_ms: Option<i64>,
    pub kinds: Vec<u8>,
    pub note: Option<PathBuf>,
    pub excerpt: String,
    pub note_head: String,
    pub entry_type: String,
}

impl Snapshot {
    pub fn from_catalog(catalog: &Catalog, root: &Path) -> Self {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let dirs: Vec<DirStamp> = catalog
            .categories
            .iter()
            .take(MAX_DIR_STAMPS)
            .filter_map(|category| {
                dir_mtime_ms(&category.path).map(|mtime_ms| DirStamp {
                    path: category.path.clone(),
                    mtime_ms,
                    entries: dir_entries(&category.path).unwrap_or_default(),
                })
            })
            .collect();
        let max_mtime_ms = catalog
            .entries
            .iter()
            .filter_map(|entry| entry.modified)
            .filter_map(system_time_ms)
            .max()
            .unwrap_or_default();
        Self {
            version: SNAPSHOT_VERSION,
            fingerprint: Fingerprint {
                root_mtime_ms: dir_mtime_ms(&root).unwrap_or_default(),
                root_entries: dir_entries(&root).unwrap_or_default(),
                max_mtime_ms,
                entry_count: catalog.entries.len() as u64,
                scanner_version: SCANNER_VERSION,
                dirs_truncated: catalog.categories.len() > MAX_DIR_STAMPS,
                dirs,
            },
            root,
            categories: catalog
                .categories
                .iter()
                .map(CategorySnapshot::from_category)
                .collect(),
            entries: catalog
                .entries
                .iter()
                .map(EntrySnapshot::from_entry)
                .collect(),
        }
    }

    pub fn to_catalog(&self) -> Catalog {
        let mut catalog = Catalog {
            categories: self
                .categories
                .iter()
                .map(CategorySnapshot::to_category)
                .collect(),
            ..Catalog::default()
        };
        for snapshot in &self.entries {
            let mut entry = snapshot.to_entry();
            let category = catalog
                .categories
                .get(entry.category)
                .map(|category| category.name.as_str())
                .unwrap_or_default();
            entry.reindex(category);
            catalog.entries.push(entry);
        }
        catalog.kinds = catalog
            .entries
            .iter()
            .filter(|entry| entry.is_launchable())
            .flat_map(|entry| entry.kinds.iter().copied())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        catalog.index_launchable_categories();
        catalog
    }
}

impl CategorySnapshot {
    fn from_category(category: &Category) -> Self {
        Self {
            path: category.path.clone(),
            name: category.name.clone(),
            depth: category.depth,
            has_launchable_entries: category.has_launchable_entries,
            workspace_root: category.workspace_root,
        }
    }

    fn to_category(&self) -> Category {
        Category {
            path: self.path.clone(),
            name: self.name.clone(),
            depth: self.depth,
            has_launchable_entries: self.has_launchable_entries,
            workspace_root: self.workspace_root,
        }
    }
}

impl EntrySnapshot {
    fn from_entry(entry: &Entry) -> Self {
        Self {
            path: entry.path.clone(),
            name: entry.name.clone(),
            category: entry.category,
            workspace: entry.workspace.clone(),
            directory: entry.directory,
            file_size: entry.file_size,
            modified_ms: entry.modified.and_then(system_time_ms),
            kinds: entry.kinds.iter().map(|kind| kind.code()).collect(),
            note: entry.note.clone(),
            excerpt: entry.excerpt.clone(),
            note_head: entry.note_head().to_string(),
            entry_type: entry.entry_type().to_string(),
        }
    }

    fn to_entry(&self) -> Entry {
        let modified = self
            .modified_ms
            .filter(|value| *value >= 0)
            .map(|value| UNIX_EPOCH + Duration::from_millis(value as u64));
        Entry::restore(
            self.path.clone(),
            self.name.clone(),
            self.category,
            self.workspace.clone(),
            self.directory,
            self.file_size,
            modified,
            self.kinds.iter().copied().map(Kind::from_code).collect(),
            self.note.clone(),
            self.excerpt.clone(),
            self.note_head.clone(),
            match self.entry_type.as_str() {
                "tool" => "tool",
                "dir" => "dir",
                _ => "file",
            },
        )
    }
}

pub fn key(root: &Path) -> String {
    crate::storage::path_key(&root.to_string_lossy())
}

pub fn load(store: &Store, root: &Path) -> Result<Option<Snapshot>> {
    let Some(bytes) = store.cache_get(NAMESPACE, &key(root))? else {
        return Ok(None);
    };
    let snapshot = match serde_json::from_slice::<Snapshot>(&bytes) {
        Ok(snapshot) if snapshot.version == SNAPSHOT_VERSION => snapshot,
        _ => {
            let _ = store.cache_remove(NAMESPACE, &key(root));
            return Ok(None);
        }
    };
    Ok(Some(snapshot))
}

pub fn save(store: &Store, root: &Path, snapshot: &Snapshot) -> Result<()> {
    let bytes = serde_json::to_vec(snapshot)?;
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        bail!(
            "catalog snapshot is {} bytes, above the {} byte cap",
            bytes.len(),
            MAX_SNAPSHOT_BYTES
        );
    }
    store.cache_put(NAMESPACE, &key(root), &bytes)
}

/// Cheap freshness probe: compare the root and each scanned directory's mtime.
/// It intentionally avoids walking the tree; the caller falls back to a full
/// scan when a directory disappeared or changed.
pub fn fresh(snapshot: &Snapshot, root: &Path) -> bool {
    if snapshot.version != SNAPSHOT_VERSION
        || snapshot.fingerprint.scanner_version != SCANNER_VERSION
    {
        return false;
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if key(&root) != key(&snapshot.root) {
        return false;
    }
    if dir_mtime_ms(&root) != Some(snapshot.fingerprint.root_mtime_ms)
        || dir_entries(&root) != Some(snapshot.fingerprint.root_entries)
    {
        return false;
    }
    if snapshot.fingerprint.dirs_truncated {
        return true;
    }
    snapshot.fingerprint.dirs.iter().all(|stamp| {
        dir_mtime_ms(&stamp.path) == Some(stamp.mtime_ms)
            && dir_entries(&stamp.path) == Some(stamp.entries)
    })
}

fn system_time_ms(value: SystemTime) -> Option<i64> {
    value
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis() as i64)
}

fn dir_mtime_ms(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(system_time_ms)
}

/// Windows directory mtimes can lag behind a new entry, so freshness also
/// compares the immediate entry count. This is still one `read_dir` per scanned
/// directory and never descends into it.
fn dir_entries(path: &Path) -> Option<u64> {
    fs::read_dir(path)
        .ok()
        .map(|entries| entries.flatten().count() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::scan_workspace;
    use std::fs;

    fn workspace() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        let tool = temp.path().join("A-01-tool");
        fs::create_dir(&tool).unwrap();
        fs::write(tool.join("run.py"), "print('hi')").unwrap();
        fs::write(tool.join("NOTE.md"), "deploy helper").unwrap();
        fs::write(temp.path().join("manual.pdf"), "%PDF-1.4").unwrap();
        temp
    }

    #[test]
    fn snapshot_round_trip_preserves_entries_and_notes() {
        let temp = workspace();
        let catalog = scan_workspace(temp.path(), "Test".into(), 4, false).unwrap();
        let snapshot = Snapshot::from_catalog(&catalog, temp.path());
        let restored = snapshot.to_catalog();
        assert_eq!(restored.entries.len(), catalog.entries.len());
        assert!(
            restored
                .entries
                .iter()
                .any(|entry| entry.name == "A-01-tool")
        );
        assert!(
            restored
                .entries
                .iter()
                .any(|entry| entry.note_head().contains("deploy"))
        );
    }

    #[test]
    fn save_and_load_use_the_shared_cache_table() {
        let temp = workspace();
        let store = Store::open(&temp.path().join("data.db")).unwrap();
        let catalog = scan_workspace(temp.path(), "Test".into(), 4, false).unwrap();
        let snapshot = Snapshot::from_catalog(&catalog, temp.path());
        save(&store, temp.path(), &snapshot).unwrap();
        let loaded = load(&store, temp.path()).unwrap().unwrap();
        assert_eq!(loaded.entries.len(), snapshot.entries.len());
    }

    #[test]
    fn fresh_is_true_until_a_directory_changes() {
        let temp = workspace();
        let catalog = scan_workspace(temp.path(), "Test".into(), 4, false).unwrap();
        let snapshot = Snapshot::from_catalog(&catalog, temp.path());
        assert!(fresh(&snapshot, temp.path()));
        fs::write(temp.path().join("later.txt"), "new").unwrap();
        assert!(!fresh(&snapshot, temp.path()));
    }

    #[test]
    fn corrupt_cache_is_ignored_instead_of_failing() {
        let temp = workspace();
        let store = Store::open(&temp.path().join("data.db")).unwrap();
        store
            .cache_put(NAMESPACE, &key(temp.path()), b"{not json")
            .unwrap();
        assert!(load(&store, temp.path()).unwrap().is_none());
    }

    #[test]
    fn version_mismatch_is_ignored() {
        let temp = workspace();
        let store = Store::open(&temp.path().join("data.db")).unwrap();
        let catalog = scan_workspace(temp.path(), "Test".into(), 4, false).unwrap();
        let mut snapshot = Snapshot::from_catalog(&catalog, temp.path());
        snapshot.version = SNAPSHOT_VERSION + 1;
        store
            .cache_put(
                NAMESPACE,
                &key(temp.path()),
                &serde_json::to_vec(&snapshot).unwrap(),
            )
            .unwrap();
        assert!(load(&store, temp.path()).unwrap().is_none());
    }

    #[test]
    fn moved_workspace_is_not_fresh() {
        let temp = workspace();
        let catalog = scan_workspace(temp.path(), "Test".into(), 4, false).unwrap();
        let snapshot = Snapshot::from_catalog(&catalog, temp.path());
        let other = tempfile::tempdir().unwrap();
        assert!(!fresh(&snapshot, other.path()));
    }
}
