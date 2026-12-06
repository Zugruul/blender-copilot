//! Text to speech with the voice of the operating system: Windows SAPI
//! (System.Speech through PowerShell), espeak-ng on Linux, `say` on macOS.
//!
//! The text always goes on stdin and the options go in environment
//! variables, so no answer text and no setting is ever part of a command
//! line or a script.

use serde::Deserialize;

/// The most characters spoken from one answer.
pub const MAX_SPOKEN_CHARS: usize = 2000;

/// The longest voice name or path taken from a request.
const MAX_OPTION_CHARS: usize = 260;

/// The PowerShell script that speaks stdin. It reads the voice, the rate and
/// the output file from `COPILOT_TTS_VOICE`, `COPILOT_TTS_RATE` and
/// `COPILOT_TTS_OUT`.
const SAPI_SPEAK: &str = "$ErrorActionPreference = 'Stop'; \
Add-Type -AssemblyName System.Speech; \
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
if ($env:COPILOT_TTS_VOICE) { $s.SelectVoice($env:COPILOT_TTS_VOICE) }; \
$s.Rate = [int]$env:COPILOT_TTS_RATE; \
if ($env:COPILOT_TTS_OUT) { $s.SetOutputToWaveFile($env:COPILOT_TTS_OUT) } \
else { $s.SetOutputToDefaultAudioDevice() }; \
[Console]::InputEncoding = [System.Text.Encoding]::UTF8; \
$t = [Console]::In.ReadToEnd(); \
$s.Speak($t); \
$s.Dispose()";

/// The PowerShell script that lists the installed SAPI voices, one per line.
const SAPI_VOICES: &str = "Add-Type -AssemblyName System.Speech; \
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
(New-Object System.Speech.Synthesis.SpeechSynthesizer).GetInstalledVoices() | \
ForEach-Object { $_.VoiceInfo.Name }";

/// The TTS options of a request (from the Settings panel).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TtsOptions {
    /// The voice name; empty means the system default.
    pub voice: Option<String>,
    /// The rate, -10 (slow) to 10 (fast); 0 is normal.
    pub rate: Option<i32>,
    /// Write a WAV file here instead of playing (for tests and validation).
    pub out_file: Option<String>,
}

fn clean(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.chars().count() <= MAX_OPTION_CHARS)
}

impl TtsOptions {
    /// The voice, if set.
    pub fn voice(&self) -> Option<&str> {
        clean(&self.voice)
    }

    /// The rate, clamped to -10..=10.
    pub fn rate(&self) -> i32 {
        self.rate.unwrap_or(0).clamp(-10, 10)
    }

    /// The output file, if set.
    pub fn out_file(&self) -> Option<&str> {
        clean(&self.out_file)
    }
}

/// A TTS command: program, arguments and extra environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TtsCommand {
    /// The program name, looked up in PATH.
    pub program: String,
    /// The arguments.
    pub args: Vec<String>,
    /// Extra environment variables.
    pub env: Vec<(&'static str, String)>,
}

fn powershell(script: &str, env: Vec<(&'static str, String)>) -> TtsCommand {
    TtsCommand {
        program: "powershell.exe".to_string(),
        args: [
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
        env,
    }
}

/// The SAPI command that speaks stdin with `options`.
pub fn sapi_command(options: &TtsOptions) -> TtsCommand {
    let mut env = vec![("COPILOT_TTS_RATE", options.rate().to_string())];
    if let Some(voice) = options.voice() {
        env.push(("COPILOT_TTS_VOICE", voice.to_string()));
    }
    if let Some(out) = options.out_file() {
        env.push(("COPILOT_TTS_OUT", out.to_string()));
    }
    powershell(SAPI_SPEAK, env)
}

/// The SAPI command that lists the voices.
pub fn sapi_voices_command() -> TtsCommand {
    powershell(SAPI_VOICES, Vec::new())
}

/// espeak-ng arguments: text on stdin, rate in words per minute
/// (175 + 15 per rate step).
pub fn espeak_args(options: &TtsOptions) -> Vec<String> {
    let wpm = 175 + 15 * options.rate();
    let mut args = vec!["--stdin".to_string(), "-s".to_string(), wpm.to_string()];
    if let Some(voice) = options.voice() {
        args.extend(["-v".to_string(), voice.to_string()]);
    }
    if let Some(out) = options.out_file() {
        args.extend(["-w".to_string(), out.to_string()]);
    }
    args
}

/// macOS `say` arguments: text on stdin (`-f -`).
pub fn say_args(options: &TtsOptions) -> Vec<String> {
    let wpm = 175 + 15 * options.rate();
    let mut args = vec![
        "-f".to_string(),
        "-".to_string(),
        "-r".to_string(),
        wpm.to_string(),
    ];
    if let Some(voice) = options.voice() {
        args.extend(["-v".to_string(), voice.to_string()]);
    }
    if let Some(out) = options.out_file() {
        args.extend(["-o".to_string(), out.to_string()]);
    }
    args
}

/// The voice codes in `espeak-ng --voices` output (the Language column).
pub fn parse_espeak_voices(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().nth(1))
        .map(str::to_string)
        .collect()
}

/// The voice names in a voice list, one per line.
pub fn parse_lines(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Removes `[text](url)` links (keeps the text).
fn strip_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            after[close + 2..]
                .find(')')
                .map(|end| (close, close + 2 + end + 1))
        });
        match link {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The answer text as it is spoken: no JSON lines, code fences, markdown
/// marks or link targets; one line; at most [`MAX_SPOKEN_CHARS`] chars.
pub fn speakable(text: &str) -> String {
    let mut parts = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") || (line.starts_with('{') && line.ends_with('}')) {
            continue;
        }
        let line = strip_links(line.trim_start_matches('#').trim());
        let line = line.replace("**", "").replace("__", "").replace('`', "");
        if !line.trim().is_empty() {
            parts.push(line.trim().to_string());
        }
    }
    let mut spoken = String::new();
    for word in parts.join(" ").split_whitespace() {
        if spoken.chars().count() + word.chars().count() + 1 > MAX_SPOKEN_CHARS {
            break;
        }
        if !spoken.is_empty() {
            spoken.push(' ');
        }
        spoken.push_str(word);
    }
    spoken
}

/// The voice names in `say -v ?` output (the name before the language).
pub fn parse_say_voices(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter_map(|l| l.split("  ").next())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect()
}
