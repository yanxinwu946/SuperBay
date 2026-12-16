//! 从 GitHub Releases 检查、下载并安装新版本。
//!
//! 更新包只认 `SHA256SUMS.txt` 里的哈希；校验不过就拒绝安装。替换发生在
//! 进程退出之后，由一段隐藏的 PowerShell 完成，失败时把旧 exe 放回去。

use anyhow::{Context, Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use crate::platform::process::CommandPlatform;

const LATEST_URL: &str = "https://api.github.com/repos/yanxinwu946/SuperBay/releases/latest";
const USER_AGENT: &str = "SuperBay-Updater";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub asset_url: String,
    pub sha256: String,
    pub published_at: String,
}

/// 检查最新稳定版；当前已是最新时返回 `None`。
pub fn check(current: &str) -> Result<Option<Release>> {
    check_from(current, LATEST_URL)
}

fn check_from(current: &str, endpoint: &str) -> Result<Option<Release>> {
    let body = get_text(endpoint)?;
    let value: serde_json::Value =
        serde_json::from_str(&body).context("GitHub 返回的发布信息不是合法 JSON")?;
    let Some(release) = release_from_json(current, &value)? else {
        return Ok(None);
    };
    let checksum_url = checksum_asset(&value)?;
    let sums = get_text(&checksum_url)?;
    let sha256 = find_checksum(&sums, "superbay.exe")
        .context("SHA256SUMS.txt 中没有 superbay.exe 的校验和")?;
    Ok(Some(Release { sha256, ..release }))
}

fn release_from_json(current: &str, value: &serde_json::Value) -> Result<Option<Release>> {
    let tag = value
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .context("发布信息缺少 tag_name")?;
    let version = tag.trim_start_matches(['v', 'V']).to_owned();
    if !is_newer(&version, current)? {
        return Ok(None);
    }
    let assets = value
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .context("发布信息缺少 assets")?;
    let asset_url = assets
        .iter()
        .find(|asset| {
            asset_name(asset).is_some_and(|name| name.eq_ignore_ascii_case("superbay.exe"))
        })
        .and_then(|asset| asset.get("browser_download_url"))
        .and_then(serde_json::Value::as_str)
        .context("最新发布中没有 superbay.exe")?;
    let notes = value
        .get("body")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(4000)
        .collect();
    let published_at = value
        .get("published_at")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Ok(Some(Release {
        version,
        notes,
        asset_url: asset_url.to_owned(),
        sha256: String::new(),
        published_at,
    }))
}

fn checksum_asset(value: &serde_json::Value) -> Result<String> {
    value
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .and_then(|assets| {
            assets
                .iter()
                .find(|asset| {
                    asset_name(asset)
                        .is_some_and(|name| name.eq_ignore_ascii_case("SHA256SUMS.txt"))
                })
                .and_then(|asset| asset.get("browser_download_url"))
                .and_then(serde_json::Value::as_str)
        })
        .map(str::to_owned)
        .context("最新发布中没有 SHA256SUMS.txt")
}

fn asset_name(asset: &serde_json::Value) -> Option<&str> {
    asset.get("name").and_then(serde_json::Value::as_str)
}

fn get_text(url: &str) -> Result<String> {
    let response = ureq::get(url)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .call()
        .with_context(|| format!("请求失败：{url}"))?;
    response
        .into_string()
        .with_context(|| format!("读取响应失败：{url}"))
}

/// 下载到更新目录，先写 `.part`，完成后再改名，避免半截文件被当成可用更新。
pub fn download(release: &Release, dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let safe: String = release
        .version
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
        })
        .collect();
    let final_path = dir.join(format!("superbay-{safe}.exe"));
    let part_path = dir.join(format!("superbay-{safe}.exe.part"));
    let _ = fs::remove_file(&part_path);
    let response = ureq::get(&release.asset_url)
        .set("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(300))
        .call()
        .with_context(|| format!("下载失败：{}", release.asset_url))?;
    let mut reader = response.into_reader();
    let mut file = fs::File::create(&part_path)?;
    std::io::copy(&mut reader, &mut file).context("写入更新包失败")?;
    file.sync_all()?;
    drop(file);
    let _ = fs::remove_file(&final_path);
    fs::rename(&part_path, &final_path)?;
    Ok(final_path)
}

