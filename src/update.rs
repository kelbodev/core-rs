//! Aggiornamento di Kelbo stesso dalle release di GitHub (`kelbodev/core-rs`), al posto del checkout
//! git di Kelbo 2: versione più recente fra le release `v<x.y.z>`, novità dalle note delle release,
//! download dell'archivio fatto per questo target con il controllo di `SHA256SUMS`, sostituzione
//! dei file della cartella di Kelbo con la versione di prima conservata in `.previous` (per
//! tornare indietro), riavvio tramite il servizio (`kelbo service install`) o rilanciandosi.
//!
//! Una cartella installata da una release ha accanto all'eseguibile il file `RELEASE`
//! (`{ "version", "target" }`); senza, Kelbo è compilato in locale e non si aggiorna da solo.

use crate::errors::{ApiError, Errors};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Target di compilazione (da build.rs): sceglie l'archivio della release
pub const TARGET: &str = env!("KELBO_TARGET");
/// Releases del repository di Kelbo 3 (API di GitHub); `KELBO_UPDATE_URL` la sostituisce nei test
pub const RELEASES_API: &str = "https://api.github.com/repos/kelbodev/core-rs";
const RELEASES_TTL: Duration = Duration::from_secs(600);
const ARCHIVE_LIMIT: u64 = 500 * 1024 * 1024;
/// I file di una release: tutto il resto della cartella (config, log…) non si tocca
// kelbo-window: la finestra su Linux (non c'è sugli altri sistemi)
const MANAGED: &[&str] = &[
    EXE,
    "kelbo-window",
    "extensions",
    "RELEASE",
    "README.md",
    "LICENSE",
];
#[cfg(windows)]
const EXE: &str = "kelbo.exe";
#[cfg(not(windows))]
const EXE: &str = "kelbo";

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub version: String,
    pub body: String,
    pub published: String,
    pub assets: Vec<(String, String)>,
}

pub struct Updater {
    /// ~/.kelbo (self-update.json)
    home: PathBuf,
    api: String,
    /// cartella dell'eseguibile
    dir: Option<PathBuf>,
    status: Mutex<Value>,
    releases: Mutex<Option<(Instant, Vec<Release>)>>,
    busy: AtomicBool,
}

/// `v3.1.0`, `v3.0.0-beta.2`
pub fn tag_ok(tag: &str) -> bool {
    tag.strip_prefix('v')
        .and_then(crate::semver::parse)
        .is_some_and(|v| format!("v{}", fmt_version(&v)) == tag)
}

fn fmt_version(v: &crate::semver::Version) -> String {
    match &v.pre {
        Some(p) => format!("{}.{}.{}-{p}", v.major, v.minor, v.patch),
        None => format!("{}.{}.{}", v.major, v.minor, v.patch),
    }
}

fn newer(a: &str, b: &str) -> bool {
    crate::semver::compare_str(a, b) == Some(std::cmp::Ordering::Greater)
}

/// Solo HTTPS, o HTTP verso questo computer (i test)
fn url_ok(u: &str) -> bool {
    if u.starts_with("https://") {
        return true;
    }
    ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"]
        .iter()
        .any(|p| u.starts_with(p))
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .user_agent(format!("kelbo/{}", crate::VERSION))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

/// Nome dell'archivio di una versione per un target
pub fn archive_name(tag: &str, target: &str) -> String {
    let ext = if target.contains("windows") {
        "zip"
    } else {
        "tar.gz"
    };
    format!("kelbo-{tag}-{target}.{ext}")
}

/// Le sezioni delle versioni fra `from` (esclusa) e `to` (compresa), dalla più recente
pub fn changelog_between(releases: &[Release], from: &str, to: &str) -> Option<String> {
    let mut picked: Vec<&Release> = releases
        .iter()
        .filter(|r| newer(&r.version, from) && !newer(&r.version, to))
        .collect();
    picked.sort_by(|a, b| {
        crate::semver::compare_str(&b.version, &a.version).unwrap_or(std::cmp::Ordering::Equal)
    });
    let text: Vec<String> = picked
        .iter()
        .take(30)
        .map(|r| {
            let date = r.published.get(..10).unwrap_or("");
            let head = if date.is_empty() {
                format!("## [{}]", r.version)
            } else {
                format!("## [{}] - {date}", r.version)
            };
            format!("{head}\n\n{}", r.body.trim()).trim().to_string()
        })
        .collect();
    if text.is_empty() {
        return None;
    }
    let all = text.join("\n\n");
    Some(crate::js::slice_utf16(&all, 60000))
}

/// Le righe `<sha256>  <file>` di SHA256SUMS
pub fn checksum_of(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, name) = l.trim().split_once(char::is_whitespace)?;
        let name = name.trim().trim_start_matches('*');
        (name == file && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

fn param(k: &str, v: impl Into<Value>) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert(k.into(), v.into());
    m
}

fn tail(s: &str) -> String {
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(2000)).collect()
}

