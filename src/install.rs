//! Installazione delle estensioni da repository git, come `lib/ext-install.js` di Kelbo 2:
//! versioni dai tag semver, anteprima da un clone superficiale e parziale in una cartella di
//! staging, installazione atomica, lock file, versione precedente conservata, controllo degli
//! aggiornamenti, cataloghi. Stessi formati di Kelbo 2, ma file suoi nella cartella di Kelbo 3
//! (`~/.kelbo3/extensions.lock.json`, `~/.kelbo3/extensions`, `~/.kelbo3/backups`) e il catalogo
//! ufficiale di Kelbo 3 (extensions-rs), separato da quello di Kelbo 2 (kelbo-extensions).

use crate::errors::{ApiError, Errors};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const OFFICIAL_CATALOG: &str =
    "https://raw.githubusercontent.com/kelbodev/extensions-rs/main/index.json";
// Cataloghi ufficiali di Kelbo 2 (di adesso e di prima del passaggio a Kelbo): in una lista salvata
// (config.json copiato da Kelbo 2) diventano quello di Kelbo 3, che ha tutte le sue estensioni
const KELBO2_OFFICIAL_CATALOGS: [&str; 2] = [
    "https://raw.githubusercontent.com/kelbodev/kelbo-extensions/main/index.json",
    "https://raw.githubusercontent.com/codo82/devdock-extensions/main/index.json",
];
const KINDS: [&str; 4] = ["component", "provider", "theme", "addon"];
const GIT_TIMEOUT: Duration = Duration::from_secs(120);
const LS_REMOTE_TIMEOUT: Duration = Duration::from_secs(60);
const NPM_TIMEOUT: Duration = Duration::from_secs(600);
const PREVIEW_TTL: Duration = Duration::from_secs(30 * 60);
const CATALOG_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_COMPAT_TRIES: usize = 5;

fn params(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

pub fn code_ok(c: &str) -> bool {
    let b = c.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || *x == b'-')
}

// /^[A-Za-z0-9._-]+(\/[A-Za-z0-9._-]+)*$/
fn path_ok(p: &str) -> bool {
    !p.is_empty()
        && p.split('/').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
}

/// Repository delle estensioni installabili di Kelbo 3 (`installable/<codice>`)
pub const OFFICIAL_REPO: &str = "https://github.com/kelbodev/extensions-rs.git";

/// Il repository ufficiale delle estensioni di Kelbo 2 (anche con il nome di prima)?
pub fn is_kelbo2_official(url: &str) -> bool {
    let u = renamed_repo(url).to_ascii_lowercase();
    let u = u.trim_end_matches('/');
    let u = u.strip_suffix(".git").unwrap_or(u);
    [
        "https://github.com/kelbodev/kelbo-extensions",
        "git@github.com:kelbodev/kelbo-extensions",
        "ssh://git@github.com/kelbodev/kelbo-extensions",
    ]
    .contains(&u)
}

/// Da dove si aggiorna un'estensione installata: dal suo repository, ma un'estensione del
/// repository ufficiale di Kelbo 2 (copiata da ~/.kelbo alla prima partenza) si aggiorna da
/// quello di Kelbo 3, che ha tutte le estensioni di Kelbo 2 nella stessa cartella con il codice
pub fn update_source(code: &str, lock: &Value) -> Source {
    let repo = crate::js::string(lock.get("repo"));
    if is_kelbo2_official(&repo) && code_ok(code) {
        return Source::saved(OFFICIAL_REPO, Some(&format!("installable/{code}")));
    }
    Source::saved(&repo, lock.get("path").and_then(Value::as_str))
}

/// Repository ufficiale prima del passaggio a Kelbo: negli indirizzi salvati (lock file, elenco
/// delle installate) diventa kelbodev/kelbo-extensions
pub fn renamed_repo(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    for prefix in [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ] {
        if !lower.starts_with(prefix) {
            continue;
        }
        let rest = &lower[prefix.len()..];
        let Some(tail) = rest.strip_prefix("codo82/devdock-extensions") else {
            continue;
        };
        let (git, slash) = match tail {
            "" => ("", ""),
            "/" => ("", "/"),
            ".git" => (".git", ""),
            ".git/" => (".git", "/"),
            _ => continue,
        };
        let git = if git.is_empty() {
            ""
        } else {
            &url[url.len() - tail.len()..url.len() - tail.len() + 4]
        };
        return format!(
            "{}kelbodev/kelbo-extensions{git}{slash}",
            &url[..prefix.len()]
        );
    }
    url.to_string()
}

/// Cataloghi da usare: quelli salvati in config.json (extensions.catalogs) o quello ufficiale; i
/// cataloghi ufficiali di Kelbo 2 diventano quello di Kelbo 3 (una volta sola)
pub fn catalog_urls(saved: Option<&Value>) -> Vec<String> {
    match saved {
        Some(Value::Array(list)) => {
            let mut out: Vec<String> = Vec::new();
            for u in list {
                let mut u = crate::js::string_of(u);
                if KELBO2_OFFICIAL_CATALOGS.contains(&u.as_str()) {
                    u = OFFICIAL_CATALOG.to_string();
                }
                if !out.contains(&u) {
                    out.push(u);
                }
            }
            out
        }
        _ => vec![OFFICIAL_CATALOG.to_string()],
    }
}

// ---- comandi esterni ----

struct Failure {
    output: String,
    message: String,
}

