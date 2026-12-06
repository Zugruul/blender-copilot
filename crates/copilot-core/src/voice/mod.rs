//! Voice in and voice out, as child processes with time limits.
//!
//! - Listen: ffmpeg records the microphone to a temporary 16 kHz WAV
//!   ([`stt::record_args`]); on stop, whisper-cli turns it into text.
//! - Transcribe: the same with a WAV file from the request (file input mode,
//!   for script-driven validation without a microphone).
//! - Speak: the system voice reads the answer text from stdin; a new speak
//!   or a stop kills the running one. `out_file` writes a WAV instead.
//!
//! Every tool is optional. A missing tool gives an error answer with a
//! clear text; typing and the router keep working.

pub mod runner;
pub mod stt;
pub mod tts;

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::CoreError;
use crate::protocol::{error_response, Response};
use runner::{last_line, run, RunError, Running, StdinMode};
use stt::SttOptions;
use tts::TtsOptions;

/// whisper-cli time limit.
pub const WHISPER_TIMEOUT: Duration = Duration::from_secs(60);

/// ffmpeg device list and conversion time limit.
pub const FFMPEG_TIMEOUT: Duration = Duration::from_secs(10);

/// How long ffmpeg may take to finish its file after `q`.
pub const STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// The longest speech.
pub const SPEAK_TIMEOUT: Duration = Duration::from_secs(120);

/// How long a new recording must run before it counts as started.
const START_CHECK: Duration = Duration::from_millis(300);

/// The model used when the request names none.
pub const DEFAULT_MODEL: &str = "base.en";

/// Sub-folders of the voice folder that may hold a tool.
const TOOL_DIRS: &[&str] = &[
    "",
    "bin",
    "whisper",
    "whisper/Release",
    "whisper/bin",
    "whisper/build/bin",
    "ffmpeg/bin",
];

/// What to do when a tool is missing.
const FETCH_HINT: &str = "Run scripts/fetch_voice.py, or set the path in Copilot Settings.";

/// Reads a voice list.
type VoiceParser = fn(&str) -> Vec<String>;

/// The operating system, for the command lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// Windows: dshow, SAPI, `.exe` names.
    Windows,
    /// Linux: PulseAudio, espeak-ng.
    Linux,
    /// macOS: avfoundation, `say`.
    Mac,
}

impl Platform {
    /// The platform this core runs on.
    pub fn current() -> Platform {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::Mac
        } else {
            Platform::Linux
        }
    }

    /// The file name of a program.
    fn exe(self, name: &str) -> String {
        match self {
            Platform::Windows => format!("{name}.exe"),
            _ => name.to_string(),
        }
    }

    /// The name of the TTS engine.
    pub fn tts_engine(self) -> &'static str {
        match self {
            Platform::Windows => "Windows SAPI",
            Platform::Linux => "espeak-ng",
            Platform::Mac => "say",
        }
    }
}

/// Where the voice tools are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceEnv {
    /// The platform.
    pub platform: Platform,
    /// The voice folder (tools and models).
    pub voice_dir: PathBuf,
    /// The PATH to search last.
    pub path: Option<OsString>,
}

impl VoiceEnv {
    /// The real environment: `BLENDER_COPILOT_VOICE_DIR`, else
    /// `%LOCALAPPDATA%\blender-copilot\voice` (Windows),
    /// `~/Library/Application Support/blender-copilot/voice` (macOS) or
    /// `~/.local/share/blender-copilot/voice` (Linux); and `PATH`.
    pub fn from_env() -> VoiceEnv {
        let platform = Platform::current();
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let voice_dir = var("BLENDER_COPILOT_VOICE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let base = match platform {
                    Platform::Windows => var("LOCALAPPDATA").map(PathBuf::from),
                    Platform::Mac => var("HOME")
                        .map(|h| PathBuf::from(h).join("Library").join("Application Support")),
                    Platform::Linux => var("XDG_DATA_HOME")
                        .map(PathBuf::from)
                        .or_else(|| var("HOME").map(|h| PathBuf::from(h).join(".local/share"))),
                };
                base.unwrap_or_else(std::env::temp_dir)
                    .join("blender-copilot")
                    .join("voice")
            });
        VoiceEnv {
            platform,
            voice_dir,
            path: var("PATH"),
        }
    }

    fn tool(&self, setting: Option<&str>, name: &str) -> Option<PathBuf> {
        find_tool(
            setting,
            &self.voice_dir,
            &[&self.platform.exe(name)],
            self.path.as_deref(),
        )
    }
}