impl Updater {
    pub fn new(home: PathBuf) -> Updater {
        let api = crate::env::var("UPDATE_URL").unwrap_or_else(|| RELEASES_API.into());
        let dir = std::env::current_exe()
            .ok()
            .and_then(|e| e.canonicalize().ok())
            .and_then(|e| e.parent().map(Path::to_path_buf));
        Updater {
            home,
            api: api.trim_end_matches('/').to_string(),
            dir,
            status: Mutex::new(json!({
                "checkedAt": null, "current": crate::VERSION, "latest": null, "tag": null,
                "available": false, "error": null,
            })),
            releases: Mutex::new(None),
            busy: AtomicBool::new(false),
        }
    }

    fn state_file(&self) -> PathBuf {
        self.home.join("self-update.json")
    }

    fn read_state(&self) -> Value {
        std::fs::read_to_string(self.state_file())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}))
    }

    fn write_state(&self, state: &Value) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.home)?;
        let text = serde_json::to_string_pretty(state).unwrap_or_default();
        let tmp = self.state_file().with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, self.state_file())
    }

    /// Il file `RELEASE` accanto all'eseguibile, se Kelbo viene da una release per questo target
    fn release_dir(&self) -> Option<(PathBuf, Value)> {
        let dir = self.dir.clone()?;
        let rel: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("RELEASE")).ok()?).ok()?;
        (rel["target"] == TARGET).then_some((dir, rel))
    }

    fn writable(dir: &Path) -> bool {
        let probe = dir.join(format!(".kelbo-write-{}", std::process::id()));
        let ok = std::fs::write(&probe, b"").is_ok();
        let _ = std::fs::remove_file(&probe);
        ok
    }

    /// Avvio: via quello che un aggiornamento interrotto o un ritorno indietro hanno lasciato
    pub fn cleanup(&self) {
        if let Some((dir, _)) = self.release_dir() {
            let _ = std::fs::remove_dir_all(dir.join(".staging"));
            let _ = std::fs::remove_dir_all(dir.join(".discard"));
        }
    }

    /// Le release pubblicate (non bozze; le pre-release solo se anche questa lo è)
    fn releases(&self, refresh: bool) -> Result<Vec<Release>, String> {
        if !refresh
            && let Some((at, list)) = self.releases.lock().expect("release").as_ref()
            && at.elapsed() < RELEASES_TTL
        {
            return Ok(list.clone());
        }
        let url = format!("{}/releases?per_page=50", self.api);
        if !url_ok(&url) {
            return Err(format!("indirizzo non ammesso: {url}"));
        }
        let mut res = agent(Duration::from_secs(20))
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(|e| e.to_string())?;
        if !res.status().is_success() {
            return Err(format!("HTTP {}", res.status().as_u16()));
        }
        let text = res
            .body_mut()
            .with_config()
            .limit(20 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| e.to_string())?;
        let data: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let pre_ok = crate::semver::parse(crate::VERSION).is_some_and(|v| v.pre.is_some());
        let mut list: Vec<Release> = data
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|r| r["draft"] != true && (pre_ok || r["prerelease"] != true))
            .filter_map(|r| {
                let tag = r["tag_name"].as_str()?.to_string();
                if !tag_ok(&tag) {
                    return None;
                }
                let assets = r["assets"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|a| {
                        Some((
                            a["name"].as_str()?.to_string(),
                            a["browser_download_url"].as_str()?.to_string(),
                        ))
                    })
                    .collect();
                Some(Release {
                    version: tag[1..].to_string(),
                    tag,
                    body: crate::js::string(r.get("body")),
                    published: crate::js::string(r.get("published_at")),
                    assets,
                })
            })
            .collect();
        list.sort_by(|a, b| {
            crate::semver::compare_str(&b.version, &a.version).unwrap_or(std::cmp::Ordering::Equal)
        });
        *self.releases.lock().expect("release") = Some((Instant::now(), list.clone()));
        Ok(list)
    }

    pub fn status(&self) -> Value {
        self.status.lock().expect("stato").clone()
    }

    /// Controllo della versione più recente
    pub fn check(&self) -> Value {
        let now = crate::install::now_iso();
        let mut st = self.status();
        st["checkedAt"] = json!(now);
        st["current"] = json!(crate::VERSION);
        if self.release_dir().is_none() {
            st["latest"] = Value::Null;
            st["tag"] = Value::Null;
            st["available"] = json!(false);
            st["error"] = json!("not_release");
        } else {
            match self.releases(true) {
                Ok(list) => {
                    let latest = list.first();
                    st["latest"] = latest.map(|r| json!(r.version)).unwrap_or(Value::Null);
                    st["tag"] = latest.map(|r| json!(r.tag)).unwrap_or(Value::Null);
                    st["available"] =
                        json!(latest.is_some_and(|r| newer(&r.version, crate::VERSION)));
                    st["error"] = Value::Null;
                    if let Some(o) = st.as_object_mut() {
                        o.remove("detail");
                    }
                }
                Err(e) => {
                    st["error"] = json!("unreachable");
                    st["detail"] = json!(crate::js::slice_utf16(&e, 500));
                }
            }
        }
        *self.status.lock().expect("stato") = st.clone();
        st
    }

    pub fn restart_info() -> Value {
        json!({ "managed": true, "service": under_service(), "name": "kelbo" })
    }

    pub fn info(&self) -> Value {
        let mut st = self.status();
        st["current"] = json!(crate::VERSION);
        let install = match self.release_dir() {
            Some((dir, _)) => json!({
                "release": true, "dir": dir.display().to_string(), "target": TARGET,
                "writable": Self::writable(&dir),
            }),
            None => json!({
                "release": false,
                "dir": self.dir.as_ref().map(|d| d.display().to_string()),
                "target": TARGET, "writable": false,
            }),
        };
        let previous = self
            .read_state()
            .get("previous")
            .and_then(|p| p.get("version"))
            .cloned()
            .filter(|_| {
                self.release_dir()
                    .is_some_and(|(d, _)| d.join(".previous").join("RELEASE").is_file())
            })
            .unwrap_or(Value::Null);
        st["install"] = install;
        st["previous"] = previous;
        st["restart"] = Self::restart_info();
        st
    }

    /// Novità fino a `tag` (predefinito: la più recente)
    pub fn changelog(&self, errors: &Errors, tag: Option<&str>) -> Result<Value, ApiError> {
        let st = self.status();
        let tag = tag
            .map(str::to_string)
            .or_else(|| st["tag"].as_str().map(str::to_string))
            .unwrap_or_default();
        if !tag_ok(&tag) {
            return Err(errors.error(
                StatusCode::BAD_REQUEST,
                "update_tag_invalid",
                param("tag", tag),
            ));
        }
        let list = self.releases(false).map_err(|e| {
            let mut p = param("tag", tag.clone());
            p.insert("output".into(), json!(tail(&e)));
            errors.error(StatusCode::BAD_GATEWAY, "update_fetch_failed", p)
        })?;
        let version = tag[1..].to_string();
        Ok(json!({
            "tag": tag, "version": version,
            "changelog": changelog_between(&list, crate::VERSION, &version),
        }))
    }

    fn ensure_updatable(&self, errors: &Errors) -> Result<PathBuf, ApiError> {
        let Some((dir, _)) = self.release_dir() else {
            return Err(errors.simple(StatusCode::CONFLICT, "update_not_release"));
        };
        if !Self::writable(&dir) {
            return Err(errors.error(
                StatusCode::CONFLICT,
                "update_not_writable",
                param("dir", dir.display().to_string()),
            ));
        }
        Ok(dir)
    }

    fn lock(&self, errors: &Errors) -> Result<Busy<'_>, ApiError> {
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err(errors.simple(StatusCode::CONFLICT, "update_busy"));
        }
        Ok(Busy(&self.busy))
    }

    /// Aggiornamento a `tag` (predefinito: la più recente). `step(key, params)` e `log(text)`
    /// per l'avanzamento
    pub fn update(
        &self,
        errors: &Errors,
        tag: Option<&str>,
        step: &dyn Fn(&str, Value),
        log: &dyn Fn(String),
    ) -> Result<Value, ApiError> {
        let _busy = self.lock(errors)?;
        let dir = self.ensure_updatable(errors)?;
        step("check", json!({}));
        let unreachable = |e: String| {
            errors.error(
                StatusCode::BAD_GATEWAY,
                "update_unreachable",
                param("output", tail(&e)),
            )
        };
        let list = self.releases(true).map_err(unreachable)?;
        let release = match tag {
            Some(t) => {
                if !tag_ok(t) {
                    return Err(errors.error(
                        StatusCode::BAD_REQUEST,
                        "update_tag_invalid",
                        param("tag", t),
                    ));
                }
                list.iter().find(|r| r.tag == t).cloned().ok_or_else(|| {
                    let mut p = param("tag", t);
                    p.insert("target".into(), json!(TARGET));
                    errors.error(StatusCode::NOT_FOUND, "update_asset_missing", p)
                })?
            }
            None => list
                .first()
                .cloned()
                .ok_or_else(|| errors.simple(StatusCode::NOT_FOUND, "update_none"))?,
        };
        if !newer(&release.version, crate::VERSION) {
            let mut p = param("version", release.version.clone());
            p.insert("current".into(), json!(crate::VERSION));
            return Err(errors.error(StatusCode::CONFLICT, "update_not_newer", p));
        }
        let name = archive_name(&release.tag, TARGET);
        let asset = |n: &str| {
            release
                .assets
                .iter()
                .find(|(a, _)| a == n)
                .map(|(_, u)| u.clone())
        };
        let (Some(archive_url), Some(sums_url)) = (asset(&name), asset("SHA256SUMS")) else {
            let mut p = param("tag", release.tag.clone());
            p.insert("target".into(), json!(TARGET));
            return Err(errors.error(StatusCode::NOT_FOUND, "update_asset_missing", p));
        };
        let staging = dir.join(".staging");
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::create_dir_all(&staging).map_err(|e| errors.internal(&e.to_string()))?;
        let fetch_failed = |e: String| {
            let mut p = param("tag", release.tag.clone());
            p.insert("output".into(), json!(tail(&e)));
            errors.error(StatusCode::BAD_GATEWAY, "update_fetch_failed", p)
        };

        step("fetch", json!({ "tag": release.tag }));
        let sums = String::from_utf8_lossy(
            &download(&sums_url, 1024 * 1024, &|_| {}).map_err(fetch_failed)?,
        )
        .into_owned();
        let file = staging.join(&name);
        let bytes = download(&archive_url, ARCHIVE_LIMIT, &|n| log(format!("{n}\n")))
            .map_err(fetch_failed)?;

        step("verify", json!({}));
        let expected = checksum_of(&sums, &name).ok_or_else(|| {
            errors.error(
                StatusCode::BAD_GATEWAY,
                "update_checksum",
                param("file", name.clone()),
            )
        })?;
        let got = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if got != expected {
            return Err(errors.error(
                StatusCode::BAD_GATEWAY,
                "update_checksum",
                param("file", name.clone()),
            ));
        }
        std::fs::write(&file, &bytes).map_err(|e| errors.internal(&e.to_string()))?;
        drop(bytes);

        step("extract", json!({}));
        let invalid = |e: String| {
            errors.error(
                StatusCode::BAD_GATEWAY,
                "update_archive_invalid",
                param("output", tail(&e)),
            )
        };
        let out = staging.join("new");
        extract(&file, &out).map_err(invalid)?;
        let top = out.join(name.trim_end_matches(".tar.gz").trim_end_matches(".zip"));
        let rel: Value = std::fs::read_to_string(top.join("RELEASE"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .ok_or_else(|| invalid("RELEASE mancante".into()))?;
        if rel["target"] != TARGET
            || rel["version"] != release.version.as_str()
            || !top.join(EXE).is_file()
        {
            return Err(invalid(format!("RELEASE non corrisponde: {rel}")));
        }

        step("install", json!({ "tag": release.tag }));
        swap(&dir, &top, &dir.join(".previous")).map_err(|e| {
            errors.error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "update_install_failed",
                param("output", tail(&e)),
            )
        })?;
        let _ = std::fs::remove_dir_all(&staging);
        let mut state = self.read_state();
        state["previous"] = json!({ "version": crate::VERSION, "at": crate::install::now_iso() });
        let _ = self.write_state(&state);
        {
            let mut st = self.status.lock().expect("stato");
            st["available"] = json!(false);
        }
        Ok(json!({
            "from": crate::VERSION, "to": release.version, "tag": release.tag,
            "restart": Self::restart_info(),
        }))
    }

    /// Ritorno alla versione di prima dell'ultimo aggiornamento
    pub fn rollback(&self, errors: &Errors, step: &dyn Fn(&str, Value)) -> Result<Value, ApiError> {
        let _busy = self.lock(errors)?;
        let dir = self.ensure_updatable(errors)?;
        let state = self.read_state();
        let prev = dir.join(".previous");
        let version = state["previous"]["version"].as_str().map(str::to_string);
        let (Some(version), true) = (version, prev.join("RELEASE").is_file()) else {
            return Err(errors.simple(StatusCode::NOT_FOUND, "update_no_previous"));
        };
        step("install", json!({ "tag": format!("v{version}") }));
        let discard = dir.join(".discard");
        let _ = std::fs::remove_dir_all(&discard);
        swap(&dir, &prev, &discard).map_err(|e| {
            errors.error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "update_install_failed",
                param("output", tail(&e)),
            )
        })?;
        let _ = std::fs::remove_dir_all(&prev);
        // su Windows l'eseguibile in uso non si cancella: lo toglie il prossimo avvio
        let _ = std::fs::remove_dir_all(&discard);
        let mut state = state;
        state["previous"] = Value::Null;
        let _ = self.write_state(&state);
        Ok(json!({ "from": crate::VERSION, "to": version, "restart": Self::restart_info() }))
    }
}

