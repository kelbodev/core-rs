//! Strumenti esterni disponibili (ssh, autossh, git, npm, pm2, lsof, ss), come `lib/system.js`.

use serde_json::{Value, json};
use std::process::{Command, Stdio};
use std::sync::Mutex;

fn has_command(cmd: &str) -> bool {
    let finder = if cfg!(windows) { "where" } else { "which" };
    let mut c = Command::new(finder);
    c.arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c.status().is_ok_and(|s| s.success())
}

fn detect() -> Value {
    json!({
        "ssh": has_command("ssh"),
        "autossh": has_command("autossh"),
        "git": has_command("git"),
        "npm": has_command("npm"),
        "pm2": has_command("pm2"),
        "lsof": has_command("lsof"),
        "ss": cfg!(target_os = "linux") && has_command("ss"),
    })
}

/// `process.platform` di Node: linux, darwin, win32…
pub fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

#[derive(Default)]
pub struct Tools(Mutex<Option<Value>>);

impl Tools {
    pub fn get(&self, refresh: bool) -> Value {
        let mut t = self.0.lock().expect("strumenti");
        if refresh || t.is_none() {
            *t = Some(detect());
        }
        t.clone().unwrap_or(Value::Null)
    }
}
