//! Updates from a feed of signed releases, the format Tauri's updater reads
//! (`latest.json`): checking for a newer version on a channel, downloading
//! it and checking its minisign signature against the app's public key, and
//! putting it in place of the running app (macOS: the `.app.tar.gz`
//! release), then starting it again. With the `updates` feature.
//!
//! ```json
//! {
//!   "version": "1.4.0",
//!   "notes": "What changed",
//!   "pub_date": "2026-12-01T10:00:00Z",
//!   "platforms": {
//!     "darwin-aarch64": { "url": "https://…/App.app.tar.gz", "signature": "<base64 of the .sig file>" }
//!   }
//! }
//! ```
//!
//! Nothing installs by itself: the app checks ([`check`]), says a version is
//! there, and installs ([`download`], [`install`], [`restart`]) when the user
//! asks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, bail};
use base64::Engine as _;
use serde::{Deserialize, Serialize};

/// Which releases are offered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// Releases only, never a pre-release.
    #[default]
    Stable,
    /// Anything newer, pre-releases too.
    Beta,
}

/// One platform's release in the feed.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Artifact {
    pub url: String,
    pub signature: String,
}

/// The feed: the newest version and where to get it for each platform.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Feed {
    pub version: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub pub_date: Option<String>,
    #[serde(default)]
    pub platforms: HashMap<String, Artifact>,
}

/// A newer version this machine can install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub notes: Option<String>,
    pub date: Option<String>,
    pub url: String,
    pub signature: String,
}

/// This machine's name in feeds: `darwin-aarch64`, `windows-x86_64`…
pub fn target() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

fn version(text: &str) -> Option<semver::Version> {
    semver::Version::parse(text.trim().trim_start_matches('v')).ok()
}

/// The update the feed offers `current` on `channel` for `target` (the
/// target's own entry, or one named `<target>-…`), if newer.
pub fn pick(feed: &Feed, current: &str, channel: Channel, target: &str) -> Option<Update> {
    let (offered, running) = (version(&feed.version)?, version(current)?);
    if offered <= running || (channel == Channel::Stable && !offered.pre.is_empty()) {
        return None;
    }
    let prefix = format!("{target}-");
    let artifact = feed.platforms.get(target).or_else(|| feed.platforms.iter().filter(|(k, _)| k.starts_with(&prefix)).min_by_key(|(k, _)| k.len()).map(|(_, a)| a))?;
    Some(Update { version: feed.version.clone(), notes: feed.notes.clone(), date: feed.pub_date.clone(), url: artifact.url.clone(), signature: artifact.signature.clone() })
}

/// Whether the feed may be asked over this address: https, or plain http to
/// this machine (a test server).
pub fn allowed(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let host = rest.split(['/', '?']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let name = if host.starts_with('[') { host.split(']').next().map(|h| h.trim_start_matches('[')).unwrap_or_default() } else { host.split(':').next().unwrap_or_default() };
    match scheme {
        "https" => true,
        "http" => matches!(name, "localhost" | "127.0.0.1" | "::1"),
        _ => false,
    }
}

const FEED_LIMIT: usize = 1 << 20;

fn client(timeout: Duration) -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder().timeout(timeout).user_agent(concat!("orba-updater/", env!("CARGO_PKG_VERSION"))).build()?)
}

/// Asks the feed at `url` for a version newer than `current`. An answer of
/// 204 (No Content) means there is none.
pub async fn check(url: &str, current: &str, channel: Channel) -> anyhow::Result<Option<Update>> {
    if !allowed(url) {
        bail!("updates are only fetched over https ({url})");
    }
    let (url, current) = (url.to_owned(), current.to_owned());
    orba_ai::on_runtime(async move {
        let response = client(Duration::from_secs(20))?.get(&url).send().await.with_context(|| format!("could not reach {url}"))?;
        if response.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        if !response.status().is_success() {
            bail!("the update feed answered {}", response.status());
        }
        let bytes = response.bytes().await?;
        if bytes.len() > FEED_LIMIT {
            bail!("the update feed is too big to be one");
        }
        let feed: Feed = serde_json::from_slice(&bytes).context("the update feed isn't one")?;
        Ok(pick(&feed, &current, channel, &target()))
    })
    .await
}