struct Busy<'a>(&'a AtomicBool);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn download(
    url: &str,
    limit: u64,
    progress: &dyn Fn(String),
) -> Result<Vec<u8>, String> {
    if !url_ok(url) {
        return Err(format!("indirizzo non ammesso: {url}"));
    }
    let mut res = agent(Duration::from_secs(600))
        .get(url)
        .call()
        .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("HTTP {} ({url})", res.status().as_u16()));
    }
    let mut reader = res.body_mut().with_config().limit(limit).reader();
    let mut out = Vec::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut next = 0usize;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        if out.len() >= next {
            progress(format!("{:.1} MB", out.len() as f64 / 1_048_576.0));
            next = out.len() + 5 * 1024 * 1024;
        }
    }
    Ok(out)
}

/// Archivio .tar.gz o .zip in `out` (mai fuori: i percorsi con ".." o assoluti sono rifiutati)
fn extract(file: &Path, out: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let f = std::fs::File::open(file).map_err(|e| e.to_string())?;
    if file.extension().is_some_and(|e| e == "zip") {
        let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
            let Some(rel) = entry.enclosed_name() else {
                return Err(format!("percorso non ammesso: {:?}", entry.name()));
            };
            let dest = out.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
                continue;
            }
            if let Some(p) = dest.parent() {
                std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let mut w = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(mode & 0o777));
            }
        }
        return Ok(());
    }
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(f));
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir() || kind.is_symlink()) {
            continue;
        }
        // unpack_in rifiuta ".." e i percorsi assoluti
        if !entry.unpack_in(out).map_err(|e| e.to_string())? {
            return Err(format!(
                "percorso non ammesso: {}",
                entry
                    .path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ));
        }
    }
    Ok(())
}

