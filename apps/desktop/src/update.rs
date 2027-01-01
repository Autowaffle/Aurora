//! Self-update for the AppImage released from main. Only those builds get
//! `WATER_AUTO_UPDATE=1` at compile time (release.yml); test builds and builds
//! from other branches are updated by hand.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use i18n::t;
use sha2::{Digest, Sha256};

const AUTO_UPDATE: Option<&str> = option_env!("WATER_AUTO_UPDATE");
/// GitHub's "latest" release is never a prerelease, so test builds are skipped.
const LATEST: &str = "https://api.github.com/repos/Autowaffle/Water/releases/latest";
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, PartialEq)]
pub enum Notice {
    /// The new version has replaced the AppImage.
    Installed(String),
    /// There is a new version, but the AppImage can't be replaced.
    Available(String),
}

impl Notice {
    /// Title and body of the toast.
    pub fn text(&self) -> (String, String) {
        match self {
            Notice::Installed(v) => (t!("Water update installed").into(), t!("Quit and reopen Water to use version {version}.", version = v).into()),
            Notice::Available(v) => (t!("Water update available").into(), t!("Download version {version} from the releases page.", version = v).into()),
        }
    }
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(serde::Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

/// Check now and every few hours, until a newer release turns up.
pub fn start(rt: &tokio::runtime::Handle, wake: impl Fn() + Send + 'static) -> mpsc::Receiver<Notice> {
    let (tx, rx) = mpsc::channel();
    let target = std::env::current_exe().ok()
        .and_then(|exe| running_appimage(std::env::var_os("APPIMAGE"), std::env::var_os("APPDIR"), &exe));
    if let (Some("1"), Some(target)) = (AUTO_UPDATE, target) {
        rt.spawn(async move {
            loop {
                match check(LATEST, env!("CARGO_PKG_VERSION"), &target).await {
                    Ok(Some(notice)) => {
                        let _ = tx.send(notice);
                        wake();
                        return;
                    }
                    Ok(None) => {}
                    Err(e) => tracing::warn!("update check: {e}"),
                }
                tokio::time::sleep(EVERY).await;
            }
        });
    }
    rx
}

/// The AppImage file we run from. `APPIMAGE` is inherited from whatever
/// started us, so our binary must really be inside that mounted image.
fn running_appimage(appimage: Option<OsString>, appdir: Option<OsString>, exe: &Path) -> Option<PathBuf> {
    let appdir = PathBuf::from(appdir?);
    let appdir = appdir.canonicalize().unwrap_or(appdir);
    if !exe.starts_with(appdir.join("opt/water")) {
        return None;
    }
    appimage.map(PathBuf::from)
}

/// Replace `target` with the latest release's AppImage if that is newer.
async fn check(latest: &str, current: &str, target: &Path) -> Result<Option<Notice>, String> {
    let fail = |e: reqwest::Error| e.to_string();
    let http = reqwest::Client::builder()
        .user_agent(concat!("Water/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(fail)?;
    let response = http.get(latest).send().await.map_err(fail)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None); // Nothing released yet.
    }
    let release: Release = response.error_for_status().map_err(fail)?.json().await.map_err(fail)?;
    if !themes::is_older_version(current, &release.tag_name) {
        return Ok(None);
    }
    let Some(asset) = release.assets.iter().find(|a| a.name.starts_with("Water-") && a.name.ends_with("-x86_64.AppImage")) else {
        return Ok(None);
    };
    let version = release.tag_name.trim_start_matches('v').to_string();
    let dir = target.parent().ok_or("AppImage has no folder")?;
    // Same folder as the target, so the final rename is atomic.
    let Ok(mut file) = tempfile::Builder::new().prefix(".water-update-").tempfile_in(dir) else {
        return Ok(Some(Notice::Available(version)));
    };
    let expected = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).ok_or("release has no checksum")?;
    let mut response = http.get(&asset.browser_download_url).send().await.map_err(fail)?.error_for_status().map_err(fail)?;
    let mut hash = Sha256::new();
    while let Some(chunk) = response.chunk().await.map_err(fail)? {
        hash.update(&chunk);
        file.write_all(&chunk).map_err(|e| e.to_string())?;
    }
    if format!("{:x}", hash.finalize()) != expected {
        return Err("download does not match the release checksum".into());
    }
    let permissions = std::fs::metadata(target).map_err(|e| e.to_string())?.permissions();
    file.as_file().set_permissions(permissions).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    Ok(Some(match file.persist(target) {
        Ok(_) => Notice::Installed(version),
        Err(_) => Notice::Available(version),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn only_our_own_appimage_is_replaced() {
        let ours = running_appimage(Some("/a/Water.AppImage".into()), Some("/tmp/m".into()), Path::new("/tmp/m/opt/water/water"));
        assert_eq!(ours, Some("/a/Water.AppImage".into()));
        // Started from inside another AppImage.
        assert_eq!(running_appimage(Some("/a/Term.AppImage".into()), Some("/tmp/term".into()), Path::new("/usr/bin/water")), None);
    }

    /// Serves one release whose AppImage is `body`, claiming `digest`.
    fn serve(body: &'static [u8], digest: String) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let json = format!(
            r#"{{"tag_name":"v1.1.0","assets":[{{"name":"Water-1.1.0-x86_64.AppImage","browser_download_url":"{base}/app","digest":"sha256:{digest}"}}]}}"#
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = [0; 2048];
                let n = stream.read(&mut request).unwrap();
                let reply = if request[..n].starts_with(b"GET /app") { body } else { json.as_bytes() };
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", reply.len());
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(reply).unwrap();
            }
        });
        base
    }

    #[test]
    fn newer_release_replaces_the_file_only_if_the_checksum_matches() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Water.AppImage");
        std::fs::write(&target, b"old").unwrap();
        let good = format!("{:x}", Sha256::digest(b"new"));

        let bad = serve(b"new", "0".repeat(64));
        assert!(rt.block_on(check(&bad, "1.0.0", &target)).is_err());
        let url = serve(b"new", good);
        assert_eq!(rt.block_on(check(&url, "1.1.0", &target)), Ok(None));
        assert_eq!(std::fs::read(&target).unwrap(), b"old");

        assert_eq!(rt.block_on(check(&url, "1.1.0-input-test.1", &target)), Ok(Some(Notice::Installed("1.1.0".into()))));
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no leftovers");
    }
}
