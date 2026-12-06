//! `copilot-cli perf`: time to first token of each backend, through the same
//! backend code that the addon uses.
//!
//! For each CLI backend: cold (spawn plus the first question), warm-process
//! (a pre-warmed process, its first question) and warm-turn (turns 2 to N of
//! one process). For each API backend: the first request (cold) and the
//! later ones, in the streaming mode, so the time to first token is the time
//! to the first delta. A backend with no key, or a CLI that is not found or
//! not signed in, gets a row that says so.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use copilot_core::backend::claude_code::ClaudeCodeSession;
use copilot_core::backend::cli::{cli_status, find_cli, CliEnv, CliStatus};
use copilot_core::backend::codex::CodexSession;
use copilot_core::backend::{ChatSession, CliKind, Limits, TurnInput, TurnResult};
use copilot_core::context::ContextSnapshot;
use copilot_core::error::CoreError;
use copilot_core::llm::{cli_system_prompt, KeySource, LlmChoice, LlmClient};
use copilot_core::provider::ProviderId;

/// The question set: short Blender questions, a follow-up among them.
pub const QUESTIONS: &[&str] = &[
    "How do I bevel an edge?",
    "And how do I make the bevel rounder?",
    "What does Ctrl+R do in Edit Mode?",
    "How do I add a material to an object?",
    "How do I join two objects?",
];

/// The options of a perf run.
#[derive(Debug, Clone)]
pub struct Options {
    runs: usize,
    backends: Vec<String>,
    claude_path: String,
    codex_path: String,
    claude_model: String,
    codex_model: String,
    out: Option<String>,
}

/// Reads the perf arguments; `None` on a bad argument.
pub fn parse(args: &[&str]) -> Option<Options> {
    let mut options = Options {
        runs: 5,
        backends: vec!["claude".into(), "codex".into(), "api".into()],
        claude_path: String::new(),
        codex_path: String::new(),
        claude_model: "haiku".into(),
        codex_model: String::new(),
        out: None,
    };
    let mut i = 0;
    while i < args.len() {
        let value = args.get(i + 1).copied();
        match (args[i], value) {
            ("--runs", Some(v)) => options.runs = v.parse().ok().filter(|n| *n >= 1)?,
            ("--backends", Some(v)) => {
                options.backends = if v == "all" {
                    vec!["claude".into(), "codex".into(), "api".into()]
                } else {
                    v.split(',').map(|s| s.trim().to_string()).collect()
                }
            }
            ("--claude-path", Some(v)) => options.claude_path = v.to_string(),
            ("--codex-path", Some(v)) => options.codex_path = v.to_string(),
            ("--claude-model", Some(v)) => options.claude_model = v.to_string(),
            ("--codex-model", Some(v)) => options.codex_model = v.to_string(),
            ("--out", Some(v)) => options.out = Some(v.to_string()),
            _ => return None,
        }
        i += 2;
    }
    Some(options)
}

fn input(question: &str) -> TurnInput {
    TurnInput {
        replay: None,
        question_block: format!(
            "Context: {}\nQuestion: {question}",
            ContextSnapshot::default().scene_summary()
        ),
    }
}

fn seconds(ms: f64) -> String {
    format!("{:.2} s", ms / 1000.0)
}

fn median(values: &[f64]) -> Option<f64> {
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    (!v.is_empty()).then(|| v[v.len() / 2])
}

/// "median (max)" of a list, or a dash.
fn spread(values: &[f64]) -> String {
    match (median(values), values.iter().copied().reduce(f64::max)) {
        (Some(m), Some(x)) if values.len() > 1 => format!("{} (max {})", seconds(m), seconds(x)),
        (Some(m), _) => seconds(m),
        _ => "–".to_string(),
    }
}

/// The measures of one backend.
#[derive(Debug, Default)]
struct Measures {
    model: String,
    cold: Vec<f64>,
    warm_process: Vec<f64>,
    warm_turn: Vec<f64>,
    total: Vec<f64>,
    input: Vec<f64>,
    note: Option<String>,
}