/// I file di una release in `dir` sostituiti con quelli di `from`; quelli di prima in `keep`.
/// A un errore a metà, tutto rimesso com'era.
fn swap(dir: &Path, from: &Path, keep: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(keep);
    std::fs::create_dir_all(keep).map_err(|e| e.to_string())?;
    let mut kept: Vec<&str> = vec![];
    let mut placed: Vec<&str> = vec![];
    let undo = |kept: &[&str], placed: &[&str]| {
        for n in placed {
            let _ = std::fs::rename(dir.join(n), from.join(n));
        }
        for n in kept {
            let _ = std::fs::rename(keep.join(n), dir.join(n));
        }
    };
    for n in MANAGED {
        if dir.join(n).symlink_metadata().is_ok() {
            if let Err(e) = std::fs::rename(dir.join(n), keep.join(n)) {
                undo(&kept, &placed);
                return Err(format!("{n}: {e}"));
            }
            kept.push(n);
        }
    }
    for n in MANAGED {
        if from.join(n).symlink_metadata().is_ok() {
            if let Err(e) = std::fs::rename(from.join(n), dir.join(n)) {
                undo(&kept, &placed);
                return Err(format!("{n}: {e}"));
            }
            placed.push(n);
        }
    }
    Ok(())
}

// ---- riavvio ----