/// Un comando con un tempo massimo, senza shell e senza prompt (valgono chiavi SSH e credential
/// helper); `on_output` riceve l'output mentre arriva
fn run(
    cmd: &str,
    args: &[&str],
    cwd: Option<&Path>,
    timeout: Duration,
    on_output: Option<&(dyn Fn(String) + Sync)>,
) -> Result<String, Failure> {
    let mut c = Command::new(cmd);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("npm_config_yes", "true");
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = c.spawn().map_err(|e| Failure {
        output: String::new(),
        message: format!("{cmd}: {e}"),
    })?;
    let collected = std::sync::Arc::new(Mutex::new((String::new(), String::new())));
    std::thread::scope(|scope| {
        let mut readers = Vec::new();
        for (is_err, pipe) in [
            (
                false,
                child
                    .stdout
                    .take()
                    .map(|p| Box::new(p) as Box<dyn Read + Send>),
            ),
            (
                true,
                child
                    .stderr
                    .take()
                    .map(|p| Box::new(p) as Box<dyn Read + Send>),
            ),
        ] {
            let Some(mut pipe) = pipe else { continue };
            let collected = collected.clone();
            readers.push(scope.spawn(move || {
                let mut buf = [0u8; 8192];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                    if let Some(f) = on_output {
                        f(text.clone());
                    }
                    let mut c = collected.lock().expect("output");
                    if is_err {
                        c.1.push_str(&text)
                    } else {
                        c.0.push_str(&text)
                    }
                }
            }));
        }
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => break None,
            }
        };
        for r in readers {
            let _ = r.join();
        }
        let (out, err) = collected.lock().expect("output").clone();
        match status {
            Some(s) if s.success() => Ok(out),
            Some(s) => Err(Failure {
                output: format!("{out}{err}").trim().to_string(),
                message: format!("Command failed: {cmd} {} ({s})", args.join(" ")),
            }),
            None => Err(Failure {
                output: format!("{out}{err}").trim().to_string(),
                message: format!("Command timed out: {cmd}"),
            }),
        }
    })
}

// git con i protocolli pericolosi spenti (ext::) e senza prompt
fn git(args: &[&str], cwd: Option<&Path>, timeout: Duration) -> Result<String, Failure> {
    let mut all = vec!["-c", "protocol.ext.allow=never"];
    all.extend_from_slice(args);
    run("git", &all, cwd, timeout, None)
}

fn tail(s: &str, n: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

// ---- sorgenti ----

#[derive(Clone, Debug)]
pub struct Source {
    pub repo: String,
    pub path: Option<String>,
}

impl Source {
    /// Da `{ repo, path }` salvato nel lock file
    pub fn saved(repo: &str, path: Option<&str>) -> Source {
        Source {
            repo: repo.to_string(),
            path: path.filter(|p| !p.is_empty()).map(str::to_string),
        }
    }
}

fn is_absolute(p: &str) -> bool {
    Path::new(p).is_absolute() || (cfg!(windows) && p.starts_with(['/', '\\']))
}

/// "https://host/repo.git#path=tools/ext" (o ssh, git@host:repo, file://, percorso locale) →
/// `{ repo, path }`; il frammento `#path=` indica la cartella dell'estensione nel repository
pub fn parse_source(
    errors: &Errors,
    input: &str,
    folder: Option<&str>,
) -> Result<Source, ApiError> {
    let mut text = input.trim().to_string();
    let mut sub = folder.map(str::to_string);
    if let Some(h) = text.find('#') {
        for (k, v) in form_urlencoded::parse(&text.as_bytes()[h + 1..]) {
            if k == "path" && !v.is_empty() {
                sub = Some(v.into_owned());
            }
        }
        text.truncate(h);
    }
    let sub = sub
        .map(|s| s.trim_matches('/').to_string())
        .filter(|s| !s.is_empty());
    let scheme_ok = ["http://", "https://", "ssh://", "git://", "file://"]
        .iter()
        .any(|p| text.starts_with(p) && text.len() > p.len());
    // /^[\w.-]+@[\w.-]+:\S+$/
    let scp_ok = text.split_once('@').is_some_and(|(user, rest)| {
        let word = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
        };
        word(user)
            && rest
                .split_once(':')
                .is_some_and(|(host, p)| word(host) && !p.is_empty())
    });
    let ok = crate::js::len(&text) <= 500
        && !text.chars().any(char::is_whitespace)
        && !text.starts_with('-')
        && (scheme_ok || scp_ok || is_absolute(&text));
    if !ok {
        return Err(errors.error(
            StatusCode::BAD_REQUEST,
            "ext_source_invalid",
            params(&[("source", json!(input))]),
        ));
    }
    if let Some(s) = &sub
        && (!path_ok(s) || s.split('/').any(|x| x == ".."))
    {
        return Err(errors.error(
            StatusCode::BAD_REQUEST,
            "ext_path_invalid",
            params(&[("path", json!(s))]),
        ));
    }
    Ok(Source {
        repo: text,
        path: sub,
    })
}

/// Prefisso dei tag: "v1.2.0" per un'estensione nella radice, "<codice>@1.2.0" in una cartella
fn tag_prefix(src: &Source, code: Option<&str>) -> String {
    match &src.path {
        Some(p) => format!(
            "{}@",
            code.map(str::to_string).unwrap_or_else(|| p
                .rsplit('/')
                .next()
                .unwrap_or(p)
                .to_string())
        ),
        None => String::new(),
    }
}

#[derive(Clone)]
struct Version {
    tag: String,
    version: String,
    object: String,
}

