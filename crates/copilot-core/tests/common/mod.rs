//! Shared helpers of the backend and session tests: a fake CLI in a new
//! temporary folder, behind a wrapper script, and its stdin log.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::Value;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A new empty folder under the system temp folder.
pub fn tempdir(tag: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "copilot-test-{tag}-{}-{nanos}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A fake CLI: `kind` is "claude" or "codex"; `opts` are the fake's own
/// options (for example `["--mode", "stall"]`).
pub struct Fake {
    /// The wrapper script to give the core as the CLI path.
    pub path: PathBuf,
    /// The fake's log file.
    pub log: PathBuf,
}

impl Fake {
    pub fn new(kind: &str, opts: &[&str]) -> Fake {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir(kind);
        let log = dir.join("log.jsonl");
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fake_cli")
            .join(format!("fake_{kind}.py"))
            .canonicalize()
            .unwrap();
        let opts: Vec<String> = opts.iter().map(|o| format!("'{o}'")).collect();
        let body = format!(
            "#!/bin/sh\nexec python3 '{}' --log '{}' {} -- \"$@\"\n",
            script.display(),
            log.display(),
            opts.join(" ")
        );
        let path = dir.join(kind);
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        Fake { path, log }
    }

    /// Every log entry.
    pub fn entries(&self) -> Vec<Value> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    /// The stdin lines the fake got, parsed.
    pub fn stdin(&self) -> Vec<Value> {
        self.entries()
            .iter()
            .filter_map(|e| e.get("stdin").and_then(Value::as_str))
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    /// The argv lists the fake started with (one per process).
    pub fn argvs(&self) -> Vec<Vec<String>> {
        self.entries()
            .iter()
            .filter_map(|e| e.get("argv"))
            .map(|a| serde_json::from_value(a.clone()).unwrap())
            .collect()
    }

    /// The argv lists of the long-lived processes only (no status calls):
    /// Claude stream-json processes and Codex app-servers.
    pub fn sessions(&self) -> Vec<Vec<String>> {
        self.argvs()
            .into_iter()
            .filter(|a| {
                a.iter().any(|x| x == "stream-json") || a.first().is_some_and(|x| x == "app-server")
            })
            .collect()
    }

    /// The user texts a Claude fake got (one per turn).
    pub fn claude_turns(&self) -> Vec<String> {
        self.stdin()
            .iter()
            .filter(|m| m["type"] == "user")
            .map(|m| m["message"]["content"].as_str().unwrap().to_string())
            .collect()
    }

    /// The `turn/start` texts a Codex fake got.
    pub fn codex_turns(&self) -> Vec<String> {
        self.stdin()
            .iter()
            .filter(|m| m["method"] == "turn/start")
            .map(|m| {
                m["params"]["input"][0]["text"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    /// The JSON-RPC requests of one method.
    pub fn calls(&self, method: &str) -> Vec<Value> {
        self.stdin()
            .into_iter()
            .filter(|m| m["method"] == method)
            .collect()
    }
}
