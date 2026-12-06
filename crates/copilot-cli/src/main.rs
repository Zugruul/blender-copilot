//! Command-line front end of the copilot core.
//!
//! - `copilot-cli serve --stdio`: the Blender addon's child process. Reads one
//!   JSON request per line on stdin and writes one JSON reply per line on
//!   stdout. Router answers are written at once; LLM questions run on worker
//!   threads, so a slow call does not block a later router answer.
//! - `copilot-cli ask "<question>"`: one question with an empty context, for
//!   manual tests. Exit code 1 when the answer is an error.
//! - `copilot-cli transcribe <audio file>`: speech to text of a file, for
//!   script-driven voice validation. Prints the transcript line.
//! - `copilot-cli speak [--out <wav>] "<text>"`: speaks the text, or writes
//!   it to a WAV file. Prints the reply lines.
//! - `copilot-cli perf [--runs N] [--backends all|claude,codex,api] ...`:
//!   time to first token of each backend, as a Markdown table.
#![forbid(unsafe_code)]

mod perf;

use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use copilot_core::context::ContextSnapshot;
use copilot_core::llm::{KeySource, LlmClient};
use copilot_core::protocol::{dispatch, elapsed_ms, llm_response, Dispatch, Response, Source};
use copilot_core::session::Session;

const USAGE: &str = "usage: copilot-cli serve --stdio | copilot-cli ask \"<question>\" | \
copilot-cli transcribe <audio file> | copilot-cli speak [--out <wav>] \"<text>\" | \
copilot-cli perf [--runs N] [--backends all|claude,codex,api] [--claude-path P] [--codex-path P] \
[--claude-model M] [--codex-model M] [--out FILE]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["serve", "--stdio"] => serve(),
        ["perf", rest @ ..] => match perf::parse(rest) {
            Some(options) => perf::main(&options),
            None => {
                eprintln!("{USAGE}");
                ExitCode::from(2)
            }
        },
        ["ask", question] => ask(question),
        ["transcribe", file] => voice_command(serde_json::json!({
            "type": "transcribe", "id": 1, "file": file,
        })),
        ["speak", text] => voice_command(serde_json::json!({
            "type": "speak", "id": 1, "text": text,
        })),
        ["speak", "--out", out, text] => voice_command(serde_json::json!({
            "type": "speak", "id": 1, "text": text, "tts": {"out_file": out},
        })),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Writes one reply line and flushes it.
fn write_line(out: &Mutex<io::Stdout>, response: &Response) -> io::Result<()> {
    let line = serde_json::to_string(response).map_err(io::Error::other)?;
    // A poisoned lock only means another writer panicked; stdout is still usable.
    let stdout = out.lock().unwrap_or_else(|poison| poison.into_inner());
    let mut handle = stdout.lock();
    writeln!(handle, "{line}")?;
    handle.flush()
}

/// How often the idle close checks the sessions.
const IDLE_TICK: Duration = Duration::from_secs(30);

fn serve() -> ExitCode {
    let client = Arc::new(LlmClient::from_env());
    let session = Arc::new(Session::new(KeySource::Env).with_client(Arc::clone(&client)));
    let out = Arc::new(Mutex::new(io::stdout()));
    let mut workers = Vec::new();
    let done = Arc::new(AtomicBool::new(false));
    {
        // Closes the process of each session idle longer than the setting.
        let session = Arc::clone(&session);
        let done = Arc::clone(&done);
        thread::spawn(move || {
            let mut waited = Duration::ZERO;
            while !done.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(500));
                waited += Duration::from_millis(500);
                if waited >= IDLE_TICK {
                    waited = Duration::ZERO;
                    session.close_idle_by_setting();
                }
            }
        });
    }
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let written = match dispatch(&session, &line) {
            Dispatch::Reply(response) => write_line(&out, &response),
            Dispatch::Llm(job) => {
                let client = Arc::clone(&client);
                let session = Arc::clone(&session);
                let out = Arc::clone(&out);
                workers.push(thread::spawn(move || {
                    session.run_llm(job, &client, &mut |response| {
                        // The addon may be gone; nothing to do then.
                        let _ = write_line(&out, &response);
                    });
                }));
                Ok(())
            }
            Dispatch::Task(task) => {
                let session = Arc::clone(&session);
                let out = Arc::clone(&out);
                workers.push(thread::spawn(move || {
                    session.run_task(task, &mut |response| {
                        let _ = write_line(&out, &response);
                    });
                }));
                Ok(())
            }
            Dispatch::Voice(job) => {
                let session = Arc::clone(&session);
                let out = Arc::clone(&out);
                workers.push(thread::spawn(move || {
                    session.voice().run(job, &mut |response| {
                        let _ = write_line(&out, &response);
                    });
                }));
                Ok(())
            }
        };
        if written.is_err() {
            return ExitCode::FAILURE;
        }
    }
    // stdin closed: the addon is gone, so stop recording and speech, then
    // deliver the answers still running and exit.
    done.store(true, Ordering::SeqCst);
    session.voice().shutdown();
    for worker in workers {
        let _ = worker.join();
    }
    ExitCode::SUCCESS
}

fn ask(question: &str) -> ExitCode {
    let request = serde_json::json!({
        "v": 1, "id": 1, "type": "ask", "question": question,
        "context": ContextSnapshot::default(),
    });
    let response = match dispatch(&Session::new(KeySource::Env), &request.to_string()) {
        Dispatch::Reply(response) => response,
        Dispatch::Llm(job) => {
            let started = Instant::now();
            let result = LlmClient::from_env().ask(&job.choice, &job.question, &job.context, &[]);
            llm_response(job.id, result, elapsed_ms(started))
        }
        Dispatch::Voice(_) | Dispatch::Task(_) => return ExitCode::from(2),
    };
    let out = Mutex::new(io::stdout());
    if write_line(&out, &response).is_err() {
        return ExitCode::FAILURE;
    }
    match response {
        Response::Answer(answer) if answer.source == Source::Error => ExitCode::FAILURE,
        _ => ExitCode::SUCCESS,
    }
}

/// Runs one voice request and prints every reply. Exit code 1 when the last
/// reply is an error.
fn voice_command(request: serde_json::Value) -> ExitCode {
    let session = Session::new(KeySource::Env);
    let out = Mutex::new(io::stdout());
    let mut failed = false;
    let mut print = |response: Response| {
        failed = matches!(&response, Response::Answer(a) if a.source == Source::Error);
        let _ = write_line(&out, &response);
    };
    match dispatch(&session, &request.to_string()) {
        Dispatch::Reply(response) => print(response),
        Dispatch::Voice(job) => session.voice().run(job, &mut print),
        Dispatch::Llm(_) | Dispatch::Task(_) => return ExitCode::from(2),
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
