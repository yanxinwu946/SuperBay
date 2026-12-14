//! 环境管理持久化缓存：来源清单、来源目录指纹、版本体积。
//!
//! 三处都是重复的磁盘工作——清单要枚举七千个目录项、读 5900 个 JSON 逐个解析，
//! 体积要对每个版本目录做一次深递归。结果连同指纹写进 `data.db`，下次启动时：
//!
//! - 来源目录时间戳没变 → 整个源直接还原，连列目录都省掉；
//! - 单个清单大小与时间戳没变 → 跳过读文件与解析；
//! - 版本目录时间戳没变且未过期 → 跳过深递归。

use std::path::Path;

use crate::{
    scoop::{
        self,
        index::{self, Index},
    },
    storage::{Settings, Store},
};

/// 体积缓存的保鲜期：目录时间戳没变就一直命中，超过这个时间强制重算一次，
/// 兜住「文件在子目录里被替换、但目录时间戳没动」的情况。
const SIZE_TTL_SECS: i64 = 3 * 24 * 60 * 60;

/// 清单缓存同样留时间上限：目录时间戳漏掉的原地改写，一天内必被纠正。
const MANIFEST_TTL_SECS: i64 = 24 * 60 * 60;

fn store() -> Option<Store> {
    let settings = Settings::load().ok()?;
    Store::shared(&settings.database()).ok()
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// 建立清单索引：目录级命中整源还原，文件级命中只做一次 stat，其余才真读。
///
/// 首次运行与手动「重建索引」是全量解析（约 5900 个文件），之后每次启动只剩几次
/// 目录 stat。
pub(super) fn index(root: &Path, fresh: bool) -> Index {
    let store = store();
    if fresh && let Some(store) = &store {
        // 手动重建：把两级缓存清空，这一轮当作首次运行。
        let _ = store.replace_scoop_manifests(&[]);
        let _ = store.replace_scoop_buckets(&[]);
    }
    let cached = store
        .as_ref()
        .filter(|_| !fresh)
        .map(|store| store.scoop_manifests().unwrap_or_default())
        .unwrap_or_default();
    let mut buckets = store
        .as_ref()
        .filter(|_| !fresh)
        .map(|store| store.scoop_buckets().unwrap_or_default())
        .unwrap_or_default();
    let now = now_secs();
    // 过期的目录指纹不算数：这一轮会退回文件级比对，顺带把指纹刷新。
    buckets.retain(|_, (_, _, measured_at)| now.saturating_sub(*measured_at) < MANIFEST_TTL_SECS);
    let bucket_count = buckets.len();

    let scan = index::scan_manifests(root, &cached, &buckets);
    // 有新增/改动、源里少了清单，或者指纹条数变了，才写库。
    let manifests_dirty = scan.manifests.len() != cached.len()
        || scan.manifests.iter().any(|manifest| !manifest.reused);
    let buckets_dirty = scan.stamps.len() != bucket_count;
    if (manifests_dirty || buckets_dirty)
        && let Some(store) = &store
    {
        if manifests_dirty {
            let _ = store.replace_scoop_manifests(&scan.manifests);
        }
        let _ = store.replace_scoop_buckets(&scan.stamps);
    }
    Index::from_scan(scan)
}

/// 统计各版本体积：命中的直接返回缓存字节数，只对新增/变化/过期的目录深递归。
pub(super) fn sizes(root: &Path) -> Vec<(String, String, u64)> {
    let now = now_secs();
    let mut cached = store()
        .map(|store| store.scoop_sizes().unwrap_or_default())
        .unwrap_or_default();
    // 过期的条目当作没缓存，顺手把不再存在的版本一起清掉。
    cached.retain(|_, (_, _, measured_at)| now.saturating_sub(*measured_at as i64) < SIZE_TTL_SECS);

    let rows = scoop::collect_sizes(root, &cached);
    let dirty = rows.len() != cached.len() || rows.iter().any(|row| !row.reused);
    if dirty && let Some(store) = store() {
        let _ = store.replace_scoop_sizes(&rows);
    }
    rows.into_iter()
        .map(|row| (row.package, row.version, row.bytes))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    /// 真机性能标定：冷启动全量扫描 vs 命中缓存。需要本机已装 scoop，默认不跑。
    /// `cargo test --locked measure_real_scan -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "需要本机 scoop 环境"]
    fn measure_real_scan() {
        let Some(root) = crate::scoop::detect(None) else {
            return;
        };
        let data = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(data.path().join("config")).unwrap();
        // SAFETY: 该测试串行执行（--test-threads=1），无并发读取环境变量。
        unsafe { std::env::set_var("SUPERBAY_DATA_DIR", data.path()) };

        let cold = Instant::now();
        let index = super::index(&root, false);
        println!("清单冷启动 {:?} / {} 个包", cold.elapsed(), index.len());

        let warm = Instant::now();
        let again = super::index(&root, false);
        println!("清单热启动 {:?} / {} 个包", warm.elapsed(), again.len());

        let cold = Instant::now();
        let rows = super::sizes(&root);
        println!("体积冷启动 {:?} / {} 个版本", cold.elapsed(), rows.len());

        let warm = Instant::now();
        let rows = super::sizes(&root);
        println!("体积热启动 {:?} / {} 个版本", warm.elapsed(), rows.len());
    }
}