/// Checks `bytes` against a release's signature (base64 of the minisign
/// `.sig` file) and the app's public key (base64 of the minisign `.pub`
/// file, or its text).
pub fn verify(bytes: &[u8], signature: &str, public_key: &str) -> anyhow::Result<()> {
    let text = |encoded: &str| -> anyhow::Result<String> {
        let trimmed = encoded.trim();
        match base64::engine::general_purpose::STANDARD.decode(trimmed) {
            Ok(decoded) => Ok(String::from_utf8(decoded).context("not text")?),
            Err(_) => Ok(trimmed.to_owned()),
        }
    };
    let key_text = text(public_key)?;
    let key = minisign_verify::PublicKey::decode(&key_text).or_else(|_| minisign_verify::PublicKey::from_base64(key_text.trim())).map_err(|e| anyhow::anyhow!("the app's update key can't be read: {e}"))?;
    let signature = minisign_verify::Signature::decode(&text(signature)?).map_err(|e| anyhow::anyhow!("the release's signature can't be read: {e}"))?;
    key.verify(bytes, &signature, false).map_err(|_| anyhow::anyhow!("the download doesn't match its signature: it was not made by this app's publisher, or was damaged"))
}

/// Downloads an update and checks its signature; `progress` hears how much
/// came (and how much there is, when the server says).
pub async fn download(update: &Update, public_key: &str, progress: impl Fn(u64, Option<u64>) + Send + 'static) -> anyhow::Result<Vec<u8>> {
    if !allowed(&update.url) {
        bail!("updates are only downloaded over https ({})", update.url);
    }
    let (url, signature, key) = (update.url.clone(), update.signature.clone(), public_key.to_owned());
    orba_ai::on_runtime(async move {
        use futures::StreamExt as _;
        let response = client(Duration::from_secs(60 * 10))?.get(&url).send().await.with_context(|| format!("could not reach {url}"))?;
        if !response.status().is_success() {
            bail!("the download answered {}", response.status());
        }
        let total = response.content_length();
        let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            bytes.extend_from_slice(&chunk?);
            progress(bytes.len() as u64, total);
        }
        verify(&bytes, &signature, &key)?;
        Ok(bytes)
    })
    .await
}

/// The app bundle the running program is in (`/Applications/App.app`).
pub fn running_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

/// Puts a downloaded (and verified) `.app.tar.gz` in place of `bundle`:
/// unpacked beside it, the old one moved aside and dropped once the new one
/// is in place (put back if that fails).
pub fn install_into(archive: &[u8], bundle: &Path) -> anyhow::Result<()> {
    let parent = bundle.parent().context("the app has no folder")?;
    let scratch = parent.join(format!(".update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).with_context(|| format!("can't write in {} (move the app somewhere you can, like Applications)", parent.display()))?;
    let unpacked = (|| -> anyhow::Result<PathBuf> {
        tar::Archive::new(flate2::read::GzDecoder::new(archive)).unpack(&scratch).context("the update can't be unpacked")?;
        std::fs::read_dir(&scratch)?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "app")).context("the update holds no app")
    })();
    let fresh = match unpacked {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&scratch);
            return Err(e);
        }
    };
    let aside = scratch.join("previous.app");
    std::fs::rename(bundle, &aside).context("the running app can't be moved aside")?;
    if let Err(e) = std::fs::rename(&fresh, bundle) {
        let _ = std::fs::rename(&aside, bundle);
        let _ = std::fs::remove_dir_all(&scratch);
        return Err(anyhow::anyhow!("the new version can't be put in place: {e}"));
    }
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(())
}

/// Puts a downloaded update in place of the running app.
pub fn install(archive: &[u8]) -> anyhow::Result<()> {
    if !cfg!(target_os = "macos") {
        bail!("installing updates is only done on macOS so far");
    }
    let bundle = running_bundle().context("Glass isn't running from an app bundle, so there is nothing to replace")?;
    install_into(archive, &bundle)
}

/// Quits and starts the app again (the version just installed).
pub fn restart(cx: &mut gpui_kit::App) {
    if let Some(bundle) = running_bundle() {
        // Started once this copy has gone, so the new one isn't handed to it.
        let _ = std::process::Command::new("/bin/sh").arg("-c").arg("sleep 1; /usr/bin/open -n \"$0\"").arg(&bundle).spawn();
    } else if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(std::env::args().skip(1)).spawn();
    }
    cx.quit();
}

#[cfg(test)]
mod tests {
    use super::{Artifact, Channel, Feed, allowed, install_into, pick, verify};
    use base64::Engine as _;

    fn feed(version: &str, keys: &[&str]) -> Feed {
        Feed { version: version.into(), notes: Some("notes".into()), pub_date: None, platforms: keys.iter().map(|k| (k.to_string(), Artifact { url: format!("https://x/{k}"), signature: "s".into() })).collect() }
    }

