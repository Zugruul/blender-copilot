//! Speech to text: ffmpeg records the microphone, whisper.cpp's
//! `whisper-cli` turns the WAV into text. This module builds the command
//! lines and reads the tools' output; [`super::Voice`] runs them.

use std::path::Path;

use serde::Deserialize;

use super::Platform;

/// Default recording limit, in seconds.
pub const DEFAULT_MAX_SECONDS: u32 = 30;

/// Highest recording limit, in seconds.
pub const MAX_SECONDS: u32 = 60;

/// The longest device or path string taken from a request.
const MAX_OPTION_CHARS: usize = 260;

/// The STT options of a request (from the Settings panel).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SttOptions {
    /// Path of ffmpeg; empty means: look in the voice folder, then PATH.
    pub ffmpeg: Option<String>,
    /// Path of whisper-cli; empty means: look in the voice folder, then PATH.
    pub whisper: Option<String>,
    /// A model name (`base.en`) or a path to a ggml model file.
    pub model: Option<String>,
    /// The microphone; empty means the first one (Windows) or the default.
    pub device: Option<String>,
    /// The spoken language: `en` (default), another 2 or 3 letter code, or `auto`.
    pub language: Option<String>,
    /// The recording limit in seconds (1 to 60, default 30).
    pub max_seconds: Option<u32>,
}

fn clean(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.chars().count() <= MAX_OPTION_CHARS)
}

impl SttOptions {
    /// The ffmpeg path setting, if any.
    pub fn ffmpeg_setting(&self) -> Option<&str> {
        clean(&self.ffmpeg)
    }

    /// The whisper-cli path setting, if any.
    pub fn whisper_setting(&self) -> Option<&str> {
        clean(&self.whisper)
    }

    /// The model name or path ("" means the default model).
    pub fn model(&self) -> &str {
        clean(&self.model).unwrap_or("")
    }

    /// The device setting ("" means the default device).
    pub fn device(&self) -> &str {
        clean(&self.device).unwrap_or("")
    }

    /// The language code; anything that is not 2 or 3 lowercase letters or
    /// `auto` gives `en`.
    pub fn language(&self) -> &str {
        match clean(&self.language) {
            Some(code)
                if code == "auto"
                    || ((2..=3).contains(&code.len())
                        && code.chars().all(|c| c.is_ascii_lowercase())) =>
            {
                code
            }
            _ => "en",
        }
    }

    /// The recording limit, 1 to [`MAX_SECONDS`].
    pub fn max_seconds(&self) -> u32 {
        self.max_seconds
            .unwrap_or(DEFAULT_MAX_SECONDS)
            .clamp(1, MAX_SECONDS)
    }
}

/// ffmpeg arguments that record `device` to a 16 kHz mono WAV at `out`, for
/// at most `max_seconds`.
pub fn record_args(platform: Platform, device: &str, max_seconds: u32, out: &Path) -> Vec<String> {
    let (format, input) = match platform {
        Platform::Windows => ("dshow", format!("audio={device}")),
        Platform::Linux => (
            "pulse",
            if device.is_empty() { "default" } else { device }.to_string(),
        ),
        Platform::Mac => (
            "avfoundation",
            format!(":{}", if device.is_empty() { "0" } else { device }),
        ),
    };
    [
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        format,
        "-i",
        &input,
        "-ac",
        "1",
        "-ar",
        "16000",
        "-t",
        &max_seconds.to_string(),
        "-y",
        &out.to_string_lossy(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// ffmpeg arguments that list the DirectShow devices (on stderr).
pub fn list_devices_args() -> Vec<String> {
    [
        "-hide_banner",
        "-list_devices",
        "true",
        "-f",
        "dshow",
        "-i",
        "dummy",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// ffmpeg arguments that turn any audio file into a 16 kHz mono WAV.
pub fn convert_args(input: &Path, out: &Path) -> Vec<String> {
    vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-i".to_string(),
        input.to_string_lossy().into_owned(),
        "-ac".to_string(),
        "1".to_string(),
        "-ar".to_string(),
        "16000".to_string(),
        "-y".to_string(),
        out.to_string_lossy().into_owned(),
    ]
}

/// The audio device names in ffmpeg's DirectShow list (stderr text).
pub fn dshow_devices(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .filter(|line| line.trim_end().ends_with("(audio)"))
        .filter_map(|line| {
            let start = line.find('"')? + 1;
            let len = line[start..].find('"')?;
            Some(line[start..start + len].to_string())
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// whisper-cli arguments: plain text on stdout, no timestamps, no progress.
pub fn whisper_args(model: &Path, wav: &Path, language: &str, threads: usize) -> Vec<String> {
    vec![
        "-m".to_string(),
        model.to_string_lossy().into_owned(),
        "-f".to_string(),
        wav.to_string_lossy().into_owned(),
        "-l".to_string(),
        language.to_string(),
        "-t".to_string(),
        threads.to_string(),
        "-nt".to_string(),
        "-np".to_string(),
    ]
}

/// The spoken text in whisper-cli's stdout: timestamps, `[BLANK_AUDIO]` and
/// `(noise)` markers removed, lines joined with one space.
pub fn parse_transcript(stdout: &str) -> String {
    let mut words = Vec::new();
    for line in stdout.lines() {
        let mut line = line.trim();
        if line.starts_with('[') && line.contains("-->") {
            line = line.find(']').map_or("", |end| line[end + 1..].trim());
        }
        let marker = (line.starts_with('[') && line.ends_with(']'))
            || (line.starts_with('(') && line.ends_with(')'));
        if line.is_empty() || marker {
            continue;
        }
        words.extend(line.split_whitespace().map(str::to_string));
    }
    words.join(" ")
}