/// Sends one question; the wall-clock time from the call to the first delta
/// (a cold call includes the spawn and the handshake), and the result.
fn timed_send(s: &mut dyn ChatSession, question: &str) -> Result<(f64, TurnResult), CoreError> {
    let started = Instant::now();
    let mut first: Option<f64> = None;
    let result = s.send(&input(question), &mut |_| {
        first.get_or_insert_with(|| started.elapsed().as_secs_f64() * 1000.0);
    })?;
    let total = started.elapsed().as_secs_f64() * 1000.0;
    Ok((first.unwrap_or(total), result))
}

impl Measures {
    fn add(&mut self, timed: (f64, TurnResult)) -> f64 {
        let (ttft, result) = timed;
        self.total.push(result.total_ms.max(ttft));
        self.input.push(result.tokens.input as f64);
        ttft
    }

    fn row(&self, backend: &str) -> String {
        let tokens = median(&self.input).map_or("–".to_string(), |t| format!("{t:.0}"));
        let mut row = format!(
            "| {backend} | {} | {} | {} | {} | {} | {tokens} |",
            self.model,
            spread(&self.cold),
            spread(&self.warm_process),
            spread(&self.warm_turn),
            spread(&self.total),
        );
        if let Some(note) = &self.note {
            row.push_str(&format!(" {note}"));
        }
        row
    }
}

fn failed_row(backend: &str, model: &str, why: &str) -> String {
    format!("| {backend} | {model} | {why} | {why} | {why} | – | – |")
}

fn new_session(kind: CliKind, path: &Path, model: &str) -> Box<dyn ChatSession> {
    let system = cli_system_prompt();
    match kind {
        CliKind::Claude => Box::new(ClaudeCodeSession::new(
            path.to_path_buf(),
            model,
            &system,
            Limits::default(),
        )),
        CliKind::Codex => Box::new(CodexSession::new(
            path.to_path_buf(),
            model,
            &system,
            Limits::default(),
        )),
    }
}

fn measure_cli(
    kind: CliKind,
    path: &Path,
    model: &str,
    runs: usize,
) -> Result<Measures, CoreError> {
    let mut m = Measures::default();
    for _ in 0..runs {
        let mut s = new_session(kind, path, model);
        let timed = timed_send(s.as_mut(), QUESTIONS[0])?;
        m.model = s.model().to_string();
        let ttft = m.add(timed);
        m.cold.push(ttft);
        m.note = s.note();
        s.shutdown();
    }
    let warm_runs = runs.min(3);
    for run in 0..warm_runs {
        let mut s = new_session(kind, path, model);
        s.warm()?;
        // Pre-warm happens long before the first question in the addon.
        thread::sleep(Duration::from_millis(1500));
        let timed = timed_send(s.as_mut(), QUESTIONS[0])?;
        let ttft = m.add(timed);
        m.warm_process.push(ttft);
        if run + 1 == warm_runs {
            for question in QUESTIONS
                .iter()
                .cycle()
                .skip(1)
                .take(runs.saturating_sub(1))
            {
                let timed = timed_send(s.as_mut(), question)?;
                let ttft = m.add(timed);
                m.warm_turn.push(ttft);
            }
        }
        s.shutdown();
    }
    Ok(m)
}

fn status_problem(status: &CliStatus) -> Option<&'static str> {
    if !status.found {
        Some("not found")
    } else if !status.signed_in {
        Some("not signed in")
    } else if !status.on_subscription {
        Some("not on the subscription")
    } else {
        None
    }
}

fn measure_api(provider: ProviderId, runs: usize) -> String {
    let backend = format!("{} API", provider.label());
    let model = provider.default_model();
    if !KeySource::Env.has_key(provider) {
        return failed_row(&backend, model, "no key");
    }
    let client = LlmClient::from_env();
    let choice = LlmChoice {
        provider,
        model: model.to_string(),
    };
    let mut m = Measures {
        model: model.to_string(),
        ..Measures::default()
    };
    let stop = std::sync::atomic::AtomicBool::new(false);
    for (i, question) in QUESTIONS.iter().cycle().take(runs).enumerate() {
        let started = std::time::Instant::now();
        // The streaming mode: TTFT is the wall-clock time to the first delta.
        let mut first: Option<f64> = None;
        let streamed = client.ask_stream(
            &choice,
            question,
            &ContextSnapshot::default(),
            &[],
            &mut |piece| {
                if first.is_none() && !piece.is_empty() {
                    first = Some(started.elapsed().as_secs_f64() * 1000.0);
                }
            },
            &stop,
        );
        match streamed {
            Ok(streamed) => {
                let total = started.elapsed().as_secs_f64() * 1000.0;
                let ttft = first.unwrap_or(total);
                m.total.push(total);
                m.input.push(streamed.answer.tokens.input as f64);
                if i == 0 {
                    m.cold.push(ttft);
                } else {
                    m.warm_turn.push(ttft);
                }
            }
            Err(error) => return failed_row(&backend, model, &format!("error: {error}")),
        }
    }
    m.row(&backend)
}