static RESTART: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();
static RESTARTING: AtomicBool = AtomicBool::new(false);

/// La macchina è abbastanza scarica per un controllo degli aggiornamenti: CPU usata sotto il 50%
/// (media del carico per core su macOS e Linux, tempo non inattivo in 2 s su Windows)
pub fn system_idle() -> bool {
    cpu_busy().is_none_or(|b| b < 0.5)
}

#[cfg(unix)]
fn cpu_busy() -> Option<f64> {
    let mut avg = [0f64; 3];
    // SAFETY: getloadavg scrive al massimo 1 valore nel buffer di 3
    let n = unsafe { libc::getloadavg(avg.as_mut_ptr(), 1) };
    let cpus = std::thread::available_parallelism().ok()?.get() as f64;
    (n == 1).then(|| avg[0] / cpus)
}

#[cfg(windows)]
fn cpu_busy() -> Option<f64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    fn times() -> Option<(u64, u64)> {
        let z = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut idle, mut kernel, mut user) = (z, z, z);
        // SAFETY: tre FILETIME validi, scritti da GetSystemTimes
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        let v = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        // il tempo del kernel comprende quello inattivo
        (ok != 0).then(|| (v(idle), v(kernel) + v(user)))
    }
    let (i0, t0) = times()?;
    std::thread::sleep(std::time::Duration::from_secs(2));
    let (i1, t1) = times()?;
    let total = t1.checked_sub(t0).filter(|t| *t > 0)?;
    Some(1.0 - i1.saturating_sub(i0) as f64 / total as f64)
}