/// Finds a tool: the setting (when given, only it), then the voice folder
/// and its tool sub-folders, then PATH.
pub fn find_tool(
    setting: Option<&str>,
    voice_dir: &Path,
    names: &[&str],
    path: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(setting) = setting.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(setting);
        return path.is_file().then_some(path);
    }
    let in_voice = TOOL_DIRS.iter().map(|sub| voice_dir.join(sub));
    let in_path = path.into_iter().flat_map(std::env::split_paths);
    in_voice
        .chain(in_path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// The model file: a path as it is, else `ggml-<name>.bin` in the voice
/// folder ([`DEFAULT_MODEL`] when empty).
pub fn model_path(name: &str, voice_dir: &Path) -> PathBuf {
    let name = name.trim();
    if name.contains('/') || name.contains('\\') || name.ends_with(".bin") {
        return PathBuf::from(name);
    }
    let name = if name.is_empty() { DEFAULT_MODEL } else { name };
    voice_dir.join(format!("ggml-{name}.bin"))
}

/// Whether an engine can run, for the Settings panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EngineStatus {
    /// `true` when every tool and file is there.
    pub ready: bool,
    /// The engine name.
    pub engine: &'static str,
    /// What is missing, with what to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// A voice request that runs on a worker thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceJob {
    /// Start recording.
    ListenStart {
        /// The request id.
        id: u64,
        /// The STT options.
        stt: SttOptions,
    },
    /// Stop recording and transcribe.
    ListenStop {
        /// The request id.
        id: u64,
    },
    /// Transcribe a WAV file.
    Transcribe {
        /// The request id.
        id: u64,
        /// The audio file.
        file: String,
        /// The STT options.
        stt: SttOptions,
    },
    /// Speak an answer.
    Speak {
        /// The request id.
        id: u64,
        /// The answer text (markdown and highlight lines are removed).
        text: String,
        /// The TTS options.
        tts: TtsOptions,
    },
    /// List the voices.
    Voices {
        /// The request id.
        id: u64,
        /// The TTS options.
        tts: TtsOptions,
    },
}

struct Recording {
    running: Running,
    wav: PathBuf,
    started: Instant,
    stt: SttOptions,
}

#[derive(Default)]
struct State {
    recording: Option<Recording>,
    /// The id of the speak request and its child.
    speaking: Option<(u64, Running)>,
}

/// The voice engine of a session.
pub struct Voice {
    env: VoiceEnv,
    state: Mutex<State>,
    files: AtomicU64,
}

impl fmt::Debug for Voice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Voice")
            .field("env", &self.env)
            .finish_non_exhaustive()
    }
}

fn stt_unavailable(what: &str) -> CoreError {
    CoreError::SttUnavailable(format!("{what}. {FETCH_HINT}"))
}

