//! A CLI child with piped stdio for line protocols: a reader thread puts
//! each stdout line into a channel, stderr goes into a 4 KiB ring buffer
//! (shown only on failure, with secrets masked), and the child is killed on
//! drop. On Windows the child gets no console window.

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::backend::redact_env;
use crate::error::CoreError;

/// The most stderr bytes kept.
const STDERR_RING: usize = 4096;

/// One read of a stdout line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recv {
    /// A line, without its end.
    Line(String),
    /// No line within the wait.
    Timeout,
    /// stdout closed: the child ended.
    Closed,
}

#[cfg(windows)]
fn no_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_command: &mut Command) {}

/// A running CLI child.
#[derive(Debug)]
pub struct LineProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    stderr: Arc<Mutex<VecDeque<u8>>>,
    /// `true` once the ring dropped bytes: its first line may be cut.
    stderr_cut: Arc<AtomicBool>,
}

fn program_name(program: &Path) -> String {
    program
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "the CLI".to_string())
}

impl LineProcess {
    /// Starts `program` with `args` in `cwd`, without the variables of
    /// `remove_env`.
    pub fn spawn(
        program: &Path,
        args: &[String],
        cwd: Option<&Path>,
        remove_env: &[&str],
    ) -> Result<LineProcess, CoreError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in remove_env {
            command.env_remove(name);
        }
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }
        no_window(&mut command);
        // A file that another process has just written (a CLI that updates
        // itself) can be busy for a moment: retry a few times.
        let mut tries = 0;
        let mut child = loop {
            match command.spawn() {
                Ok(child) => break child,
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 5 => {
                    tries += 1;
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e) => {
                    return Err(CoreError::Cli(format!(
                        "cannot start {}: {e}",
                        program_name(program)
                    )))
                }
            }
        };
        let (tx, lines) = mpsc::channel();
        if let Some(stdout) = child.stdout.take() {
            thread::spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&buf);
                            let line = line.trim_end_matches(['\r', '\n']);
                            if !line.trim().is_empty() && tx.send(line.to_string()).is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
        let stderr = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_RING)));
        let stderr_cut = Arc::new(AtomicBool::new(false));
        if let Some(mut pipe) = child.stderr.take() {
            let ring = Arc::clone(&stderr);
            let cut = Arc::clone(&stderr_cut);
            thread::spawn(move || {
                let mut chunk = [0u8; 512];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    let mut ring = ring.lock().unwrap_or_else(|p| p.into_inner());
                    ring.extend(&chunk[..n]);
                    let extra = ring.len().saturating_sub(STDERR_RING);
                    if extra > 0 {
                        cut.store(true, Ordering::SeqCst);
                    }
                    ring.drain(..extra);
                }
            });
        }
        let stdin = child.stdin.take();
        Ok(LineProcess {
            child,
            stdin,
            lines,
            stderr,
            stderr_cut,
        })
    }

    /// Writes one line and flushes it.
    pub fn send_line(&mut self, line: &str) -> Result<(), CoreError> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| CoreError::Cli("the CLI input is closed".to_string()))?;
        stdin
            .write_all(line.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .map_err(|_| CoreError::Cli("the CLI closed its input".to_string()))
    }

    /// Closes stdin (end of the input).
    pub fn close_stdin(&mut self) {
        self.stdin = None;
    }

    /// The next stdout line, waiting at most `wait`.
    pub fn recv(&self, wait: Duration) -> Recv {
        match self.lines.recv_timeout(wait) {
            Ok(line) => Recv::Line(line),
            Err(RecvTimeoutError::Timeout) => Recv::Timeout,
            Err(RecvTimeoutError::Disconnected) => Recv::Closed,
        }
    }

    /// `true` while the child runs.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The last stderr bytes, secrets masked. When the ring dropped bytes,
    /// its first line is cut and may hold the end of a token that the
    /// masker no longer knows: that line goes.
    pub fn stderr_tail(&self) -> String {
        let ring = self.stderr.lock().unwrap_or_else(|p| p.into_inner());
        let mut bytes: Vec<u8> = ring.iter().copied().collect();
        if self.stderr_cut.load(Ordering::SeqCst) {
            match bytes.iter().position(|b| *b == b'\n') {
                Some(end) => {
                    bytes.drain(..=end);
                }
                None => bytes.clear(),
            }
        }
        redact_env(&String::from_utf8_lossy(&bytes))
    }

    /// The last non-empty stderr line, for an error text.
    pub fn stderr_last_line(&self) -> String {
        self.stderr_tail()
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .unwrap_or("")
            .chars()
            .take(200)
            .collect()
    }

    /// Kills the child and reaps it.
    pub fn kill(&mut self) {
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for LineProcess {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The output of a child run to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// `true` when the exit status was 0.
    pub success: bool,
    /// The stdout lines.
    pub lines: Vec<String>,
    /// The last stderr line, masked.
    pub stderr: String,
    /// `true` when Stop ended the child.
    pub stopped: bool,
}

/// Runs `program` to its end with `input` on stdin. After `timeout` the
/// child is killed and the error is [`CoreError::TurnTimeout`] with `which`.
pub fn run_once(
    program: &Path,
    args: &[String],
    cwd: Option<&Path>,
    remove_env: &[&str],
    input: Option<&str>,
    timeout: Duration,
    which: &'static str,
) -> Result<Output, CoreError> {
    run_once_stoppable(program, args, cwd, remove_env, input, timeout, which, None)
}

/// [`run_once`] that also ends when `stop` turns `true`: the child is
/// killed and the output has `stopped` set.
#[allow(clippy::too_many_arguments)]
pub fn run_once_stoppable(
    program: &Path,
    args: &[String],
    cwd: Option<&Path>,
    remove_env: &[&str],
    input: Option<&str>,
    timeout: Duration,
    which: &'static str,
    stop: Option<&AtomicBool>,
) -> Result<Output, CoreError> {
    let mut child = LineProcess::spawn(program, args, cwd, remove_env)?;
    if let Some(text) = input {
        // A child that exits before it reads all is not an error here.
        let _ = child
            .stdin
            .as_mut()
            .map(|s| s.write_all(text.as_bytes()).and_then(|_| s.flush()));
    }
    child.close_stdin();
    let deadline = Instant::now() + timeout;
    let mut lines = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            child.kill();
            return Err(CoreError::TurnTimeout(which));
        }
        if stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
            child.kill();
            return Ok(Output {
                success: false,
                lines,
                stderr: String::new(),
                stopped: true,
            });
        }
        match child.recv(left.min(Duration::from_millis(100))) {
            Recv::Line(line) => lines.push(line),
            Recv::Timeout => {}
            Recv::Closed => break,
        }
    }
    loop {
        match child.child.try_wait() {
            Ok(Some(status)) => {
                return Ok(Output {
                    success: status.success(),
                    lines,
                    stderr: child.stderr_last_line(),
                    stopped: false,
                })
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => {
                child.kill();
                return Err(CoreError::TurnTimeout(which));
            }
        }
    }
}

static FOLDERS: AtomicU64 = AtomicU64::new(0);

/// A new empty private folder in the system temp folder, removed on drop.
/// It is the working folder of a CLI child and holds the system prompt file.
#[derive(Debug)]
pub struct TempFolder {
    path: PathBuf,
}

impl TempFolder {
    /// Creates the folder; `tag` goes into its name.
    pub fn new(tag: &str) -> Result<TempFolder, CoreError> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for _ in 0..16 {
            let n = FOLDERS.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "blender-copilot-{tag}-{}-{nanos}-{n}",
                std::process::id()
            ));
            if fs::create_dir(&path).is_ok() {
                restrict(&path);
                return Ok(TempFolder { path });
            }
        }
        Err(CoreError::Cli(
            "cannot create a temporary folder for the CLI".to_string(),
        ))
    }

    /// The folder path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes `name` in the folder; returns its path.
    pub fn write(&self, name: &str, text: &str) -> Result<PathBuf, CoreError> {
        let path = self.path.join(name);
        fs::write(&path, text)
            .map_err(|e| CoreError::Cli(format!("cannot write the prompt file: {e}")))?;
        Ok(path)
    }
}

#[cfg(unix)]
fn restrict(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn restrict(_path: &Path) {}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
