//! Updates from the project's GitHub releases: the newest release's
//! installer is downloaded, checked against the SHA-256 GitHub publishes for
//! it, and run silently; it closes Sonora, installs over it and starts it
//! again (`/RELAUNCH=1`, see `installer/sonora.iss`).

use anyhow::{anyhow, bail, Context as _, Result};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const LATEST: &str = "https://api.github.com/repos/skidium/Sonora/releases/latest";
const AGENT: &str = concat!("Sonora/", env!("CARGO_PKG_VERSION"), " (update check)");

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub installer_url: String,
    pub installer_name: String,
    pub size: u64,
    /// The installer's SHA-256 as GitHub publishes it, lowercase hex.
    pub sha256: Option<String>,
    pub page_url: String,
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn parts(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map_while(|p| p.parse().ok()).collect()
}

/// `a` is a later version than `b` ("1.0.10" > "1.0.9").
pub fn newer(a: &str, b: &str) -> bool {
    let (a, b) = (parts(a), parts(b));
    !a.is_empty() && a > b
}

/// Sonora runs from an installation the installer made (not a build folder
/// or a copy), so an update has something to replace.
pub fn installed() -> bool {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("unins000.exe").exists())).unwrap_or(false)
}

/// The latest release, when it's newer than this one.
pub fn check() -> Result<Option<Release>> {
    let v: serde_json::Value = ureq::get(LATEST)
        .set("User-Agent", AGENT)
        .set("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(20))
        .call()
        .context("couldn't reach GitHub")?
        .into_json()?;
    let tag = v["tag_name"].as_str().unwrap_or_default();
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) || !newer(tag, current()) {
        return Ok(None);
    }
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"].as_str().is_some_and(|n| n.starts_with("Sonora-Setup") && n.ends_with(".exe"))))
        .ok_or_else(|| anyhow!("the release {tag} has no installer"))?;
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        installer_url: asset["browser_download_url"].as_str().unwrap_or_default().to_string(),
        installer_name: asset["name"].as_str().unwrap_or_default().to_string(),
        size: asset["size"].as_u64().unwrap_or(0),
        sha256: asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|d| d.to_lowercase()),
        page_url: v["html_url"].as_str().unwrap_or("https://github.com/skidium/Sonora/releases").to_string(),
    }))
}

/// Downloads the installer into the temp folder, reporting progress in
/// thousandths, and checks its SHA-256.
pub fn download(r: &Release, progress: &AtomicU32) -> Result<PathBuf> {
    if !r.installer_url.starts_with("https://github.com/") {
        bail!("unexpected download address");
    }
    let dir = std::env::temp_dir().join("Sonora-update");
    std::fs::create_dir_all(&dir)?;
    let name = Path::new(&r.installer_name).file_name().ok_or_else(|| anyhow!("bad installer name"))?;
    let path = dir.join(name);
    let resp = ureq::get(&r.installer_url).set("User-Agent", AGENT).call().context("the download didn't start")?;
    let total = resp.header("Content-Length").and_then(|l| l.parse::<u64>().ok()).unwrap_or(r.size).max(1);
    let mut body = resp.into_reader();
    let mut file = std::fs::File::create(&path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = 0u64;
    loop {
        let n = body.read(&mut buf).context("the download was cut off")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        got += n as u64;
        progress.store(((got as f64 / total as f64).min(1.0) * 1000.0) as u32, Ordering::Relaxed);
    }
    file.flush()?;
    drop(file);
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    match &r.sha256 {
        Some(want) if *want != digest => {
            let _ = std::fs::remove_file(&path);
            bail!("the download doesn't match the release (checksum differs)")
        }
        None if r.size > 0 && got != r.size => {
            let _ = std::fs::remove_file(&path);
            bail!("the download is incomplete")
        }
        _ => Ok(path),
    }
}

/// Starts the installer over this installation; Sonora must quit right after.
pub fn install(installer: &Path) -> Result<()> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or_else(|| anyhow!("no install folder"))?;
    // The same kind of install as now, so it lands over this one.
    let per_user = std::env::var_os("LOCALAPPDATA").is_some_and(|l| dir.starts_with(l));
    std::process::Command::new(installer)
        .arg("/SILENT")
        .arg("/SUPPRESSMSGBOXES")
        .arg("/NORESTART")
        .arg("/RELAUNCH=1")
        .arg(if per_user { "/CURRENTUSER" } else { "/ALLUSERS" })
        .arg(format!("/DIR={}", dir.display()))
        .spawn()
        .context("the installer didn't start")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn versions() {
        assert!(newer("v1.0.9", "1.0.8"));
        assert!(newer("1.0.10", "1.0.9"));
        assert!(newer("v2.0.0", "1.9.9"));
        assert!(!newer("v1.0.8", "1.0.8"));
        assert!(!newer("v1.0.7", "1.0.8"));
        assert!(!newer("garbage", "1.0.8"));
    }
}