/// Tag di versione del repository, dal più recente
fn list_versions(
    errors: &Errors,
    src: &Source,
    code: Option<&str>,
) -> Result<Vec<Version>, ApiError> {
    let out = git(
        &["ls-remote", "--tags", "--refs", "--", &src.repo],
        None,
        LS_REMOTE_TIMEOUT,
    )
    .map_err(|e| git_error(errors, e, "ext_repo_unreachable"))?;
    let prefix = tag_prefix(src, code);
    let mut list = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        let Some((object, refname)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let refname = refname.trim_start();
        let hex = object.len() >= 40
            && object.len() <= 64
            && object
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
        let Some(tag) = refname
            .strip_prefix("refs/tags/")
            .filter(|t| hex && !t.is_empty())
        else {
            continue;
        };
        let version = if !prefix.is_empty() {
            tag.strip_prefix(&prefix).map(str::to_string)
        } else if !tag.contains('@') {
            Some(tag.strip_prefix('v').unwrap_or(tag).to_string())
        } else {
            None
        };
        if let Some(v) = version.filter(|v| crate::semver::valid(v)) {
            list.push(Version {
                tag: tag.to_string(),
                version: v,
                object: object.to_string(),
            });
        }
    }
    list.sort_by(|a, b| {
        crate::semver::compare_str(&b.version, &a.version).unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(list)
}

fn head_commit(errors: &Errors, src: &Source) -> Result<Option<String>, ApiError> {
    let out = git(
        &["ls-remote", "--", &src.repo, "HEAD"],
        None,
        LS_REMOTE_TIMEOUT,
    )
    .map_err(|e| git_error(errors, e, "ext_repo_unreachable"))?;
    Ok(out
        .split_whitespace()
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_string))
}

fn git_error(errors: &Errors, e: Failure, name: &str) -> ApiError {
    let out = if e.output.is_empty() {
        e.message
    } else {
        e.output
    };
    errors.error(
        StatusCode::BAD_GATEWAY,
        name,
        params(&[("output", json!(tail(&out, 2000)))]),
    )
}

fn has_npm_dependencies(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|p| p.get("dependencies")?.as_object().map(|o| !o.is_empty()))
        .unwrap_or(false)
}

/// Changelog della versione: le sezioni "## [x.y.z]" più recenti di quella installata
fn changelog_excerpt(ext_dir: &Path, from: Option<&str>) -> Option<String> {
    let text = std::fs::read_to_string(ext_dir.join("CHANGELOG.md")).ok()?;
    // split(/^(?=## )/m): le parti che iniziano con "## " all'inizio di una riga
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    for line in text.split_inclusive('\n') {
        if line.starts_with("## ") && !cur.is_empty() {
            parts.push(std::mem::take(&mut cur));
        }
        cur.push_str(line);
    }
    parts.push(cur);
    let mut picked: Vec<String> = Vec::new();
    for p in parts.iter().filter(|p| p.starts_with("## ")) {
        // /^## \[?v?(\d+\.\d+\.\d+[^\]\s]*)/
        let rest = &p[3..];
        let rest = rest.strip_prefix('[').unwrap_or(rest);
        let rest = rest.strip_prefix('v').unwrap_or(rest);
        let end = rest
            .find(|c: char| c == ']' || c.is_whitespace())
            .unwrap_or(rest.len());
        let cand = &rest[..end];
        let nums: Vec<&str> = cand.splitn(3, '.').collect();
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let third_ok = nums
            .get(2)
            .is_some_and(|t| t.bytes().next().is_some_and(|b| b.is_ascii_digit()));
        if nums.len() < 3 || !digits(nums[0]) || !digits(nums[1]) || !third_ok {
            continue;
        }
        if let Some(f) = from
            && crate::semver::valid(f)
            && crate::semver::compare_str(cand, f).is_some_and(|o| o != std::cmp::Ordering::Greater)
        {
            break;
        }
        picked.push(p.trim().to_string());
        if picked.len() >= 10 {
            break;
        }
    }
    if picked.is_empty() {
        return None;
    }
    let joined = picked.join("\n\n");
    Some(crate::js::slice_utf16(&joined, 20000))
}

// ---- lock file ----

pub struct Staged {
    id: String,
    dir: PathBuf,
    ext_dir: PathBuf,
    src: Source,
    commit: String,
    manifest: Value,
    tag: Option<String>,
    tag_object: Option<String>,
    created: Instant,
}

/// Stato dell'installatore: anteprime in staging, cache dei cataloghi, ultimo controllo degli
/// aggiornamenti
pub struct Installer {
    pub home: PathBuf,
    previews: Mutex<HashMap<String, Staged>>,
    catalogs: Mutex<HashMap<String, (Instant, Vec<Value>)>>,
    pub updates: Mutex<Value>,
}

/// L'avanzamento dell'installazione: `step(key)` e `log(text)`
pub trait Progress: Sync {
    fn step(&self, key: &str);
    fn log(&self, text: String);
}

impl Installer {
    pub fn new(home: PathBuf) -> Installer {
        Installer {
            home,
            previews: Mutex::new(HashMap::new()),
            catalogs: Mutex::new(HashMap::new()),
            updates: Mutex::new(json!({ "checkedAt": null, "extensions": {} })),
        }
    }

    fn installed_dir(&self) -> PathBuf {
        self.home.join("extensions")
    }
    fn staging_dir(&self) -> PathBuf {
        self.installed_dir().join(".staging")
    }
    fn backup_dir(&self) -> PathBuf {
        self.home.join("backups")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.home.join("extensions.lock.json")
    }

    pub fn read_lock(&self) -> Value {
        std::fs::read_to_string(self.lock_file())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(|v| v.is_object())
            .unwrap_or_else(|| json!({ "extensions": {} }))
    }

