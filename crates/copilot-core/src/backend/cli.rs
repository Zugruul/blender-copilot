//! Finding the subscription CLIs, and their status.
//!
//! Lookup order: the path in Settings, the known install folders, then
//! PATH. The status comes from `<cli> --version`, then `claude auth status
//! --json` (only `loggedIn`, `authMethod`, `apiProvider` and
//! `subscriptionType` are read) or the first line of `codex login status`
//! (an e-mail is never kept). The core never reads a credential file.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::backend::process::run_once;
use crate::backend::{CliKind, SUBSCRIPTION_ENV_DENY};
use crate::error::CoreError;

/// Where the lookup searches; tests use [`CliEnv::none`].
#[derive(Clone, Default)]
pub struct CliEnv {
    /// `HOME`, or `USERPROFILE` on Windows.
    pub home: Option<PathBuf>,
    /// `APPDATA` (Windows).
    pub appdata: Option<PathBuf>,
    /// `LOCALAPPDATA` (Windows).
    pub localappdata: Option<PathBuf>,
    /// `PATH`.
    pub path: Option<OsString>,
}

impl fmt::Debug for CliEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliEnv")
            .field("searches_path", &self.path.is_some())
            .finish_non_exhaustive()
    }
}

impl CliEnv {
    /// The environment of the core process.
    pub fn from_env() -> CliEnv {
        let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
        CliEnv {
            home: var("HOME").or_else(|| var("USERPROFILE")),
            appdata: var("APPDATA"),
            localappdata: var("LOCALAPPDATA"),
            path: std::env::var_os("PATH"),
        }
    }

    /// No folder and no PATH: only a path in Settings is found.
    pub fn none() -> CliEnv {
        CliEnv::default()
    }
}

fn base_name(kind: CliKind) -> &'static str {
    kind.as_str()
}

/// The known install folders of a CLI, most likely first.
fn known_paths(kind: CliKind, env: &CliEnv) -> Vec<PathBuf> {
    let name = base_name(kind);
    let mut out = Vec::new();
    if cfg!(windows) {
        if let (CliKind::Claude, Some(home)) = (kind, &env.home) {
            out.push(home.join(".local").join("bin").join("claude.exe"));
        }
        if let (CliKind::Codex, Some(local)) = (kind, &env.localappdata) {
            out.push(
                local
                    .join("Programs")
                    .join("OpenAI")
                    .join("Codex")
                    .join("bin")
                    .join("codex.exe"),
            );
        }
        if let Some(appdata) = &env.appdata {
            out.push(appdata.join("npm").join(format!("{name}.cmd")));
        }
    } else if let Some(home) = &env.home {
        out.push(home.join(".local").join("bin").join(name));
        out.push(home.join(".npm-global").join("bin").join(name));
    }
    out
}

fn expand_home(text: &str, env: &CliEnv) -> PathBuf {
    match (text.strip_prefix("~/"), &env.home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(text),
    }
}

