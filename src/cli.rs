//! `kelbo ext …`: estensioni installate dalla riga di comando, come `bin/kelbo.js` di Kelbo 2.
//! Con Kelbo in esecuzione passa dalle sue API (l'estensione si carica subito); altrimenti
//! lavora sui file e la modifica vale dal prossimo avvio.

use crate::errors::Errors;
use crate::install::{Installer, Progress, Source};
use serde_json::{Map, Value, json};
use std::io::Write;

pub const USAGE: &str = "Uso:
  kelbo [--headless]                 avvia Kelbo
  kelbo ext list                     estensioni installate e incluse
  kelbo ext install <url|codice> [--path cartella] [--tag tag] [--yes]
  kelbo ext update <codice> [--tag tag] [--yes]
  kelbo ext remove <codice> [--yes]
  kelbo ext check                    aggiornamenti disponibili
  kelbo mcp                          ponte stdio verso il server MCP (Claude Desktop)";

type R<T> = Result<T, String>;

trait Api {
    fn list(&self) -> R<Vec<Value>>;
    fn preview(&self, body: Value) -> R<Value>;
    fn update_preview(&self, code: &str, tag: Option<&str>) -> R<Value>;
    fn install(&self, id: &str) -> R<Value>;
    fn remove(&self, code: &str) -> R<Value>;
    fn check(&self) -> R<Value>;
}

// ---- API del server in esecuzione ----

struct Online {
    port: u16,
    agent: ureq::Agent,
}

impl Online {
    fn request(&self, method: &str, path: &str, body: Option<Value>) -> R<(Option<Value>, String)> {
        let url = format!("http://127.0.0.1:{}/api/core{path}", self.port);
        let res = match (method, body) {
            ("GET", _) => self.agent.get(&url).call(),
            ("DELETE", _) => self.agent.delete(&url).call(),
            (_, b) => self
                .agent
                .post(&url)
                .header("Content-Type", "application/json")
                .send(b.unwrap_or_else(|| json!({})).to_string()),
        };
        let mut res = res.map_err(|e| e.to_string())?;
        let status = res.status().as_u16();
        let text = res.body_mut().read_to_string().map_err(|e| e.to_string())?;
        let json = serde_json::from_str::<Value>(&text).ok();
        if status >= 400 {
            return Err(json
                .as_ref()
                .and_then(|j| j["error"].as_str().map(str::to_string))
                .unwrap_or_else(|| format!("HTTP {status}")));
        }
        Ok((json, text))
    }
}

impl Api for Online {
    fn list(&self) -> R<Vec<Value>> {
        Ok(self
            .request("GET", "/extensions", None)?
            .0
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default())
    }
    fn preview(&self, body: Value) -> R<Value> {
        Ok(self
            .request("POST", "/extensions-admin/preview", Some(body))?
            .0
            .unwrap_or_default())
    }
    fn update_preview(&self, code: &str, tag: Option<&str>) -> R<Value> {
        let body = tag.map_or_else(|| json!({}), |t| json!({ "tag": t }));
        Ok(self
            .request(
                "POST",
                &format!("/extensions-admin/{code}/update"),
                Some(body),
            )?
            .0
            .unwrap_or_default())
    }
    fn install(&self, id: &str) -> R<Value> {
        let (_, text) = self.request(
            "POST",
            "/extensions-admin/install",
            Some(json!({ "id": id })),
        )?;
        let mut result = Value::Null;
        for part in text.split("\n\n") {
            let Ok(ev) = serde_json::from_str::<Value>(part.trim_start_matches("data: ")) else {
                continue;
            };
            match ev["type"].as_str() {
                Some("step") => println!("  · {}", crate::js::string(ev["data"].get("key"))),
                Some("log") => {
                    print!("{}", crate::js::string(ev.get("data")));
                    let _ = std::io::stdout().flush();
                }
                Some("error") => return Err(crate::js::string(ev["data"].get("error"))),
                Some("done") => result = ev["data"].clone(),
                _ => {}
            }
        }
        Ok(result)
    }
    fn remove(&self, code: &str) -> R<Value> {
        Ok(self
            .request("DELETE", &format!("/extensions-admin/{code}"), None)?
            .0
            .unwrap_or_default())
    }
    fn check(&self) -> R<Value> {
        Ok(self
            .request("POST", "/extensions-admin/updates", Some(json!({})))?
            .0
            .unwrap_or_default())
    }
}

// ---- senza server: direttamente sui file ----

struct Offline {
    installer: Installer,
    errors: Errors,
    dirs: Vec<(std::path::PathBuf, String)>,
    catalogs: Option<Value>,
}

struct Print;
impl Progress for Print {
    fn step(&self, key: &str) {
        println!("  · {key}");
    }
    fn log(&self, text: String) {
        print!("{text}");
        let _ = std::io::stdout().flush();
    }
}