    fn write_lock(&self, lock: &Value) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.home)?;
        let file = self.lock_file();
        let tmp = PathBuf::from(format!("{}.{}.tmp", file.display(), std::process::id()));
        std::fs::write(&tmp, crate::js::stringify_pretty(lock))?;
        std::fs::rename(&tmp, &file)
    }

    /// Le voci del lock file `{ codice: voce }`
    pub fn locked(&self) -> Map<String, Value> {
        self.read_lock()["extensions"]
            .as_object()
            .cloned()
            .unwrap_or_default()
    }

    /// All'avvio: indirizzi del repository ufficiale di prima riscritti nel lock file (anche
    /// quelli della versione precedente, per il ritorno indietro)
    pub fn migrate_legacy_repos(&self) -> std::io::Result<usize> {
        let mut lock = self.read_lock();
        let mut changed = 0;
        if let Some(exts) = lock.get_mut("extensions").and_then(Value::as_object_mut) {
            for e in exts.values_mut() {
                for entry in [Some(&mut *e)].into_iter().flatten() {
                    if let Some(r) = entry.get("repo").and_then(Value::as_str) {
                        let next = renamed_repo(r);
                        if next != r {
                            entry["repo"] = json!(next);
                            changed += 1;
                        }
                    }
                    if let Some(prev) = entry.get_mut("previous").filter(|p| p.is_object())
                        && let Some(r) = prev.get("repo").and_then(Value::as_str)
                    {
                        let next = renamed_repo(r);
                        if next != r {
                            prev["repo"] = json!(next);
                            changed += 1;
                        }
                    }
                }
            }
        }
        if changed > 0 {
            self.write_lock(&lock)?;
        }
        Ok(changed)
    }

    pub fn has_backup(&self, code: &str) -> bool {
        code_ok(code) && self.backup_dir().join(code).exists()
    }

    fn cleanup_previews(&self) {
        let mut p = self.previews.lock().expect("anteprime");
        p.retain(|_, s| {
            let keep = s.created.elapsed() < PREVIEW_TTL;
            if !keep {
                let _ = std::fs::remove_dir_all(&s.dir);
            }
            keep
        });
    }

    /// Clone superficiale e parziale della sola cartella dell'estensione, al tag (o al ramo
    /// predefinito), in una cartella di staging; legge e controlla il manifest
    fn stage(
        &self,
        errors: &Errors,
        src: &Source,
        reference: Option<&str>,
    ) -> Result<Staged, ApiError> {
        self.cleanup_previews();
        let mut b = [0u8; 8];
        rand::fill(&mut b[..]);
        let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let dir = self.staging_dir().join(&id);
        std::fs::create_dir_all(&dir).map_err(|e| errors.internal(&e.to_string()))?;
        let result = (|| {
            let repo_dir = dir.join("repo");
            let repo_s = repo_dir.to_string_lossy().into_owned();
            let mut args = vec!["clone", "--quiet", "--depth", "1", "--filter=blob:none"];
            if src.path.is_some() {
                args.push("--sparse");
            }
            if let Some(r) = reference {
                args.extend(["--branch", r]);
            }
            args.extend(["--", &src.repo, &repo_s]);
            git(&args, None, GIT_TIMEOUT).map_err(|e| git_error(errors, e, "ext_clone_failed"))?;
            if let Some(p) = &src.path {
                git(
                    &["-C", &repo_s, "sparse-checkout", "set", "--", p],
                    None,
                    GIT_TIMEOUT,
                )
                .map_err(|e| git_error(errors, e, "ext_clone_failed"))?;
            }
            let commit = git(&["-C", &repo_s, "rev-parse", "HEAD"], None, GIT_TIMEOUT)
                .map_err(|e| git_error(errors, e, "git_failed"))?
                .trim()
                .to_string();
            let ext_dir = match &src.path {
                Some(p) => repo_dir.join(p),
                None => repo_dir.clone(),
            };
            let raw: Value = std::fs::read_to_string(ext_dir.join("setting.json"))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .ok_or_else(|| {
                    errors.error(
                        StatusCode::BAD_REQUEST,
                        "ext_no_manifest",
                        params(&[(
                            "path",
                            json!(src.path.clone().unwrap_or_else(|| "/".into())),
                        )]),
                    )
                })?;
            let code = raw.get("code").and_then(Value::as_str).unwrap_or("");
            if !code_ok(code) {
                return Err(errors.error(
                    StatusCode::BAD_REQUEST,
                    "ext_manifest_invalid",
                    params(&[("error", json!("code"))]),
                ));
            }
            let manifest = crate::manifest::validate(&raw, code).map_err(|e| {
                errors.error(
                    StatusCode::BAD_REQUEST,
                    "ext_manifest_invalid",
                    params(&[("error", json!(e))]),
                )
            })?;
            Ok(Staged {
                id: id.clone(),
                dir: dir.clone(),
                ext_dir,
                src: src.clone(),
                commit,
                manifest,
                tag: None,
                tag_object: None,
                created: Instant::now(),
            })
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        result
    }

    /// Anteprima di un'estensione: versioni (tag), la più recente compatibile (o quella chiesta),
    /// manifest, dipendenze, changelog. `known`: estensioni presenti (codice → { version, source })
    pub fn preview(
        &self,
        errors: &Errors,
        src: Source,
        tag: Option<&str>,
        code: Option<&str>,
        known: &Map<String, Value>,
        catalog: &[Value],
    ) -> Result<Value, ApiError> {
        // le versioni si confrontano con il contratto delle estensioni (Kelbo 2)
        let core_version = crate::extensions::contract_version();
        let versions = list_versions(errors, &src, code)?;
        let (mut staged, chosen) = if let Some(t) = tag {
            let Some(v) = versions.iter().find(|v| v.tag == t) else {
                return Err(errors.error(
                    StatusCode::NOT_FOUND,
                    "ext_tag_not_found",
                    params(&[("tag", json!(t))]),
                ));
            };
            (self.stage(errors, &src, Some(&v.tag))?, Some(v.clone()))
        } else if !versions.is_empty() {
            // la più recente compatibile con questa versione di Kelbo (al massimo qualche tentativo)
            let tries = versions.len().min(MAX_COMPAT_TRIES);
            let mut found = None;
            for (i, v) in versions.iter().take(tries).enumerate() {
                let s = self.stage(errors, &src, Some(&v.tag))?;
                if crate::extensions::compatible(&s.manifest) || i == tries - 1 {
                    found = Some((s, Some(v.clone())));
                    break;
                }
                let _ = std::fs::remove_dir_all(&s.dir);
            }
            found.expect("almeno un tentativo")
        } else {
            (self.stage(errors, &src, None)?, None) // nessun tag: ramo predefinito
        };
        let m = staged.manifest.clone();
        let m_code = crate::js::string(m.get("code"));
        if let Some(c) = code
            && m_code != c
        {
            let _ = std::fs::remove_dir_all(&staged.dir);
            return Err(errors.error(
                StatusCode::BAD_REQUEST,
                "ext_code_mismatch",
                params(&[("expected", json!(c)), ("found", json!(m_code))]),
            ));
        }
        staged.tag = chosen.as_ref().map(|v| v.tag.clone());
        staged.tag_object = chosen.as_ref().map(|v| v.object.clone());
        let installed = known.get(&m_code).cloned();
        let deps: Vec<Value> = m["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| {
                let dc = crate::js::string(d.get("code"));
                let in_catalog = catalog.iter().find(|c| c["code"] == json!(dc));
                json!({
                    "code": dc, "required": d["required"], "installed": known.contains_key(&dc),
                    "available": in_catalog.map(|c| json!({ "repo": c["repo"], "path": c.get("path").filter(|p| !p.is_null()).cloned().unwrap_or(Value::Null) })).unwrap_or(Value::Null),
                })
            })
            .collect();
        let missing: Vec<Value> = deps
            .iter()
            .filter(|d| d["required"] == true && d["installed"] == false)
            .map(|d| d["code"].clone())
            .collect();
        let range = crate::js::string(m.get("kelbo"));
        let or_null = |k: &str| {
            if crate::js::truthy(m.get(k)) {
                m[k].clone()
            } else {
                Value::Null
            }
        };
        let from = installed
            .as_ref()
            .and_then(|i| i["version"].as_str().map(str::to_string));
        let out = json!({
            "id": staged.id, "repo": src.repo, "path": src.path, "tag": staged.tag, "commit": staged.commit,
            "code": m_code, "name": m["name"],
            "description": if crate::js::truthy(m.get("description")) { m["description"].clone() } else { json!("") },
            "version": m["version"], "kelbo": range, "devdock": range,
            "icon": or_null("icon"), "color": m.get("color").cloned().unwrap_or(Value::Null),
            "compatible": crate::extensions::compatible(&m), "coreVersion": core_version,
            "versions": versions.iter().map(|v| json!({ "tag": v.tag, "version": v.version })).collect::<Vec<_>>(),
            "dependencies": deps,
            "missing": missing,
            "installed": installed.as_ref().map(|i| json!({ "version": i["version"], "source": i["source"] })).unwrap_or(Value::Null),
            "builtin": installed.as_ref().is_some_and(|i| i["source"] == "builtin"),
            "changelog": changelog_excerpt(&staged.ext_dir, from.as_deref()),
            "hasNpmDependencies": has_npm_dependencies(&staged.ext_dir),
            "reloadable": m["reloadable"] != false,
        });
        self.previews
            .lock()
            .expect("anteprime")
            .insert(staged.id.clone(), staged);
        Ok(out)
    }

    /// Dall'anteprima alla cartella delle installate: dipendenze npm (senza script), copia senza
    /// .git, spostamento atomico; la versione presente va nei backup (una sola per estensione).
    /// Nessuna traccia se qualcosa fallisce.
    pub fn install(
        &self,
        errors: &Errors,
        id: &str,
        progress: &dyn Progress,
        before_move: &dyn Fn(&str) -> Result<(), ApiError>,
    ) -> Result<Value, ApiError> {
        let Some(p) = self.previews.lock().expect("anteprime").remove(id) else {
            return Err(errors.simple(StatusCode::NOT_FOUND, "ext_preview_expired"));
        };
        let code = crate::js::string(p.manifest.get("code"));
        let result = (|| {
            before_move(&code)?;
            let installed = self.installed_dir();
            let target = installed.join(&code);
            let tmp = installed.join(format!(".tmp-{code}-{}", p.id));
            let io = |e: std::io::Error| errors.internal(&e.to_string());
            let inner = (|| {
                if has_npm_dependencies(&p.ext_dir) {
                    progress.step("npm");
                    let log = |t: String| progress.log(t);
                    run(
                        if cfg!(windows) { "npm.cmd" } else { "npm" },
                        &[
                            "install",
                            "--omit=dev",
                            "--ignore-scripts",
                            "--no-audit",
                            "--no-fund",
                            "--no-package-lock",
                            "--workspaces=false",
                        ],
                        Some(&p.ext_dir),
                        NPM_TIMEOUT,
                        Some(&log),
                    )
                    .map_err(|e| {
                        let out = if e.output.is_empty() {
                            e.message
                        } else {
                            e.output
                        };
                        errors.error(
                            StatusCode::BAD_GATEWAY,
                            "ext_npm_failed",
                            params(&[("output", json!(tail(&out, 2000)))]),
                        )
                    })?;
                }
                if let Some(name) = crate::process::executable(&p.manifest) {
                    progress.step("binary");
                    let log = |t: String| progress.log(t);
                    fetch_executable(errors, &p, &name, &log)?;
                }
                progress.step("copy");
                std::fs::create_dir_all(&installed).map_err(io)?;
                copy_dir(&p.ext_dir, &tmp).map_err(io)?;
                let mut lock = self.read_lock();
                let prev = lock["extensions"].get(&code).cloned();
                if target.exists() || is_link(&target) {
                    std::fs::create_dir_all(self.backup_dir()).map_err(io)?;
                    let backup = self.backup_dir().join(&code);
                    remove_all(&backup);
                    std::fs::rename(&target, &backup).map_err(io)?;
                }
                std::fs::rename(&tmp, &target).map_err(io)?;
                let mut entry = Map::new();
                entry.insert("repo".into(), json!(p.src.repo));
                if let Some(path) = &p.src.path {
                    entry.insert("path".into(), json!(path));
                }
                entry.insert("tag".into(), json!(p.tag));
                entry.insert("version".into(), p.manifest["version"].clone());
                entry.insert("commit".into(), json!(p.commit));
                entry.insert("tagObject".into(), json!(p.tag_object));
                entry.insert("installedAt".into(), json!(now_iso()));
                if let Some(pr) = &prev {
                    entry.insert("previous".into(), previous_of(pr));
                }
                if !lock["extensions"].is_object() {
                    lock["extensions"] = json!({});
                }
                lock["extensions"][&code] = Value::Object(entry);
                self.write_lock(&lock).map_err(io)?;
                progress.step("done");
                Ok(json!({
                    "code": code, "version": p.manifest["version"], "tag": p.tag,
                    "previous": prev.as_ref().map(|x| x["version"].clone()).unwrap_or(Value::Null),
                }))
            })();
            if inner.is_err() {
                remove_all(&tmp);
            }
            inner
        })();
        remove_all(&p.dir);
        result
    }

    /// Rimuove un'estensione installata (cartella, backup, voce del lock)
    pub fn remove(&self, errors: &Errors, code: &str) -> Result<(), ApiError> {
        if !code_ok(code) {
            return Err(errors.simple(StatusCode::BAD_REQUEST, "ext_code_invalid"));
        }
        let target = self.installed_dir().join(code);
        if !target.exists() && !is_link(&target) {
            return Err(errors.error(
                StatusCode::NOT_FOUND,
                "ext_not_installed",
                params(&[("code", json!(code))]),
            ));
        }
        remove_all(&target);
        remove_all(&self.backup_dir().join(code));
        let mut lock = self.read_lock();
        if let Some(o) = lock.get_mut("extensions").and_then(Value::as_object_mut) {
            o.remove(code);
        }
        self.write_lock(&lock)
            .map_err(|e| errors.internal(&e.to_string()))
    }

    /// Torna alla versione precedente (scambio con il backup)
    pub fn restore(&self, errors: &Errors, code: &str) -> Result<Value, ApiError> {
        if !code_ok(code) {
            return Err(errors.simple(StatusCode::BAD_REQUEST, "ext_code_invalid"));
        }
        let io = |e: std::io::Error| errors.internal(&e.to_string());
        let backup = self.backup_dir().join(code);
        let target = self.installed_dir().join(code);
        if !backup.exists() {
            return Err(errors.error(
                StatusCode::NOT_FOUND,
                "ext_no_backup",
                params(&[("code", json!(code))]),
            ));
        }
        let swap = self.backup_dir().join(format!(".swap-{code}"));
        remove_all(&swap);
        if target.exists() {
            std::fs::rename(&target, &swap).map_err(io)?;
        }
        std::fs::rename(&backup, &target).map_err(io)?;
        if swap.exists() {
            std::fs::rename(&swap, &backup).map_err(io)?;
        }
        let mut lock = self.read_lock();
        let cur = lock["extensions"].get(code).cloned();
        if let Some(cur) = cur
            .as_ref()
            .filter(|c| c.get("previous").is_some_and(Value::is_object))
        {
            let mut entry = cur["previous"].as_object().cloned().unwrap_or_default();
            entry.insert("installedAt".into(), json!(now_iso()));
            entry.insert("previous".into(), previous_of(cur));
            lock["extensions"][code] = Value::Object(entry);
            self.write_lock(&lock).map_err(io)?;
        }
        Ok(lock["extensions"].get(code).cloned().unwrap_or(Value::Null))
    }

    /// Per ogni estensione installata da git: versione più recente dei tag, tag spostato
    /// (stesso nome, altro commit) o, senza tag, un commit nuovo sul ramo predefinito
    pub fn check_updates(&self, errors: &Errors, only: Option<&[String]>) -> Value {
        let mut out = Map::new();
        for (code, e) in self.locked() {
            if only.is_some_and(|o| !o.contains(&code)) {
                continue;
            }
            let src = update_source(&code, &e);
            let current = e.get("version").cloned().unwrap_or(Value::Null);
            let r: Result<Value, ApiError> = (|| {
                if !crate::js::truthy(e.get("tag")) {
                    let head = head_commit(errors, &src)?;
                    let available = head.as_ref().is_some_and(|h| {
                        Some(h.as_str()) != e.get("commit").and_then(Value::as_str)
                    });
                    return Ok(
                        json!({ "current": current, "latest": null, "available": available, "untagged": true }),
                    );
                }
                let tag = crate::js::string(e.get("tag"));
                let versions = list_versions(errors, &src, Some(&code))?;
                let latest = versions.first();
                let same = versions.iter().find(|v| v.tag == tag);
                let cur = crate::js::string(Some(&current));
                let available = latest.is_some_and(|l| {
                    crate::semver::compare_str(&l.version, &cur)
                        == Some(std::cmp::Ordering::Greater)
                });
                let tag_object = e
                    .get("tagObject")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                Ok(json!({
                    "current": current, "latest": latest.map(|l| l.version.clone()), "tag": latest.map(|l| l.tag.clone()),
                    "available": available,
                    "moved": same.is_some_and(|s| tag_object.is_some_and(|t| s.object != t)),
                    "missing": same.is_none(),
                }))
            })();
            out.insert(
                code,
                r.unwrap_or_else(|err| json!({ "current": current, "error": err.message })),
            );
        }
        json!({ "checkedAt": now_iso(), "extensions": out })
    }

    fn fetch_catalog(&self, url: &str) -> Result<Vec<Value>, String> {
        if let Some((at, data)) = self.catalogs.lock().expect("cataloghi").get(url)
            && at.elapsed() < CATALOG_TTL
        {
            return Ok(data.clone());
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            // i certificati del sistema (anche quelli di un proxy aziendale)
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .into();
        let mut res = agent
            .get(url)
            .header("Accept", "application/json")
            .call()
            .map_err(|e| e.to_string())?;
        let status = res.status();
        if !status.is_success() {
            return Err(format!("HTTP {}", status.as_u16()));
        }
        let text = res
            .body_mut()
            .with_config()
            .limit(20 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| e.to_string())?;
        let json: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let list = match &json {
            Value::Array(a) => a.clone(),
            other => match other.get("extensions") {
                Some(Value::Array(a)) => a.clone(),
                _ => return Err("extensions mancante".into()),
            },
        };
        let text = |e: &Value, k: &str| {
            e.get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let data: Vec<Value> = list
            .iter()
            .filter(|e| {
                e.get("code").and_then(Value::as_str).is_some_and(code_ok)
                    && e.get("repo").is_some_and(Value::is_string)
                    && match e.get("path") {
                        None | Some(Value::Null) => true,
                        Some(Value::String(p)) => path_ok(p),
                        _ => false,
                    }
            })
            .take(500)
            .map(|e| {
                let code = crate::js::string(e.get("code"));
                let mut kinds: Vec<String> = Vec::new();
                for k in e.get("kinds").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(k) = k.as_str().filter(|k| KINDS.contains(k))
                        && !kinds.iter().any(|x| x == k)
                    {
                        kinds.push(k.to_string());
                    }
                }
                let mut o = Map::new();
                o.insert("code".into(), json!(code));
                o.insert("name".into(), json!(text(e, "name").unwrap_or_else(|| code.clone())));
                o.insert("description".into(), json!(text(e, "description").unwrap_or_default()));
                o.insert("repo".into(), e["repo"].clone());
                o.insert("path".into(), json!(text(e, "path")));
                o.insert("icon".into(), e.get("icon").and_then(Value::as_str).map(|s| json!(crate::js::slice_utf16(s, 40))).unwrap_or(Value::Null));
                o.insert("version".into(), e.get("version").filter(|v| v.is_string()).cloned().unwrap_or(Value::Null));
                o.insert("kinds".into(), json!(kinds));
                // addon: un host o una lista di host (add-on di più estensioni)
                let raw: Vec<Value> = match e.get("addon") {
                    Some(Value::Array(a)) => a.clone(),
                    Some(v) if crate::js::truthy(Some(v)) => vec![v.clone()],
                    _ => vec![],
                };
                let parts: Vec<Value> = raw
                    .iter()
                    .take(8)
                    .filter(|a| a.get("host").and_then(Value::as_str).is_some_and(code_ok) && a.get("version").is_some_and(Value::is_string))
                    .map(|a| json!({ "host": a["host"], "version": crate::js::slice_utf16(a["version"].as_str().unwrap_or(""), 60), "optional": a.get("optional") == Some(&json!(true)) }))
                    .collect();
                if let Some(first) = parts.first() {
                    o.insert("addon".into(), first.clone());
                    o.insert("addons".into(), json!(parts));
                }
                Value::Object(o)
            })
            .collect();
        self.catalogs
            .lock()
            .expect("cataloghi")
            .insert(url.to_string(), (Instant::now(), data.clone()));
        Ok(data)
    }

    /// Tutti i cataloghi configurati: `{ catalogs: [{ url, ok, error, count }], extensions }`
    pub fn catalogs(&self, urls: &[String], refresh: bool) -> Value {
        if refresh {
            self.catalogs.lock().expect("cataloghi").clear();
        }
        let results: Vec<(String, Result<Vec<Value>, String>)> = std::thread::scope(|s| {
            let handles: Vec<_> = urls
                .iter()
                .map(|u| (u.clone(), s.spawn(move || self.fetch_catalog(u))))
                .collect();
            handles
                .into_iter()
                .map(|(u, h)| (u, h.join().unwrap_or_else(|_| Err("panic".into()))))
                .collect()
        });
        let mut seen = std::collections::HashSet::new();
        let mut exts = Vec::new();
        for (url, r) in &results {
            for e in r.as_ref().map(Vec::as_slice).unwrap_or(&[]) {
                let code = crate::js::string(e.get("code"));
                if seen.insert(code) {
                    let mut e = e.clone();
                    e["catalog"] = json!(url);
                    exts.push(e);
                }
            }
        }
        json!({
            "catalogs": results.iter().map(|(url, r)| json!({
                "url": url, "ok": r.is_ok(), "error": r.as_ref().err(), "count": r.as_ref().map_or(0, Vec::len),
            })).collect::<Vec<_>>(),
            "extensions": exts,
        })
    }
}

/// Nome dell'asset dell'eseguibile di un'estensione per questo target: `<name>-<target>[.exe]`
pub fn executable_asset(name: &str, target: &str) -> String {
    if target.contains("windows") {
        format!("{name}-{target}.exe")
    } else {
        format!("{name}-{target}")
    }
}

/// Indirizzo dei file della release di un tag: `KELBO_EXT_ASSETS_URL/<tag>` (test, mirror) o la
/// release GitHub del repository (`https://github.com/<owner>/<repo>/releases/download/<tag>`)
pub fn release_assets_url(repo: &str, tag: &str) -> Option<String> {
    let enc: String = tag
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    if let Ok(base) = std::env::var("KELBO_EXT_ASSETS_URL")
        && !base.is_empty()
    {
        return Some(format!("{}/{enc}", base.trim_end_matches('/')));
    }
    let repo = renamed_repo(repo);
    let rest = repo
        .strip_prefix("https://github.com/")
        .or_else(|| repo.strip_prefix("git@github.com:"))
        .or_else(|| repo.strip_prefix("ssh://git@github.com/"))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let ok = |x: &str| {
        !x.is_empty()
            && !x.starts_with('.')
            && x.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    (ok(owner) && ok(name))
        .then(|| format!("https://github.com/{owner}/{name}/releases/download/{enc}"))
}

/// L'eseguibile di un'estensione in Rust (`backend.executable`) in `bin/` della cartella in staging:
/// già presente (cartella locale, repository che lo contiene) o scaricato per questo target dalla
/// release del tag, controllato con `SHA256SUMS` della stessa release
fn fetch_executable(
    errors: &Errors,
    p: &Staged,
    name: &str,
    log: &dyn Fn(String),
) -> Result<(), ApiError> {
    let Some(file) = crate::process::path_of(&p.ext_dir, name) else {
        return Err(errors.error(
            StatusCode::BAD_REQUEST,
            "ext_manifest_invalid",
            params(&[("error", json!("backend.executable"))]),
        ));
    };
    if file.is_file() {
        return Ok(());
    }
    let target = crate::update::TARGET;
    let asset = executable_asset(name, target);
    let unavailable = || {
        errors.error(
            StatusCode::NOT_FOUND,
            "ext_binary_unavailable",
            params(&[("file", json!(asset)), ("target", json!(target))]),
        )
    };
    let Some(tag) = &p.tag else {
        return Err(unavailable());
    };
    let Some(base) = release_assets_url(&p.src.repo, tag) else {
        return Err(unavailable());
    };
    let failed = |e: String| {
        errors.error(
            StatusCode::BAD_GATEWAY,
            "ext_binary_failed",
            params(&[("file", json!(asset)), ("error", json!(tail(&e, 500)))]),
        )
    };
    let sums = crate::update::download(&format!("{base}/SHA256SUMS"), 1 << 20, &|_| {})
        .map_err(|e| failed(format!("SHA256SUMS: {e}")))?;
    let Some(expected) = crate::update::checksum_of(&String::from_utf8_lossy(&sums), &asset) else {
        return Err(unavailable());
    };
    log(asset.clone());
    let bytes = crate::update::download(&format!("{base}/{asset}"), 512 << 20, &|t| log(t))
        .map_err(failed)?;
    use sha2::{Digest, Sha256};
    let got: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if got != expected {
        return Err(failed(format!("checksum {got} ≠ {expected}")));
    }
    let io = |e: std::io::Error| errors.internal(&e.to_string());
    std::fs::create_dir_all(file.parent().expect("bin")).map_err(io)?;
    std::fs::write(&file, &bytes).map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).map_err(io)?;
    }
    Ok(())
}

