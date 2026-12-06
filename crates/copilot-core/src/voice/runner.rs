//! Runs a tool (ffmpeg, whisper-cli, PowerShell, espeak-ng) as a child
//! process with a time limit.
//!
//! stdout and stderr are read on their own threads, and stdin text is
//! written on its own thread, so a full pipe never blocks the child or the
//! core. On Windows the child gets no console window.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// How often a wait checks the child.
const POLL: Duration = Duration::from_millis(10);

/// The result of a finished child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutput {
    /// `true` when the exit status was 0.
    pub success: bool,
    /// The stdout text (lossy UTF-8).
    pub stdout: String,
    /// The stderr text (lossy UTF-8).
    pub stderr: String,
}

/// Why a child gave no output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// The program does not exist.
    NotFound,
    /// The child ran longer than the time limit and was killed.
    Timeout,
    /// Another I/O error.
    Io(String),
}

/// What the child gets on stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StdinMode {
    /// Nothing (null).
    Null,
    /// This text, then end of file.
    Text(String),
    /// An open pipe for [`Running::send`].
    Keep,
}

/// A child that runs.
#[derive(Debug)]
pub struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Option<JoinHandle<String>>,
    stderr: Option<JoinHandle<String>>,
}

fn reader(mut pipe: impl Read + Send + 'static) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        // A read error only ends the output early.
        let _ = pipe.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

#[cfg(windows)]
fn no_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_command: &mut Command) {}

impl Running {
    /// Starts `program` with `args` and the extra environment `env`.
    pub fn spawn(
        program: &Path,
        args: &[String],
        stdin: StdinMode,
        env: &[(&str, String)],
    ) -> Result<Running, RunError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .envs(env.iter().map(|(k, v)| (*k, v.as_str())))
            .stdin(match stdin {
                StdinMode::Null => Stdio::null(),
                StdinMode::Text(_) | StdinMode::Keep => Stdio::piped(),
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        no_window(&mut command);
        let mut child = command.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied => {
                RunError::NotFound
            }
            _ => RunError::Io(e.to_string()),
        })?;
        let stdout = child.stdout.take().map(reader);
        let stderr = child.stderr.take().map(reader);
        let mut pipe = child.stdin.take();
        if let (StdinMode::Text(text), Some(mut writer)) = (&stdin, pipe.take()) {
            let text = text.clone();
            // The child may exit before it reads all; that is not an error.
            thread::spawn(move || {
                let _ = writer.write_all(text.as_bytes());
            });
        }
        Ok(Running {
            child,
            stdin: pipe,
            stdout,
            stderr,
        })
    }

    /// Writes `text` to a kept stdin (for example `q` to stop ffmpeg).
    pub fn send(&mut self, text: &str) {
        if let Some(stdin) = self.stdin.as_mut() {
            let _ = stdin.write_all(text.as_bytes());
            let _ = stdin.flush();
        }
    }

    fn collect(&mut self, success: bool) -> RunOutput {
        let join = |handle: Option<JoinHandle<String>>| {
            handle.and_then(|h| h.join().ok()).unwrap_or_default()
        };
        RunOutput {
            success,
            stdout: join(self.stdout.take()),
            stderr: join(self.stderr.take()),
        }
    }

    /// The output when the child has exited, else `None`.
    pub fn poll(&mut self) -> Result<Option<RunOutput>, RunError> {
        match self.child.try_wait() {
            Ok(Some(status)) => Ok(Some(self.collect(status.success()))),
            Ok(None) => Ok(None),
            Err(e) => Err(RunError::Io(e.to_string())),
        }
    }

    /// Waits up to `timeout`; kills the child after it.
    pub fn wait(mut self, timeout: Duration) -> Result<RunOutput, RunError> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(output) = self.poll()? {
                return Ok(output);
            }
            if Instant::now() >= deadline {
                self.kill();
                return Err(RunError::Timeout);
            }
            thread::sleep(POLL);
        }
    }

    /// Kills the child and reaps it.
    pub fn kill(&mut self) {
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs `program` to the end, with a time limit.
pub fn run(
    program: &Path,
    args: &[String],
    stdin: Option<&str>,
    env: &[(&str, String)],
    timeout: Duration,
) -> Result<RunOutput, RunError> {
    let mode = stdin.map_or(StdinMode::Null, |text| StdinMode::Text(text.to_string()));
    Running::spawn(program, args, mode, env)?.wait(timeout)
}

/// The last non-empty line of a tool's stderr, for an error text.
pub fn last_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}
