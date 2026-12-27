//! Mises à jour depuis les « Releases » GitHub.

use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO: &str = "mathisadv-cpu/mirotel";

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading { version: String, percent: u8 },
    Ready { version: String, installer: PathBuf, sha256: String },
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

#[derive(Clone)]
pub struct Updater {
    state: Arc<Mutex<State>>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl Updater {
    pub fn new(repaint: impl Fn() + Send + Sync + 'static) -> Self {
        Self { state: Arc::new(Mutex::new(State::Idle)), repaint: Arc::new(repaint) }
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    fn set(&self, s: State) {
        *self.state.lock().unwrap() = s;
        (self.repaint)();
    }

    /// Cherche une nouvelle version et, si `download`, la télécharge aussitôt.
    pub fn check(&self, download: bool) {
        if matches!(self.state(), State::Checking | State::Downloading { .. } | State::Ready { .. }) {
            return;
        }
        self.set(State::Checking);
        let me = self.clone();
        std::thread::spawn(move || match latest() {
            Ok(Some(r)) if download => me.fetch(r),
            Ok(Some(r)) => me.set(State::Available(r)),
            Ok(None) => me.set(State::UpToDate),
            Err(e) => me.set(State::Failed(e)),
        });
    }

    pub fn download(&self, release: Release) {
        self.set(State::Downloading { version: release.version.clone(), percent: 0 });
        let me = self.clone();
        std::thread::spawn(move || me.fetch(release));
    }

    fn fetch(&self, r: Release) {
        let progress = |percent| self.set(State::Downloading { version: r.version.clone(), percent });
        match download(&r, progress) {
            Ok(installer) => {
                self.set(State::Ready { version: r.version.clone(), installer, sha256: r.sha256.clone() })
            }
            Err(e) => self.set(State::Failed(e)),
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(600)))
        .https_only(true)
        .user_agent("MiroTel")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn latest() -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = match agent().get(&url).call() {
        Ok(mut r) => r.body_mut().read_to_string().map_err(|e| e.to_string())?,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => return Err(format!("GitHub injoignable ({e})")),
    };
    parse_release(&body, VERSION)
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let mut it = v.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let r = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(r)
}

fn parse_release(json: &str, current: &str) -> Result<Option<Release>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| "réponse de GitHub illisible")?;
    let version = v["tag_name"].as_str().unwrap_or_default().trim_start_matches('v').to_owned();
    let new = numbers(&version).ok_or("numéro de version inattendu")?;
    if Some(new) <= numbers(current) {
        return Ok(None);
    }
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with("-Setup.exe"))))
        .ok_or("installateur absent de la nouvelle version")?;
    let url = asset["browser_download_url"].as_str().unwrap_or_default().to_owned();
    if !url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) {
        return Err("adresse de téléchargement inattendue".into());
    }
    let sha256 = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).ok_or("empreinte SHA-256 absente")?;
    Ok(Some(Release { version, url, sha256: sha256.to_lowercase() }))
}

fn download(r: &Release, progress: impl Fn(u8)) -> Result<PathBuf, String> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA absent")?).join("MiroTel/updates");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut resp = agent().get(&r.url).call().map_err(|e| format!("téléchargement impossible ({e})"))?;
    let total = resp.body().content_length().unwrap_or(0).max(1);
    let mut body = resp.body_mut().as_reader();
    let (mut data, mut chunk, mut shown) = (Vec::new(), vec![0u8; 64 * 1024], 0);
    loop {
        let n = body.read(&mut chunk).map_err(|e| format!("téléchargement interrompu ({e})"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n]);
        let percent = (data.len() as u64 * 100 / total).min(100) as u8;
        if percent != shown {
            shown = percent;
            progress(percent);
        }
    }
    let file = dir.join(format!("MiroTel-{}-Setup.exe", r.version));
    std::fs::write(&file, &data).map_err(|e| e.to_string())?;
    verify(&file, &r.sha256)?;
    Ok(file)
}

fn verify(file: &Path, sha256: &str) -> Result<(), String> {
    let data = std::fs::read(file).map_err(|e| e.to_string())?;
    let got: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if got == sha256 {
        Ok(())
    } else {
        let _ = std::fs::remove_file(file);
        Err("fichier corrompu : empreinte incorrecte".into())
    }
}

/// Lance l'installateur (Windows demande l'autorisation administrateur).
pub fn install(file: &Path, sha256: &str, relaunch: bool) -> Result<(), String> {
    use windows::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::{HSTRING, w},
    };
    verify(file, sha256)?;
    let args = format!("/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RELAUNCH={}", relaunch as u8);
    let r = unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(file), &HSTRING::from(args), None, SW_SHOWNORMAL)
    };
    if r.0 as usize > 32 { Ok(()) } else { Err("installation annulée".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(tag: &str, name: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","assets":[{{"name":"{name}","digest":{digest},
            "browser_download_url":"https://github.com/{REPO}/releases/download/{tag}/{name}"}}]}}"#
        )
    }

    #[test]
    fn finds_only_newer_versions() {
        let j = |t: &str| json(t, "MiroTel-Setup.exe", r#""sha256:AB""#);
        assert_eq!(parse_release(&j("v1.0.0"), "1.0.0"), Ok(None));
        assert_eq!(parse_release(&j("v1.9.0"), "1.10.0"), Ok(None));
        let r = parse_release(&j("v1.10.0"), "1.9.3").unwrap().unwrap();
        assert_eq!((r.version.as_str(), r.sha256.as_str()), ("1.10.0", "ab"));
    }

    #[test]
    fn refuses_unverifiable_releases() {
        assert!(parse_release(&json("v2.0.0", "MiroTel-Setup.exe", "null"), "1.0.0").is_err());
        assert!(parse_release(&json("v2.0.0", "autre.apk", r#""sha256:ab""#), "1.0.0").is_err());
        assert!(parse_release("pas du json", "1.0.0").is_err());
    }

    /// Télécharge et vérifie vraiment la dernière version publiée, sans l'installer.
    #[test]
    #[ignore = "demande Internet et une version publiée"]
    fn downloads_and_verifies_latest() {
        let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
        let body = agent().get(&url).call().unwrap().body_mut().read_to_string().unwrap();
        let r = parse_release(&body, "0.0.1").unwrap().unwrap();
        let file = download(&r, |_| ()).unwrap();
        println!("{} : {} octets", r.version, std::fs::metadata(file).unwrap().len());
    }

    /// Requête réelle vers GitHub : vérifie TLS et le format de réponse.
    #[test]
    #[ignore = "demande Internet"]
    fn reaches_github() {
        println!("{:?}", latest().unwrap());
    }
}