#[cfg(not(any(unix, windows)))]
fn cpu_busy() -> Option<f64> {
    None
}

fn notify() -> &'static tokio::sync::Notify {
    RESTART.get_or_init(tokio::sync::Notify::new)
}

/// Kelbo gira come servizio (`kelbo service install`): il riavvio lo fa il gestore dei servizi
/// (systemd, launchd) quando Kelbo esce. Su Windows la voce di avvio non riavvia: si rilancia.
pub fn under_service() -> bool {
    !cfg!(windows) && SERVICE.load(Ordering::SeqCst)
}

static SERVICE: AtomicBool = AtomicBool::new(false);

pub fn is_service() -> bool {
    SERVICE.load(Ordering::SeqCst)
}

/// `kelbo --service`: avviato dal servizio
pub fn set_service() {
    SERVICE.store(true, Ordering::SeqCst);
}

/// Chiesto dall'interfaccia: Kelbo si ferma come a un segnale (shutdown delle estensioni) e riparte
pub fn request_restart() {
    RESTARTING.store(true, Ordering::SeqCst);
    notify().notify_one();
}

pub async fn restart_requested() {
    notify().notified().await
}

pub fn restarting() -> bool {
    RESTARTING.load(Ordering::SeqCst)
}

/// Fuori da un servizio: un nuovo Kelbo con gli stessi argomenti, che aspetta la porta libera
pub fn relaunch() {
    if under_service() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1))
        .env("KELBO_RESTART_OF", std::process::id().to_string())
        .stdin(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        cmd.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    if let Err(e) = cmd.spawn() {
        eprintln!("kelbo: riavvio non riuscito: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn carico() {
        assert!(cpu_busy().is_some_and(|b| b >= 0.0));
    }

    #[test]
    fn tag() {
        assert!(tag_ok("v3.1.0"));
        assert!(tag_ok("v3.0.0-beta.2"));
        assert!(!tag_ok("3.1.0"));
        assert!(!tag_ok("v3.1"));
        assert!(!tag_ok("v3.1.0;rm"));
        assert!(!tag_ok("v03.1.0"));
    }

    #[test]
    fn indirizzi() {
        assert!(url_ok("https://api.github.com/x"));
        assert!(url_ok("http://127.0.0.1:4000/x"));
        assert!(!url_ok("http://example.com/x"));
        assert!(!url_ok("file:///etc/passwd"));
    }

    #[test]
    fn checksum() {
        let h = "a".repeat(64);
        let sums = format!(
            "{h}  kelbo-v3.1.0-x.tar.gz\n{}  *other.zip\n",
            "b".repeat(64)
        );
        assert_eq!(checksum_of(&sums, "kelbo-v3.1.0-x.tar.gz"), Some(h));
        assert_eq!(checksum_of(&sums, "other.zip"), Some("b".repeat(64)));
        assert_eq!(checksum_of(&sums, "nope"), None);
    }

    #[test]
    fn novita() {
        let r = |v: &str, body: &str| Release {
            tag: format!("v{v}"),
            version: v.into(),
            body: body.into(),
            published: "2027-01-02T10:00:00Z".into(),
            assets: vec![],
        };
        let list = vec![r("3.2.0", "due"), r("3.1.0", "uno"), r("3.0.0", "zero")];
        assert_eq!(
            changelog_between(&list, "3.0.0", "3.2.0").as_deref(),
            Some("## [3.2.0] - 2027-01-02\n\ndue\n\n## [3.1.0] - 2027-01-02\n\nuno")
        );
        assert_eq!(changelog_between(&list, "3.2.0", "3.2.0"), None);
        assert_eq!(
            archive_name("v3.1.0", "x86_64-pc-windows-msvc"),
            "kelbo-v3.1.0-x86_64-pc-windows-msvc.zip"
        );
    }

    #[test]
    fn sostituzione_e_ritorno() {
        let base = std::env::temp_dir().join(format!("kelbo-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, new) = (base.join("app"), base.join("new"));
        std::fs::create_dir_all(dir.join("extensions")).unwrap();
        std::fs::create_dir_all(new.join("extensions")).unwrap();
        std::fs::write(dir.join(EXE), "vecchio").unwrap();
        std::fs::write(dir.join("RELEASE"), "1").unwrap();
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        std::fs::write(new.join(EXE), "nuovo").unwrap();
        std::fs::write(new.join("RELEASE"), "2").unwrap();
        swap(&dir, &new, &dir.join(".previous")).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(EXE)).unwrap(), "nuovo");
        assert_eq!(
            std::fs::read_to_string(dir.join(".previous").join(EXE)).unwrap(),
            "vecchio"
        );
        assert!(dir.join("config.json").is_file());
        swap(&dir, &dir.join(".previous"), &dir.join(".discard")).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(EXE)).unwrap(), "vecchio");
        let _ = std::fs::remove_dir_all(&base);
    }
}
