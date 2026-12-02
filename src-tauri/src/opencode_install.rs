//! OpenCode installed by the app: one click, on macOS, Windows and Linux.
//!
//! The version the chat view is tested with is pinned below, with each
//! platform's archive from OpenCode's GitHub release, its size and its
//! SHA-256. It is installed in `<data>/opencode/<version>/` the way the
//! slicing engine is (`engine.rs`): streamed download, checksum verified,
//! extraction into a temporary folder then rename. Nothing else is needed:
//! the archive holds a single executable, no Node, no terminal.
//!
//! An OpenCode the user installed themselves still works
//! (`opencode::program`); this one comes first, being the tested version.

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter};

/// The OpenCode version installed by the app.
pub const VERSION: &str = "2.4.3";
const RELEASES: &str = "https://github.com/anomalyco/opencode/releases/download";

/// One platform's archive: name, size, SHA-256.
struct Asset {
    name: &'static str,
    size: u64,
    sha256: &'static str,
}

/// The archives of `VERSION` (`gh release view v2.4.3 --repo anomalyco/opencode`).
const ASSETS: [Asset; 9] = [
    Asset {
        name: "opencode-darwin-arm64.zip",
        size: 114_965_807,
        sha256: "81a7abcf4587e2d48ff814206a41ae9ff3937efec155eb4e74d4ba034e678233",
    },
    Asset {
        name: "opencode-darwin-x64.zip",
        size: 115_157_388,
        sha256: "59b31589021b96f6817e04c6e4d0ca5ee929233a39e11aec35f1fb89b8277aac",
    },
    Asset {
        name: "opencode-darwin-x64-baseline.zip",
        size: 115_157_394,
        sha256: "ca22a1deb848ed90fd2bed5536f9ad0257c7273313132f7e3a40bb4461fec098",
    },
    Asset {
        name: "opencode-linux-arm64.tar.gz",
        size: 128_656_842,
        sha256: "6c7390a391917b0c241a1530b2efb40ac7255d9a2c49dd363f5c7dc8178adaeb",
    },
    Asset {
        name: "opencode-linux-x64.tar.gz",
        size: 130_429_864,
        sha256: "1bf509e8055b00693bf14d1623fd74712a7c6c107565e2acf38044944e7535d7",
    },
    Asset {
        name: "opencode-linux-x64-baseline.tar.gz",
        size: 130_429_864,
        sha256: "1bf509e8055b00693bf14d1623fd74712a7c6c107565e2acf38044944e7535d7",
    },
    Asset {
        name: "opencode-windows-arm64.zip",
        size: 125_112_258,
        sha256: "60318d6b6eaf8d5d11d76553452fe0fa516b4c1068843344ab13550b4afb7651",
    },
    Asset {
        name: "opencode-windows-x64.zip",
        size: 132_301_057,
        sha256: "4b78df40b66b70bb1f7c02690294d4a0467c38f4563b2f35309b402bc77ad92d",
    },
    Asset {
        name: "opencode-windows-x64-baseline.zip",
        size: 132_301_056,
        sha256: "a065b729123d395d0d25816bc950e90b09008a2ed48cbce397f019b2711a1a53",
    },
];

/// The archive's name for a platform. `baseline`: an x64 processor without
/// AVX2, which the regular build needs.
pub fn asset_name(os: &str, arch: &str, baseline: bool) -> Option<String> {
    let os = match os {
        "macos" => "darwin",
        "linux" => "linux",
        "windows" => "windows",
        _ => return None,
    };
    let arch = match arch {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return None,
    };
    let ext = if os == "linux" { "tar.gz" } else { "zip" };
    let flavor = if arch == "x64" && baseline { "-baseline" } else { "" };
    Some(format!("opencode-{os}-{arch}{flavor}.{ext}"))
}

fn needs_baseline() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        !std::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

fn asset() -> Option<&'static Asset> {
    let name = asset_name(std::env::consts::OS, std::env::consts::ARCH, needs_baseline())?;
    ASSETS.iter().find(|a| a.name == name)
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "opencode.exe"
    } else {
        "opencode"
    }
}

fn root() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("fr.carlini.snapstudio").join("opencode")
}

fn install_dir() -> PathBuf {
    root().join(VERSION)
}

/// The OpenCode installed by the app, if complete.
pub fn installed() -> Option<PathBuf> {
    Some(install_dir().join(exe_name())).filter(|p| p.is_file())
}

static BUSY: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Clone)]
pub struct Status {
    pub version: String,
    /// The app can install OpenCode on this platform.
    pub available: bool,
    /// Installed by the app.
    pub installed: bool,
    /// The OpenCode conversations will use, whoever installed it.
    pub path: Option<String>,
    pub installing: bool,
    pub download_size: u64,
}

pub fn status() -> Status {
    Status {
        version: VERSION.to_string(),
        available: asset().is_some(),
        installed: installed().is_some(),
        path: crate::opencode::program().map(|p| p.to_string_lossy().to_string()),
        installing: BUSY.load(Ordering::Relaxed),
        download_size: asset().map(|a| a.size).unwrap_or(0),
    }
}

#[derive(Serialize, Clone)]
struct Progress {
    /// download | verify | extract | done
    phase: &'static str,
    done: u64,
    total: u64,
}

fn emit(app: &AppHandle, phase: &'static str, done: u64, total: u64) {
    let _ = app.emit("opencode-progress", Progress { phase, done, total });
}