impl Offline {
    fn scan(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for (dir, source) in &self.dirs {
            let Ok(rd) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut names: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|f| !f.starts_with('.'))
                .collect();
            names.sort();
            for f in names {
                let m = std::fs::read_to_string(dir.join(&f).join("setting.json"))
                    .ok()
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok());
                if let Some(m) = m {
                    out.push(json!({ "code": m["code"], "version": m["version"], "source": source, "state": "-" }));
                }
            }
        }
        out
    }
    fn known(&self) -> Map<String, Value> {
        self.scan()
            .into_iter()
            .map(|e| (crate::js::string(e.get("code")), e))
            .collect()
    }
    fn api<T>(&self, r: Result<T, crate::errors::ApiError>) -> R<T> {
        r.map_err(|e| e.message)
    }
}

impl Api for Offline {
    fn list(&self) -> R<Vec<Value>> {
        Ok(self.scan())
    }
    fn preview(&self, body: Value) -> R<Value> {
        let text = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_string);
        let code = text("code");
        let src = match (text("source"), &code) {
            (None, Some(c)) => {
                let urls = crate::install::catalog_urls(self.catalogs.as_ref());
                let list = self.installer.catalogs(&urls, false);
                let entry = list["extensions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|e| e["code"] == json!(c))
                    .cloned()
                    .ok_or_else(|| format!("{c} non è in nessun catalogo"))?;
                Source::saved(
                    &crate::js::string(entry.get("repo")),
                    entry.get("path").and_then(Value::as_str),
                )
            }
            (src, _) => self.api(crate::install::parse_source(
                &self.errors,
                &src.unwrap_or_default(),
                text("folder").as_deref(),
            ))?,
        };
        self.api(self.installer.preview(
            &self.errors,
            src,
            text("tag").as_deref(),
            code.as_deref(),
            &self.known(),
            &[],
        ))
    }
    fn update_preview(&self, code: &str, tag: Option<&str>) -> R<Value> {
        let lock = self
            .installer
            .locked()
            .get(code)
            .cloned()
            .ok_or_else(|| format!("{code} non è un'estensione installata"))?;
        let src = Source::saved(
            &crate::js::string(lock.get("repo")),
            lock.get("path").and_then(Value::as_str),
        );
        self.api(
            self.installer
                .preview(&self.errors, src, tag, Some(code), &self.known(), &[]),
        )
    }
    fn install(&self, id: &str) -> R<Value> {
        let mut r = self.api(
            self.installer
                .install(&self.errors, id, &Print, &|_| Ok(())),
        )?;
        r["restartRequired"] = json!(true);
        Ok(r)
    }
    fn remove(&self, code: &str) -> R<Value> {
        self.api(self.installer.remove(&self.errors, code))?;
        Ok(json!({ "restartRequired": true }))
    }
    fn check(&self) -> R<Value> {
        Ok(self.installer.check_updates(&self.errors, None))
    }
}

fn ask(question: &str) -> bool {
    print!("{question}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    matches!(
        line.trim().to_lowercase().as_str(),
        "s" | "si" | "sì" | "y" | "yes"
    )
}

fn name_of(v: &Value) -> String {
    match v {
        Value::Object(o) => o
            .get("it")
            .or_else(|| o.values().next())
            .map(crate::js::string_of)
            .unwrap_or_default(),
        other => crate::js::string_of(other),
    }
}

fn show_preview(p: &Value) -> bool {
    let s = |k: &str| crate::js::string(p.get(k));
    let tag = if crate::js::truthy(p.get("tag")) {
        format!(" · tag {}", s("tag"))
    } else {
        " · ramo predefinito".into()
    };
    println!(
        "\n{} ({}) {}{tag}",
        name_of(&p["name"]),
        s("code"),
        s("version")
    );
    let path = if crate::js::truthy(p.get("path")) {
        format!(" · {}", s("path"))
    } else {
        String::new()
    };
    let commit: String = s("commit").chars().take(10).collect();
    println!("  {}{path} · {commit}", s("repo"));
    if crate::js::truthy(p.get("installed")) {
        println!(
            "  installata ora: {}",
            crate::js::string(p["installed"].get("version"))
        );
    }
    if p["compatible"] != true {
        println!(
            "  ✖ richiede Kelbo {}, questa è la {}",
            s("kelbo"),
            s("coreVersion")
        );
    }
    if p["builtin"] == true {
        println!("  ✖ {} è già un'estensione inclusa", s("code"));
    }
    let missing: Vec<String> = p["missing"]
        .as_array()
        .into_iter()
        .flatten()
        .map(crate::js::string_of)
        .collect();
    if !missing.is_empty() {
        println!("  ✖ dipendenze da installare prima: {}", missing.join(", "));
    }
    if crate::js::truthy(p.get("changelog")) {
        let text: Vec<String> = s("changelog")
            .split('\n')
            .map(|l| format!("  {l}"))
            .collect();
        println!("\n{}\n", text.join("\n"));
    }
    println!(
        "  ⚠ un'estensione gira con tutti i permessi del tuo utente: installa solo da sorgenti di cui ti fidi"
    );
    p["compatible"] == true && missing.is_empty() && p["builtin"] != true
}