impl Voice {
    /// Creates the engine.
    pub fn new(env: VoiceEnv) -> Voice {
        Voice {
            env,
            state: Mutex::new(State::default()),
            files: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while the lock was held leaves no half-done state behind.
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A new private temporary WAV file; see [`create_temp_wav`].
    fn temp_wav(&self, tag: &str) -> Result<PathBuf, CoreError> {
        let n = self.files.fetch_add(1, Ordering::Relaxed);
        let clock = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        // Not a secret: create_new makes a guessed name harmless.
        let seed = clock ^ n.rotate_left(32) ^ u64::from(std::process::id()).rotate_left(16);
        create_temp_wav(&std::env::temp_dir(), tag, seed)
            .map_err(|e| CoreError::SttFailed(format!("no temporary file for the audio: {e}")))
    }

    /// The whisper-cli path and the model path, or what is missing.
    fn whisper(&self, stt: &SttOptions) -> Result<(PathBuf, PathBuf), CoreError> {
        let whisper = self
            .env
            .tool(stt.whisper_setting(), "whisper-cli")
            .ok_or_else(|| stt_unavailable("whisper-cli (whisper.cpp) was not found"))?;
        let model = model_path(stt.model(), &self.env.voice_dir);
        if !model.is_file() {
            return Err(stt_unavailable(&format!(
                "The speech model {} was not found",
                model.display()
            )));
        }
        Ok((whisper, model))
    }

    fn ffmpeg(&self, stt: &SttOptions) -> Option<PathBuf> {
        self.env.tool(stt.ffmpeg_setting(), "ffmpeg")
    }

    fn tts_program(&self) -> Option<PathBuf> {
        let name = match self.env.platform {
            Platform::Windows => "powershell",
            Platform::Linux => "espeak-ng",
            Platform::Mac => "say",
        };
        self.env.tool(None, name)
    }

    /// Whether listening and speaking can run.
    pub fn status(&self, stt: &SttOptions) -> (EngineStatus, EngineStatus) {
        let stt_problem = if self.ffmpeg(stt).is_none() {
            Some(format!("ffmpeg was not found. {FETCH_HINT}"))
        } else {
            self.whisper(stt).err().map(|e| e.to_string())
        };
        let tts_problem = self
            .tts_program()
            .is_none()
            .then(|| match self.env.platform {
                Platform::Linux => {
                    "espeak-ng was not found: install it (apt install espeak-ng).".to_string()
                }
                Platform::Windows => "powershell.exe was not found in PATH.".to_string(),
                Platform::Mac => "say was not found in PATH.".to_string(),
            });
        (
            EngineStatus {
                ready: stt_problem.is_none(),
                engine: "whisper.cpp",
                problem: stt_problem,
            },
            EngineStatus {
                ready: tts_problem.is_none(),
                engine: self.env.platform.tts_engine(),
                problem: tts_problem,
            },
        )
    }

    /// Runs a voice job; `emit` gets each reply line.
    pub fn run(&self, job: VoiceJob, emit: &mut dyn FnMut(Response)) {
        let started = Instant::now();
        let id = match &job {
            VoiceJob::ListenStart { id, .. }
            | VoiceJob::ListenStop { id }
            | VoiceJob::Transcribe { id, .. }
            | VoiceJob::Speak { id, .. }
            | VoiceJob::Voices { id, .. } => *id,
        };
        let result = match job {
            VoiceJob::ListenStart { id, stt } => self.listen_start(id, &stt),
            VoiceJob::ListenStop { id } => self.listen_stop(id, started),
            VoiceJob::Transcribe { id, file, stt } => {
                self.transcribe_file(id, Path::new(&file), &stt, started)
            }
            VoiceJob::Speak { id, text, tts } => self.speak(id, &text, &tts, emit),
            VoiceJob::Voices { id, tts: _ } => self.voices(id),
        };
        match result {
            Ok(Some(response)) => emit(response),
            Ok(None) => {}
            Err(error) => emit(error_response(
                Some(id),
                &error,
                started.elapsed().as_secs_f64() * 1000.0,
            )),
        }
    }

    fn microphone(&self, ffmpeg: &Path, stt: &SttOptions) -> Result<String, CoreError> {
        if !stt.device().is_empty() || self.env.platform != Platform::Windows {
            return Ok(stt.device().to_string());
        }
        let out = run(ffmpeg, &stt::list_devices_args(), None, &[], FFMPEG_TIMEOUT)
            .map_err(|e| CoreError::SttFailed(format!("ffmpeg could not list devices: {e:?}")))?;
        stt::dshow_devices(&out.stderr)
            .into_iter()
            .next()
            .ok_or_else(|| {
                CoreError::NoMicrophone(
                    "ffmpeg lists no audio input device. Plug in a microphone and allow \
                     microphone access in Windows Settings > Privacy & security > Microphone"
                        .to_string(),
                )
            })
    }

    fn listen_start(&self, id: u64, stt: &SttOptions) -> Result<Option<Response>, CoreError> {
        let ffmpeg = self.ffmpeg(stt).ok_or_else(|| {
            stt_unavailable("ffmpeg was not found, so the microphone cannot be recorded")
        })?;
        self.whisper(stt)?;
        if self.lock().recording.is_some() {
            return Err(CoreError::ListenBusy);
        }
        let device = self.microphone(&ffmpeg, stt)?;
        let wav = self.temp_wav("listen")?;
        let args = stt::record_args(self.env.platform, &device, stt.max_seconds(), &wav);
        let mut running = match Running::spawn(&ffmpeg, &args, StdinMode::Keep, &[]) {
            Ok(running) => running,
            Err(e) => {
                remove(&wav);
                return Err(CoreError::SttFailed(format!("ffmpeg did not start: {e:?}")));
            }
        };
        thread::sleep(START_CHECK);
        if let Ok(Some(out)) = running.poll() {
            remove(&wav);
            let detail = last_line(&out.stderr);
            return Err(CoreError::NoMicrophone(if detail.is_empty() {
                "ffmpeg stopped at once".to_string()
            } else {
                detail
            }));
        }
        let mut state = self.lock();
        if state.recording.is_some() {
            running.kill();
            remove(&wav);
            return Err(CoreError::ListenBusy);
        }
        state.recording = Some(Recording {
            running,
            wav,
            started: Instant::now(),
            stt: stt.clone(),
        });
        Ok(Some(Response::Listening { id }))
    }

    /// "Listen" pressed again before the answer: stops and drops the
    /// recording.
    pub fn listen_cancel(&self) {
        let recording = self.lock().recording.take();
        if let Some(mut recording) = recording {
            recording.running.kill();
            remove(&recording.wav);
        }
    }

    fn listen_stop(&self, id: u64, started: Instant) -> Result<Option<Response>, CoreError> {
        let recording = self.lock().recording.take();
        let Some(mut recording) = recording else {
            return Err(CoreError::SttFailed(
                "not listening; press Listen first".to_string(),
            ));
        };
        let audio_ms = recording.started.elapsed().as_secs_f64() * 1000.0;
        recording.running.send("q");
        let wav = recording.wav.clone();
        let stopped = recording.running.wait(STOP_TIMEOUT);
        let size = std::fs::metadata(&wav).map(|m| m.len()).unwrap_or(0);
        if size <= 44 {
            remove(&wav);
            let detail = stopped.map(|o| last_line(&o.stderr)).unwrap_or_default();
            return Err(CoreError::NoMicrophone(
                format!("no audio was recorded {detail}").trim().to_string(),
            ));
        }
        let text = self.whisper_text(&wav, &recording.stt);
        remove(&wav);
        Ok(Some(Response::Transcript {
            id,
            text: text?,
            audio_ms: Some(audio_ms),
            latency_ms: started.elapsed().as_secs_f64() * 1000.0,
        }))
    }

    fn transcribe_file(
        &self,
        id: u64,
        file: &Path,
        stt: &SttOptions,
        started: Instant,
    ) -> Result<Option<Response>, CoreError> {
        if !file.is_file() {
            return Err(CoreError::SttFailed(format!(
                "the audio file {} was not found",
                file.display()
            )));
        }
        self.whisper(stt)?;
        // ffmpeg, when there, turns any audio into the 16 kHz WAV whisper wants.
        let converted = self.ffmpeg(stt).and_then(|ffmpeg| {
            let out = self.temp_wav("convert").ok()?;
            let args = stt::convert_args(file, &out);
            match run(&ffmpeg, &args, None, &[], FFMPEG_TIMEOUT) {
                Ok(o) if o.success => Some(out),
                _ => {
                    remove(&out);
                    None
                }
            }
        });
        let text = self.whisper_text(converted.as_deref().unwrap_or(file), stt);
        if let Some(out) = &converted {
            remove(out);
        }
        Ok(Some(Response::Transcript {
            id,
            text: text?,
            audio_ms: None,
            latency_ms: started.elapsed().as_secs_f64() * 1000.0,
        }))
    }

    fn whisper_text(&self, wav: &Path, stt: &SttOptions) -> Result<String, CoreError> {
        let (whisper, model) = self.whisper(stt)?;
        let threads = thread::available_parallelism().map_or(4, |n| n.get().min(8));
        let args = stt::whisper_args(&model, wav, stt.language(), threads);
        match run(&whisper, &args, None, &[], WHISPER_TIMEOUT) {
            Ok(out) if out.success => Ok(stt::parse_transcript(&out.stdout)),
            Ok(out) => Err(CoreError::SttFailed(format!(
                "whisper-cli failed: {}",
                last_line(&out.stderr)
            ))),
            Err(RunError::Timeout) => Err(CoreError::SttTimeout),
            Err(RunError::NotFound) => Err(stt_unavailable("whisper-cli could not be started")),
            Err(RunError::Io(e)) => Err(CoreError::SttFailed(e)),
        }
    }

    fn tts_command(&self, tts: &TtsOptions) -> (Vec<String>, Vec<(&'static str, String)>) {
        match self.env.platform {
            Platform::Windows => {
                let cmd = tts::sapi_command(tts);
                (cmd.args, cmd.env)
            }
            Platform::Linux => (tts::espeak_args(tts), Vec::new()),
            Platform::Mac => (tts::say_args(tts), Vec::new()),
        }
    }

    fn speak(
        &self,
        id: u64,
        text: &str,
        tts: &TtsOptions,
        emit: &mut dyn FnMut(Response),
    ) -> Result<Option<Response>, CoreError> {
        let program = self.tts_program().ok_or_else(|| {
            CoreError::TtsUnavailable(format!("{} was not found", self.env.platform.tts_engine()))
        })?;
        self.speak_stop();
        let spoken = tts::speakable(text);
        emit(Response::Speaking { id });
        if spoken.is_empty() {
            return Ok(Some(Response::Spoken {
                id,
                cancelled: false,
            }));
        }
        let (args, env) = self.tts_command(tts);
        let env: Vec<(&str, String)> = env.into_iter().collect();
        let running = Running::spawn(&program, &args, StdinMode::Text(spoken), &env)
            .map_err(|e| CoreError::TtsFailed(format!("the voice did not start: {e:?}")))?;
        // Store and stop under one lock: a speech that started at the same
        // time is killed, not dropped while it still talks.
        let replaced = self.lock().speaking.replace((id, running));
        if let Some((_, mut old)) = replaced {
            old.kill();
        }
        let deadline = Instant::now() + SPEAK_TIMEOUT;
        loop {
            {
                let mut state = self.lock();
                let ours = matches!(&state.speaking, Some((current, _)) if *current == id);
                if !ours {
                    return Ok(Some(Response::Spoken {
                        id,
                        cancelled: true,
                    }));
                }
                let finished = match state.speaking.as_mut() {
                    Some((_, running)) => running.poll(),
                    None => Ok(None),
                };
                match finished {
                    Ok(Some(out)) => {
                        state.speaking = None;
                        return if out.success {
                            Ok(Some(Response::Spoken {
                                id,
                                cancelled: false,
                            }))
                        } else {
                            Err(CoreError::TtsFailed(last_line(&out.stderr)))
                        };
                    }
                    Ok(None) if Instant::now() >= deadline => {
                        if let Some((_, mut running)) = state.speaking.take() {
                            running.kill();
                        }
                        return Err(CoreError::TtsFailed(
                            "the speech took over 120 s".to_string(),
                        ));
                    }
                    Ok(None) => {}
                    Err(e) => {
                        state.speaking = None;
                        return Err(CoreError::TtsFailed(format!("{e:?}")));
                    }
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Stops the running speech, if any.
    pub fn speak_stop(&self) {
        let speaking = self.lock().speaking.take();
        if let Some((_, mut running)) = speaking {
            running.kill();
        }
    }

    fn voices(&self, id: u64) -> Result<Option<Response>, CoreError> {
        let program = self.tts_program().ok_or_else(|| {
            CoreError::TtsUnavailable(format!("{} was not found", self.env.platform.tts_engine()))
        })?;
        let (cmd_args, parse): (Vec<String>, VoiceParser) = match self.env.platform {
            Platform::Windows => (tts::sapi_voices_command().args, tts::parse_lines),
            Platform::Linux => (vec!["--voices".to_string()], tts::parse_espeak_voices),
            Platform::Mac => (
                vec!["-v".to_string(), "?".to_string()],
                tts::parse_say_voices,
            ),
        };
        let out = run(&program, &cmd_args, None, &[], FFMPEG_TIMEOUT)
            .map_err(|e| CoreError::TtsFailed(format!("{e:?}")))?;
        Ok(Some(Response::Voices {
            id,
            voices: parse(&out.stdout),
        }))
    }

    /// Stops recording and speech (the addon is gone).
    pub fn shutdown(&self) {
        self.listen_cancel();
        self.speak_stop();
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// How many names [`create_temp_wav`] tries.
const TEMP_ATTEMPTS: u64 = 32;

/// Creates a new, empty WAV file in `dir` that nobody else made first:
/// `blender-copilot-<pid>-<tag>-<seed + i in hex>.wav` with `create_new`
/// (never through an existing file or link), readable by the owner only on
/// Unix. ffmpeg then writes the audio into it.
pub fn create_temp_wav(dir: &Path, tag: &str, seed: u64) -> std::io::Result<PathBuf> {
    let mut last = std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name");
    for i in 0..TEMP_ATTEMPTS {
        let path = dir.join(format!(
            "blender-copilot-{}-{tag}-{:x}.wav",
            std::process::id(),
            seed.wrapping_add(i)
        ));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

/// Removes a temporary file; a missing file is fine.
fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}