pub fn verify(path: &Path, expected: &str) -> Result<()> {
    let expected = expected.trim().to_ascii_lowercase();
    if expected.len() != 64
        || !expected
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        bail!("校验和格式不正确");
    }
    let mut file =
        fs::File::open(path).with_context(|| format!("无法打开更新包 {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if actual != expected {
        bail!("更新包校验失败：期望 {expected}，实际 {actual}");
    }
    Ok(())
}

/// 安排退出后替换 exe。脚本先等当前进程消失，再覆盖；覆盖失败会把旧文件放回去。
pub fn stage_replace(exe: &Path, staged: &Path) -> Result<()> {
    if !exe.is_file() {
        bail!("找不到当前程序 {}", exe.display());
    }
    if !staged.is_file() {
        bail!("找不到已下载的更新包 {}", staged.display());
    }
    let old = exe.with_extension("exe.old");
    let script = format!(
        "$ErrorActionPreference='Stop'; \
         Start-Sleep -Seconds 2; \
         while (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ Start-Sleep -Milliseconds 500 }}; \
         $exe={exe}; $staged={staged}; $old={old}; \
         Copy-Item -LiteralPath $exe -Destination $old -Force; \
         try {{ Copy-Item -LiteralPath $staged -Destination $exe -Force }} \
         catch {{ Copy-Item -LiteralPath $old -Destination $exe -Force; exit 1 }}; \
         Start-Process -FilePath $exe",
        pid = std::process::id(),
        exe = ps_literal(exe),
        staged = ps_literal(staged),
        old = ps_literal(&old),
    );
    let encoded: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = STANDARD.encode(encoded);
    let mut command = Command::new("powershell");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-EncodedCommand",
        encoded.as_str(),
    ]);
    command.hide_console();
    command.spawn().context("无法启动更新助手")?;
    Ok(())
}

fn ps_literal(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "''"))
}

pub fn update_dir() -> Result<PathBuf> {
    let dir = crate::storage::data_root()?.join("updates");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn find_checksum(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name.eq_ignore_ascii_case(file) && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let core = value
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.');
    Some((
        parts.next()?.parse().ok()?,
        parts.next().unwrap_or("0").parse().ok()?,
        parts.next().unwrap_or("0").parse().ok()?,
    ))
}

fn is_newer(candidate: &str, current: &str) -> Result<bool> {
    let candidate =
        parse_version(candidate).with_context(|| format!("无法解析版本号 {candidate}"))?;
    let current = parse_version(current).with_context(|| format!("无法解析版本号 {current}"))?;
    Ok(candidate > current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically_not_lexically() {
        assert!(is_newer("0.10.0", "0.9.9").unwrap());
        assert!(is_newer("v1.0.0", "0.99.99").unwrap());
        assert!(!is_newer("0.4.0", "0.4.0").unwrap());
        assert!(!is_newer("0.3.9", "0.4.0").unwrap());
        assert!(is_newer("1.2.3-beta.1", "1.2.2").unwrap());
        assert!(parse_version("nope").is_none());
    }

    #[test]
    fn checksum_lines_accept_star_prefix_and_ignore_other_files() {
        let sums = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  other.exe\n\
                    bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *superbay.exe\n";
        assert_eq!(
            find_checksum(sums, "superbay.exe").as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
        assert!(find_checksum(sums, "missing.exe").is_none());
    }

    #[test]
    fn verify_rejects_wrong_hash_and_bad_format() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("update.exe");
        fs::write(&path, b"superbay").unwrap();
        let actual = Sha256::digest(b"superbay")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        verify(&path, &actual).unwrap();
        assert!(verify(&path, &"0".repeat(64)).is_err());
        assert!(verify(&path, "not-a-hash").is_err());
    }

    #[test]
    fn release_json_skips_old_versions_and_requires_exe_asset() {
        let value = serde_json::json!({
            "tag_name": "v0.4.0",
            "body": "更新说明",
            "published_at": "2026-12-16T00:00:00Z",
            "assets": [
                {"name": "superbay.exe", "browser_download_url": "https://example.com/superbay.exe"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://example.com/SHA256SUMS.txt"}
            ]
        });
        let release = release_from_json("0.3.0", &value).unwrap().unwrap();
        assert_eq!(release.version, "0.4.0");
        assert_eq!(release.notes, "更新说明");
        assert!(release_from_json("0.4.0", &value).unwrap().is_none());
        assert!(release_from_json("0.5.0", &value).unwrap().is_none());

        let missing = serde_json::json!({
            "tag_name": "v0.4.0",
            "assets": []
        });
        assert!(release_from_json("0.3.0", &missing).is_err());
    }
}