/// `kelbo ext <comando> …` → codice di uscita
pub fn ext(args: &[String]) -> i32 {
    let settings = crate::env::Settings::from_env();
    // ~/.kelbo3 da ~/.kelbo prima di leggere le estensioni installate (come all'avvio del server)
    crate::env::adopt_kelbo2_home(&settings);
    let mut yes = false;
    let mut flags: Map<String, Value> = Map::new();
    let mut rest: Vec<String> = Vec::new();
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--yes" | "-y" => yes = true,
            "--path" | "--tag" => {
                if let Some(v) = it.next() {
                    flags.insert(a[2..].to_string(), json!(v));
                }
            }
            _ => rest.push(a.clone()),
        }
    }
    let flag = |k: &str| flags.get(k).and_then(Value::as_str).map(str::to_string);
    let Some(sub) = args.first().map(String::as_str) else {
        println!("{USAGE}");
        return 1;
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into();
    let online = Online {
        port: settings.port,
        agent,
    };
    let running = online.request("GET", "/extensions", None).is_ok();
    let offline;
    let api: &dyn Api = if running {
        &online
    } else {
        let home = settings.home_dir();
        let catalogs = std::fs::read_to_string(settings.config_path())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|c| c.get("extensions")?.get("catalogs").cloned());
        offline = Offline {
            installer: Installer::new(home),
            errors: Errors::core(),
            dirs: settings.extension_dirs(),
            catalogs,
        };
        &offline
    };
    let r: R<i32> = (|| {
        match sub {
            "list" => {
                for e in api.list()? {
                    let err = if crate::js::truthy(e.get("error")) {
                        format!("  {}", crate::js::string(e.get("error")))
                    } else {
                        String::new()
                    };
                    let version = if crate::js::truthy(e.get("version")) {
                        crate::js::string(e.get("version"))
                    } else {
                        "?".into()
                    };
                    println!(
                        "{:<20} {:<10} {:<10} {}{err}",
                        crate::js::string(e.get("code")),
                        version,
                        crate::js::string(e.get("source")),
                        crate::js::string(e.get("state")),
                    );
                }
            }
            "install" | "update" => {
                let Some(target) = rest.first() else {
                    println!("{USAGE}");
                    return Ok(1);
                };
                let tag = flag("tag");
                let p = if sub == "update" {
                    api.update_preview(target, tag.as_deref())?
                } else if target.contains(['/', ':', '@'])
                    || std::path::Path::new(target).is_absolute()
                {
                    api.preview(json!({ "source": target, "folder": flag("path"), "tag": tag }))?
                } else {
                    api.preview(json!({ "code": target, "tag": tag }))?
                };
                if !show_preview(&p) {
                    return Ok(2);
                }
                let (code, version) = (
                    crate::js::string(p.get("code")),
                    crate::js::string(p.get("version")),
                );
                let verb = if sub == "update" {
                    "Aggiornare"
                } else {
                    "Installare"
                };
                if !yes && !ask(&format!("{verb} {code} {version}? [s/N] ")) {
                    return Ok(0);
                }
                let r = api.install(&crate::js::string(p.get("id")))?;
                if r["restartRequired"] == true {
                    println!("{code} {version} installata: vale dal prossimo avvio di Kelbo");
                } else {
                    println!("{code} {version} installata e caricata");
                }
            }
            "remove" => {
                let Some(code) = rest.first() else {
                    println!("{USAGE}");
                    return Ok(1);
                };
                if !yes && !ask(&format!("Rimuovere {code}? [s/N] ")) {
                    return Ok(0);
                }
                let r = api.remove(code)?;
                if r["restartRequired"] == true {
                    println!("{code} rimossa: vale dal prossimo avvio di Kelbo");
                } else {
                    println!("{code} rimossa");
                }
            }
            "check" => {
                let r = api.check()?;
                let entries = r["extensions"].as_object().cloned().unwrap_or_default();
                if entries.is_empty() {
                    println!("Nessuna estensione installata da git");
                }
                for (code, u) in entries {
                    let s = |k: &str| crate::js::string(u.get(k));
                    let state = if crate::js::truthy(u.get("error")) {
                        format!("errore: {}", s("error"))
                    } else if u["available"] == true {
                        let latest = if crate::js::truthy(u.get("latest")) {
                            s("latest")
                        } else {
                            "nuovo commit".into()
                        };
                        format!("{} → {latest}", s("current"))
                    } else {
                        format!("{} aggiornata", s("current"))
                    };
                    let moved = if u["moved"] == true {
                        "  (tag spostato)"
                    } else {
                        ""
                    };
                    println!("{code:<20} {state}{moved}");
                }
            }
            _ => {
                println!("{USAGE}");
                return Ok(1);
            }
        }
        Ok(0)
    })();
    match r {
        Ok(c) => c,
        Err(e) => {
            eprintln!("errore: {e}");
            1
        }
    }
}
