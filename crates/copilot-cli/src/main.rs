//! Command-line front end of the copilot core.
//!
//! - `copilot-cli serve --stdio`: the Blender addon's child process. Reads one
//!   JSON request per line on stdin and writes one JSON reply per line on
//!   stdout. Router answers are written at once; LLM questions run on worker
//!   threads, so a slow call does not block a later router answer.
//! - `copilot-cli ask "<question>"`: one question with an empty context, for
//!   manual tests. Exit code 1 when the answer is an error.
#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use copilot_core::context::ContextSnapshot;
use copilot_core::llm::{KeySource, LlmClient};
use copilot_core::protocol::{dispatch, elapsed_ms, llm_response, Dispatch, Response, Source};
use copilot_core::session::Session;

const USAGE: &str = "usage: copilot-cli serve --stdio | copilot-cli ask \"<question>\"";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["serve", "--stdio"] => serve(),
        ["ask", question] => ask(question),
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

fn serve() -> ExitCode {
    let session = Arc::new(Session::new(KeySource::Env));
    let client = Arc::new(LlmClient::from_env());
    let out = Arc::new(Mutex::new(io::stdout()));
    let mut workers = Vec::new();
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
                    let started = Instant::now();
                    let result = client.ask(&job.choice, &job.question, &job.context, &job.history);
                    let response = session.finish_llm(job, result, elapsed_ms(started));
                    // The addon may be gone; nothing to do then.
                    let _ = write_line(&out, &response);
                }));
                Ok(())
            }
        };
        if written.is_err() {
            return ExitCode::FAILURE;
        }
    }
    // stdin closed: deliver the answers still running, then exit.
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