pub fn cancel() {
    CANCEL.store(true, Ordering::Relaxed);
}

/// Downloads, checks and installs OpenCode for this platform.
pub async fn install(app: AppHandle) -> Result<Status> {
    let a = asset().ok_or_else(|| {
        anyhow!(crate::t!("err.opencode_platform", platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)))
    })?;
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err(anyhow!(crate::t!("err.opencode_busy")));
    }
    CANCEL.store(false, Ordering::Relaxed);
    let part = root().join(format!(".download-{VERSION}.part"));
    let res = install_inner(&app, a, &part).await;
    if res.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    BUSY.store(false, Ordering::SeqCst);
    res.map(|_| status())
}

async fn install_inner(app: &AppHandle, a: &Asset, part: &Path) -> Result<()> {
    let root = root();
    std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
    let url = format!("{RELEASES}/v{VERSION}/{}", a.name);
    crate::engine::fetch(&url, a.size, a.sha256, part, &CANCEL, |phase, done, total| emit(app, phase, done, total)).await?;

    emit(app, "extract", 0, 0);
    let staging = root.join(format!(".staging-{VERSION}"));
    let (part2, staging2, name) = (part.to_path_buf(), staging.clone(), a.name);
    tauri::async_runtime::spawn_blocking(move || extract(&part2, &staging2, name)).await.map_err(|e| anyhow!("{e}"))??;
    let target = install_dir();
    if target.exists() {
        std::fs::remove_dir_all(&target).with_context(|| format!("removing {}", target.display()))?;
    }
    std::fs::rename(&staging, &target).with_context(|| format!("moving {} to {}", staging.display(), target.display()))?;
    let _ = std::fs::remove_file(part);
    prune_old(&root, &target);
    emit(app, "done", a.size, a.size);
    Ok(())
}

/// The archive into `dst`, keeping only its executable, at the top.
fn extract(archive: &Path, dst: &Path, name: &str) -> Result<()> {
    if dst.exists() {
        std::fs::remove_dir_all(dst).with_context(|| format!("removing {}", dst.display()))?;
    }
    let unpacked = dst.join("unpacked");
    std::fs::create_dir_all(&unpacked).with_context(|| format!("creating {}", unpacked.display()))?;
    let file = std::fs::File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    if name.ends_with(".tar.gz") {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)));
        tar.set_preserve_permissions(true);
        tar.unpack(&unpacked).map_err(|e| anyhow!(crate::t!("err.extract", err = e)))?;
    } else {
        let mut zip = zip::ZipArchive::new(file).map_err(|e| anyhow!(crate::t!("err.archive", err = e)))?;
        zip.extract(&unpacked).map_err(|e| anyhow!(crate::t!("err.extract", err = e)))?;
    }
    let exe = find_exe(&unpacked, exe_name()).ok_or_else(|| anyhow!(crate::t!("err.extract", err = "opencode")))?;
    let dest = dst.join(exe_name());
    std::fs::rename(&exe, &dest)?;
    let _ = std::fs::remove_dir_all(&unpacked);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// The executable in the unpacked archive: at its top or one folder down.
fn find_exe(dir: &Path, name: &str) -> Option<PathBuf> {
    walkdir::WalkDir::new(dir)
        .max_depth(3)
        .into_iter()
        .flatten()
        .find(|e| e.file_type().is_file() && e.file_name() == name)
        .map(|e| e.into_path())
}

/// Other versions and the leftovers of an interrupted install go away.
fn prune_old(root: &Path, keep: &Path) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p == keep {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with(".download-") {
            let _ = std::fs::remove_file(&p);
        } else if p.is_dir() {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_platform_has_its_archive() {
        for (os, arch, baseline) in [
            ("macos", "aarch64", false),
            ("macos", "x86_64", false),
            ("macos", "x86_64", true),
            ("linux", "aarch64", false),
            ("linux", "x86_64", false),
            ("linux", "x86_64", true),
            ("windows", "aarch64", false),
            ("windows", "x86_64", false),
            ("windows", "x86_64", true),
        ] {
            let name = asset_name(os, arch, baseline).unwrap();
            assert!(ASSETS.iter().any(|a| a.name == name), "{name}");
        }
        assert_eq!(asset_name("linux", "aarch64", true).as_deref(), Some("opencode-linux-arm64.tar.gz"), "no baseline for ARM");
        assert_eq!(asset_name("freebsd", "x86_64", false), None);
    }

    #[test]
    fn checksums_are_sha256() {
        for a in &ASSETS {
            assert_eq!(a.sha256.len(), 64, "{}", a.name);
            assert!(a.sha256.chars().all(|c| c.is_ascii_hexdigit()), "{}", a.name);
        }
    }

    #[test]
    fn the_executable_is_kept_from_a_tar_gz() {
        let dir = std::env::temp_dir().join(format!("snapstudio-ocinst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("a.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(std::fs::File::create(&archive).unwrap(), flate2::Compression::fast());
            let mut tar = tar::Builder::new(gz);
            let data = b"#!/bin/sh\necho ok\n";
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            tar.append_data(&mut h, format!("bin/{}", exe_name()), &data[..]).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
        }
        let dst = dir.join("out");
        extract(&archive, &dst, "x.tar.gz").unwrap();
        assert!(dst.join(exe_name()).is_file());
        assert!(!dst.join("unpacked").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dst.join(exe_name())).unwrap().permissions().mode() & 0o111, 0o111);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