/// The UTC date of now, `YYYY-MM-DD`.
fn today() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0) as i64;
    // Civil from days (H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn machine() -> &'static str {
    if cfg!(windows) {
        "Windows"
    } else if std::fs::read_to_string("/proc/version")
        .map(|v| v.to_lowercase().contains("microsoft"))
        .unwrap_or(false)
    {
        "WSL"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    }
}

/// Runs the perf measures and prints the Markdown report.
pub fn run(options: &Options) -> String {
    let env = CliEnv::from_env();
    let limit = Limits::default().status;
    let mut rows = Vec::new();
    let mut versions = Vec::new();
    for name in &options.backends {
        match name.as_str() {
            "claude" | "codex" => {
                let (kind, setting, model) = if name == "claude" {
                    (
                        CliKind::Claude,
                        &options.claude_path,
                        options.claude_model.as_str(),
                    )
                } else {
                    (
                        CliKind::Codex,
                        &options.codex_path,
                        options.codex_model.as_str(),
                    )
                };
                let path = find_cli(kind, setting, &env);
                let status = cli_status(kind, path.as_deref(), limit);
                if let Some(version) = &status.version {
                    versions.push(format!("{}: {version}", kind.label()));
                }
                let shown_model = if model.is_empty() { "default" } else { model };
                match (status_problem(&status), path) {
                    (Some(_), _) | (None, None) => {
                        let why = status_problem(&status).unwrap_or("not found");
                        rows.push(failed_row(kind.label(), shown_model, why));
                    }
                    (None, Some(path)) => match measure_cli(kind, &path, model, options.runs) {
                        Ok(m) => rows.push(m.row(kind.label())),
                        Err(error) => rows.push(failed_row(
                            kind.label(),
                            shown_model,
                            &format!("error: {error}"),
                        )),
                    },
                }
            }
            "api" => {
                for provider in ProviderId::ALL {
                    rows.push(measure_api(provider, options.runs));
                }
            }
            _ => rows.push(failed_row(name, "–", "unknown backend")),
        }
    }
    let mut out = format!(
        "# Time to first token\n\nDate: {}. Machine: {}. Runs: {}. CLI versions: {}.\n\n\
         Questions: {}.\n\n\
         Cold: spawn plus the first question. Warm-process: a process warmed 1.5 s before its \
         first question. Later turns: turns 2 to N of one process. Values: median (max).\n\n\
         | Backend | Model | Cold TTFT | Warm-process TTFT | Later turns TTFT | Total per turn | \
         Input tokens per turn |\n|---|---|---|---|---|---|---|\n",
        today(),
        machine(),
        options.runs,
        if versions.is_empty() {
            "none".to_string()
        } else {
            versions.join(", ")
        },
        QUESTIONS
            .iter()
            .map(|q| format!("\"{q}\""))
            .collect::<Vec<_>>()
            .join(", "),
    );
    for row in rows {
        out.push_str(&row);
        out.push('\n');
    }
    out
}

/// Runs perf, prints the report, and writes it to `--out` when given.
pub fn main(options: &Options) -> std::process::ExitCode {
    let report = run(options);
    print!("{report}");
    if let Some(out) = &options.out {
        if let Err(error) = std::fs::write(out, &report) {
            eprintln!("cannot write {out}: {error}");
            return std::process::ExitCode::from(1);
        }
    }
    std::process::ExitCode::SUCCESS
}