    #[test]
    fn only_newer_versions_for_this_machine_on_the_right_channel_are_offered() {
        assert_eq!(pick(&feed("1.1.0", &["darwin-aarch64"]), "1.0.0", Channel::Stable, "darwin-aarch64").map(|u| u.url), Some("https://x/darwin-aarch64".into()));
        assert!(pick(&feed("1.0.0", &["darwin-aarch64"]), "1.0.0", Channel::Stable, "darwin-aarch64").is_none());
        assert!(pick(&feed("1.1.0", &["windows-x86_64"]), "1.0.0", Channel::Stable, "darwin-aarch64").is_none());
        // Pre-releases only on beta.
        assert!(pick(&feed("1.1.0-beta.1", &["darwin-aarch64"]), "1.0.0", Channel::Stable, "darwin-aarch64").is_none());
        assert!(pick(&feed("v1.1.0-beta.1", &["darwin-aarch64"]), "1.0.0", Channel::Beta, "darwin-aarch64").is_some());
        // A `<target>-…` entry when there's no plain one.
        assert_eq!(pick(&feed("2.0.0", &["darwin-aarch64-app"]), "1.0.0", Channel::Stable, "darwin-aarch64").map(|u| u.url), Some("https://x/darwin-aarch64-app".into()));
    }

    #[test]
    fn feeds_are_fetched_over_https_or_from_this_machine() {
        assert!(allowed("https://github.com/o/r/releases/latest/download/latest.json"));
        assert!(allowed("http://127.0.0.1:8123/latest.json"));
        assert!(allowed("http://localhost/latest.json"));
        assert!(!allowed("http://example.com/latest.json"));
        assert!(!allowed("http://127.0.0.1.evil.com/latest.json"));
        assert!(!allowed("ftp://x"));
    }

    #[test]
    fn a_signed_download_is_accepted_and_a_changed_one_refused() {
        let b64 = |t: &str| base64::engine::general_purpose::STANDARD.encode(t);
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let public = pair.pk.to_box().unwrap().to_string();
        let data = b"the release";
        let signature = minisign::sign(Some(&pair.pk), &pair.sk, std::io::Cursor::new(&data[..]), None, None).unwrap().to_string();
        verify(data, &b64(&signature), &b64(&public)).unwrap();
        assert!(verify(b"another release", &b64(&signature), &b64(&public)).is_err());
        let other = minisign::KeyPair::generate_unencrypted_keypair().unwrap().pk.to_box().unwrap().to_string();
        assert!(verify(data, &b64(&signature), &b64(&other)).is_err());
    }

    #[test]
    fn an_update_takes_the_place_of_the_app() {
        let dir = std::env::temp_dir().join(format!("orba-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bundle = dir.join("Trips.app");
        std::fs::create_dir_all(bundle.join("Contents")).unwrap();
        std::fs::write(bundle.join("Contents/version"), "1").unwrap();
        // The release: Trips.app with a new version inside, as a .tar.gz.
        let mut archive = Vec::new();
        {
            let gz = flate2::write::GzEncoder::new(&mut archive, flate2::Compression::fast());
            let mut tar = tar::Builder::new(gz);
            let mut header = tar::Header::new_gnu();
            header.set_size(1);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, "Trips.app/Contents/version", &b"2"[..]).unwrap();
            tar.into_inner().unwrap().finish().unwrap();
        }
        install_into(&archive, &bundle).unwrap();
        assert_eq!(std::fs::read_to_string(bundle.join("Contents/version")).unwrap(), "2");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing left beside it");
        // A broken download leaves the app as it was.
        assert!(install_into(b"not an archive", &bundle).is_err());
        assert_eq!(std::fs::read_to_string(bundle.join("Contents/version")).unwrap(), "2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Serves `body` (with `status`) once per request, on this machine.
    fn serve(status: &'static str, body: String) -> String {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        format!("http://{address}/latest.json")
    }

    #[test]
    fn a_feed_is_read_and_no_content_means_no_update() {
        let target = super::target();
        let body = format!(r#"{{"version":"9.0.0","notes":"big","platforms":{{"{target}":{{"url":"https://x/a.tar.gz","signature":"s"}}}}}}"#);
        let found = futures::executor::block_on(super::check(&serve("200 OK", body), "1.0.0", Channel::Stable)).unwrap();
        assert_eq!(found.map(|u| (u.version, u.notes)), Some(("9.0.0".into(), Some("big".into()))));
        assert!(futures::executor::block_on(super::check(&serve("204 No Content", String::new()), "1.0.0", Channel::Stable)).unwrap().is_none());
        assert!(futures::executor::block_on(super::check(&serve("500 Internal Server Error", String::new()), "1.0.0", Channel::Stable)).is_err());
        assert!(futures::executor::block_on(super::check("http://example.com/latest.json", "1.0.0", Channel::Stable)).is_err());
    }
}