/// Finds a CLI: the Settings path when it is set (a wrong path is not
/// found), else the known folders, else PATH. On Windows `.exe` comes
/// before `.cmd`.
pub fn find_cli(kind: CliKind, setting: &str, env: &CliEnv) -> Option<PathBuf> {
    let setting = setting.trim();
    if !setting.is_empty() {
        let path = expand_home(setting, env);
        return path.is_file().then_some(path);
    }
    if let Some(found) = known_paths(kind, env).into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    let names: Vec<String> = if cfg!(windows) {
        vec![
            format!("{}.exe", base_name(kind)),
            format!("{}.cmd", base_name(kind)),
        ]
    } else {
        vec![base_name(kind).to_string()]
    };
    let path = env.path.as_ref()?;
    for name in names {
        for dir in std::env::split_paths(path) {
            let candidate = dir.join(&name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The sign-in state of a CLI, without any account detail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthInfo {
    /// Signed in.
    pub signed_in: bool,
    /// Signed in with the subscription (not an API key).
    pub on_subscription: bool,
    /// The plan name, when the CLI gives it.
    pub plan: Option<String>,
}

/// Reads `claude auth status --json`: only `loggedIn`, `authMethod`,
/// `apiProvider` and `subscriptionType`.
pub fn parse_claude_auth(text: &str) -> AuthInfo {
    let Ok(value) = serde_json::from_str::<Value>(text.trim()) else {
        return AuthInfo::default();
    };
    let signed_in = value["loggedIn"] == true;
    let on_subscription =
        signed_in && value["authMethod"] == "claude.ai" && value["apiProvider"] == "firstParty";
    AuthInfo {
        signed_in,
        on_subscription,
        plan: value["subscriptionType"]
            .as_str()
            .filter(|_| signed_in)
            .map(str::to_string),
    }
}

/// Reads the first line of `codex login status`; an e-mail is dropped.
pub fn parse_codex_login(line: &str) -> AuthInfo {
    let lower = line.to_lowercase();
    let signed_in = lower.contains("logged in") && !lower.contains("not logged in");
    let on_subscription = signed_in && lower.contains("chatgpt");
    AuthInfo {
        signed_in,
        on_subscription,
        plan: on_subscription.then(|| "ChatGPT".to_string()),
    }
}

/// The status of one CLI for the Settings panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CliStatus {
    /// `claude` or `codex`.
    pub kind: CliKind,
    /// The path that was found.
    pub path: Option<String>,
    /// The CLI was found.
    pub found: bool,
    /// The first line of `--version`.
    pub version: Option<String>,
    /// Signed in.
    pub signed_in: bool,
    /// The plan, for example `max` or `ChatGPT`.
    pub plan: Option<String>,
    /// Signed in with the subscription.
    pub on_subscription: bool,
    /// The models of this machine (Codex `model/list`, after a warm-up).
    pub models: Vec<String>,
    /// What is wrong, if anything.
    pub problem: Option<String>,
    /// `not found`, `found, not signed in`, `signed in (<plan>)`, `not on
    /// the subscription` or `error: <text>`.
    pub text: String,
}

impl CliStatus {
    fn not_found(kind: CliKind) -> CliStatus {
        CliStatus {
            kind,
            path: None,
            found: false,
            version: None,
            signed_in: false,
            plan: None,
            on_subscription: false,
            models: Vec::new(),
            problem: Some(format!("{kind} was not found")),
            text: "not found".to_string(),
        }
    }
}

fn first_line(lines: &[String]) -> Option<String> {
    lines
        .iter()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(120).collect())
}

/// Runs the status calls of one CLI (each with the `limit`).
pub fn cli_status(kind: CliKind, path: Option<&Path>, limit: Duration) -> CliStatus {
    let Some(path) = path else {
        return CliStatus::not_found(kind);
    };
    let run = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        run_once(
            path,
            &args,
            None,
            SUBSCRIPTION_ENV_DENY,
            None,
            limit,
            "status",
        )
    };
    let mut status = CliStatus {
        path: Some(path.display().to_string()),
        found: true,
        ..CliStatus::not_found(kind)
    };
    match run(&["--version"]) {
        Ok(out) if out.success => status.version = first_line(&out.lines),
        Ok(out) => {
            status.problem = Some(format!("--version failed: {}", out.stderr));
            status.text = format!("error: {}", out.stderr);
            return status;
        }
        Err(e) => {
            status.problem = Some(e.to_string());
            status.text = format!("error: {e}");
            return status;
        }
    }
    // A failed status call is an error, not "not signed in".
    let auth = match kind {
        CliKind::Claude => run(&["auth", "status", "--json"]).and_then(|o| {
            let text = o.lines.join("\n");
            if serde_json::from_str::<Value>(&text).is_ok() {
                Ok(parse_claude_auth(&text))
            } else {
                Err(CoreError::Cli(format!("auth status failed: {}", o.stderr)))
            }
        }),
        CliKind::Codex => run(&["login", "status"]).and_then(|o| {
            match first_line(&o.lines).or_else(|| (!o.stderr.is_empty()).then_some(o.stderr)) {
                Some(line) => Ok(parse_codex_login(&line)),
                None => Err(CoreError::Cli("login status gave no output".to_string())),
            }
        }),
    };
    let auth = match auth {
        Ok(auth) => auth,
        Err(e) => {
            status.problem = Some(format!("{kind} status failed: {e}"));
            status.text = format!("error: {e}");
            return status;
        }
    };
    status.signed_in = auth.signed_in;
    status.on_subscription = auth.on_subscription;
    status.plan = auth.plan.clone();
    status.problem = None;
    status.text = if !auth.signed_in {
        status.problem = Some(format!("{kind} is not signed in"));
        "found, not signed in".to_string()
    } else if !auth.on_subscription {
        status.problem = Some(format!("{kind} is not on the subscription"));
        "not on the subscription".to_string()
    } else {
        format!(
            "signed in ({})",
            auth.plan.as_deref().unwrap_or("subscription")
        )
    };
    status
}