fn previous_of(e: &Value) -> Value {
    let mut p = Map::new();
    for k in ["repo", "path", "tag", "version", "commit", "tagObject"] {
        // JSON.stringify toglie i campi undefined (path di un'estensione nella radice)
        if let Some(v) = e.get(k) {
            p.insert(k.into(), v.clone());
        }
    }
    Value::Object(p)
}

fn is_link(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

fn remove_all(p: &Path) {
    if is_link(p) || p.is_file() {
        let _ = std::fs::remove_file(p);
    } else if p.exists() {
        let _ = std::fs::remove_dir_all(p);
    }
}

/// Copia ricorsiva senza le cartelle `.git` (i link simbolici restano link)
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        let ft = entry.file_type()?;
        if ft.is_dir() {
            copy_dir(&src, &dst)?;
        } else if ft.is_symlink() {
            let target = std::fs::read_link(&src)?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &dst)?;
            #[cfg(windows)]
            {
                if src.is_dir() {
                    std::os::windows::fs::symlink_dir(&target, &dst)?;
                } else {
                    std::os::windows::fs::symlink_file(&target, &dst)?;
                }
            }
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// `new Date().toISOString()`
pub fn now_iso() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let (secs, ms) = (d.as_secs() as i64, d.subsec_millis());
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // giorni dal 1970 → data civile (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorgenti() {
        let e = Errors::core();
        let s = parse_source(&e, "https://h/r.git#path=tools/x/", None).unwrap();
        assert_eq!(
            (s.repo.as_str(), s.path.as_deref()),
            ("https://h/r.git", Some("tools/x"))
        );
        assert!(parse_source(&e, "git@github.com:a/b.git", None).is_ok());
        assert!(parse_source(&e, "--upload-pack=x", None).is_err());
        assert!(parse_source(&e, "relative/dir", None).is_err());
        assert_eq!(
            parse_source(&e, "https://h/r", Some("../x"))
                .unwrap_err()
                .code,
            "core.ext_path_invalid"
        );
        assert_eq!(
            renamed_repo("https://github.com/codo82/devdock-extensions.git"),
            "https://github.com/kelbodev/kelbo-extensions.git"
        );
        assert_eq!(
            renamed_repo("https://github.com/other/x"),
            "https://github.com/other/x"
        );
        // le estensioni copiate da Kelbo 2 si aggiornano dal repository di Kelbo 3
        for repo in [
            "https://github.com/kelbodev/kelbo-extensions.git",
            "https://github.com/codo82/devdock-extensions",
            "git@github.com:kelbodev/kelbo-extensions.git",
        ] {
            let s = update_source("editor", &json!({ "repo": repo, "path": "editor" }));
            assert_eq!(
                (s.repo.as_str(), s.path.as_deref()),
                (OFFICIAL_REPO, Some("installable/editor")),
                "{repo}"
            );
        }
        let s = update_source(
            "mine",
            &json!({ "repo": "https://github.com/other/x", "path": "a" }),
        );
        assert_eq!(
            (s.repo.as_str(), s.path.as_deref()),
            ("https://github.com/other/x", Some("a"))
        );
        let s = update_source(
            "../x",
            &json!({ "repo": "https://github.com/kelbodev/kelbo-extensions" }),
        );
        assert_eq!(s.repo, "https://github.com/kelbodev/kelbo-extensions");
        assert_eq!(
            catalog_urls(Some(&json!([KELBO2_OFFICIAL_CATALOGS[1], "http://x"]))),
            vec![OFFICIAL_CATALOG, "http://x"]
        );
        // Kelbo 2 (config.json copiato): il suo catalogo diventa quello di Kelbo 3, una volta sola
        assert_eq!(
            catalog_urls(Some(&json!([
                KELBO2_OFFICIAL_CATALOGS[0],
                "http://x",
                OFFICIAL_CATALOG
            ]))),
            vec![OFFICIAL_CATALOG, "http://x"]
        );
        assert_eq!(catalog_urls(None), vec![OFFICIAL_CATALOG]);
    }

    #[test]
    fn data_iso() {
        let s = now_iso();
        assert_eq!(s.len(), 24);
        assert!(s.starts_with("20") && s.ends_with('Z'));
    }
}
