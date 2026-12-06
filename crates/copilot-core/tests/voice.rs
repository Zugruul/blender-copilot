//! Tests for voice in (speech to text) and voice out (text to speech).
//!
//! No test needs a microphone, speakers, ffmpeg, whisper.cpp or a TTS
//! engine: command lines are checked as data, and the round trips use small
//! fake tool scripts (Unix only) in a temporary folder.

use std::path::{Path, PathBuf};
use std::time::Duration;

use copilot_core::voice::runner::{run, RunError};
use copilot_core::voice::stt::{
    dshow_devices, parse_transcript, record_args, whisper_args, SttOptions,
};
use copilot_core::voice::tts::{
    espeak_args, parse_espeak_voices, sapi_command, speakable, TtsOptions,
};
use copilot_core::voice::{create_temp_wav, find_tool, model_path, Platform};

// -- Speech to text: command lines ------------------------------------------------

#[test]
fn ffmpeg_records_16_khz_mono_wav_on_each_platform() {
    let out = Path::new("rec.wav");
    let win = record_args(Platform::Windows, "Microphone (Realtek Audio)", 30, out);
    assert_eq!(
        win,
        [
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "dshow",
            "-i",
            "audio=Microphone (Realtek Audio)",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-t",
            "30",
            "-y",
            "rec.wav"
        ]
    );
    let linux = record_args(Platform::Linux, "", 10, out);
    assert!(linux.windows(2).any(|w| w == ["-f", "pulse"]), "{linux:?}");
    assert!(
        linux.windows(2).any(|w| w == ["-i", "default"]),
        "{linux:?}"
    );
    let mac = record_args(Platform::Mac, "", 10, out);
    assert!(
        mac.windows(2).any(|w| w == ["-f", "avfoundation"]),
        "{mac:?}"
    );
    assert!(mac.windows(2).any(|w| w == ["-i", ":0"]), "{mac:?}");
}

#[test]
fn the_dshow_device_list_gives_the_audio_devices_only() {
    let stderr = r#"[dshow @ 000001] "Integrated Camera" (video)
[dshow @ 000001]   Alternative name "@device_pnp_\\?\usb#vid"
[dshow @ 000001] "Microphone Array (Realtek(R) Audio)" (audio)
[dshow @ 000001]   Alternative name "@device_cm_{33D9A762}\wave_{A1}"
[dshow @ 000001] "Headset (Jabra)" (audio)
dummy: Immediate exit requested"#;
    assert_eq!(
        dshow_devices(stderr),
        ["Microphone Array (Realtek(R) Audio)", "Headset (Jabra)"]
    );
    assert!(dshow_devices("dummy: Immediate exit requested").is_empty());
}

#[test]
fn whisper_cli_gets_the_model_the_file_and_the_language_without_timestamps() {
    let args = whisper_args(Path::new("m/ggml-base.en.bin"), Path::new("a.wav"), "en", 4);
    assert_eq!(
        args,
        [
            "-m",
            "m/ggml-base.en.bin",
            "-f",
            "a.wav",
            "-l",
            "en",
            "-t",
            "4",
            "-nt",
            "-np"
        ]
    );
}

#[test]
fn the_transcript_drops_blank_markers_timestamps_and_extra_space() {
    let out =
        "\n [00:00:00.000 --> 00:00:02.000]   How do I extrude?\n[BLANK_AUDIO]\n  the top face \n";
    assert_eq!(parse_transcript(out), "How do I extrude? the top face");
    assert_eq!(parse_transcript("[BLANK_AUDIO]\n(silence)\n"), "");
}

#[test]
fn model_names_map_to_files_in_the_voice_folder() {
    let dir = Path::new("/v");
    assert_eq!(
        model_path("base.en", dir),
        PathBuf::from("/v/ggml-base.en.bin")
    );
    assert_eq!(model_path("", dir), PathBuf::from("/v/ggml-base.en.bin"));
    assert_eq!(model_path("/x/my.bin", dir), PathBuf::from("/x/my.bin"));
}

#[test]
fn stt_options_have_safe_defaults_and_cap_the_length() {
    let opts: SttOptions = serde_json::from_str("{}").unwrap();
    assert_eq!(opts.language(), "en");
    assert_eq!(opts.max_seconds(), 30);
    let opts: SttOptions = serde_json::from_str(r#"{"max_seconds": 600}"#).unwrap();
    assert_eq!(opts.max_seconds(), 60);
    let opts: SttOptions = serde_json::from_str(r#"{"language": "en; rm -rf /"}"#).unwrap();
    assert_eq!(opts.language(), "en", "a bad language falls back to en");
}

// -- Text to speech ------------------------------------------------------------------

#[test]
fn speakable_text_has_no_markdown_links_or_json_lines() {
    let text = "**Extrude**: press `E`.\n1. See [the manual](https://docs.blender.org).\n{\"highlight\":{\"kind\":\"none\"}}";
    assert_eq!(speakable(text), "Extrude: press E. 1. See the manual.");
    assert!(speakable(&"word ".repeat(2000)).chars().count() <= 2000);
}

#[test]
fn sapi_reads_voice_rate_and_output_from_the_environment_never_from_the_command_line() {
    let opts = TtsOptions {
        voice: Some("Microsoft Zira Desktop".into()),
        rate: Some(3),
        out_file: Some("C:\\out.wav".into()),
    };
    let cmd = sapi_command(&opts);
    assert_eq!(cmd.program, "powershell.exe");
    assert!(cmd.args.iter().any(|a| a == "-NoProfile"));
    let script = cmd.args.last().unwrap();
    assert!(script.contains("System.Speech"), "{script}");
    assert!(script.contains("[Console]::In.ReadToEnd()"), "{script}");
    assert!(
        !script.contains("Zira") && !script.contains("out.wav"),
        "{script}"
    );
    let env: Vec<(&str, &str)> = cmd.env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    assert!(env.contains(&("COPILOT_TTS_VOICE", "Microsoft Zira Desktop")));
    assert!(env.contains(&("COPILOT_TTS_RATE", "3")));
    assert!(env.contains(&("COPILOT_TTS_OUT", "C:\\out.wav")));
    // The rate is clamped to SAPI's -10..10.
    let fast = sapi_command(&TtsOptions {
        rate: Some(99),
        ..TtsOptions::default()
    });
    assert!(fast
        .env
        .iter()
        .any(|(k, v)| *k == "COPILOT_TTS_RATE" && v == "10"));
}

#[test]
fn espeak_reads_text_on_stdin_with_a_rate_in_words_per_minute() {
    let args = espeak_args(&TtsOptions {
        voice: Some("en-us".into()),
        rate: Some(2),
        out_file: Some("/tmp/o.wav".into()),
    });
    assert_eq!(
        args,
        ["--stdin", "-s", "205", "-v", "en-us", "-w", "/tmp/o.wav"]
    );
    assert_eq!(
        espeak_args(&TtsOptions::default()),
        ["--stdin", "-s", "175"]
    );
}

#[test]
fn espeak_voices_are_read_from_the_language_column() {
    let out = "Pty Language       Age/Gender VoiceName          File                 Other Languages\n 5  af              --/M      Afrikaans          gmw/af\n 2  en-us           --/M      English_(America)  gmw/en-US            (en 3)\n";
    assert_eq!(parse_espeak_voices(out), ["af", "en-us"]);
}

// -- Tools and the runner --------------------------------------------------------

#[test]
fn a_tool_is_found_in_settings_then_the_voice_folder_then_path() {
    let root = tempdir("find");
    let voice = root.join("voice");
    let bin = root.join("bin");
    std::fs::create_dir_all(voice.join("whisper").join("Release")).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let in_voice = voice.join("whisper").join("Release").join("whisper-cli");
    let in_path = bin.join("whisper-cli");
    std::fs::write(&in_voice, "").unwrap();
    std::fs::write(&in_path, "").unwrap();
    let path_var = std::env::join_paths([&bin]).unwrap();
    let names = ["whisper-cli"];
    assert_eq!(
        find_tool(None, &voice, &names, Some(&path_var)),
        Some(in_voice.clone())
    );
    let explicit = root.join("custom");
    std::fs::write(&explicit, "").unwrap();
    assert_eq!(
        find_tool(explicit.to_str(), &voice, &names, Some(&path_var)),
        Some(explicit)
    );
    std::fs::remove_file(&in_voice).unwrap();
    assert_eq!(
        find_tool(None, &voice, &names, Some(&path_var)),
        Some(in_path)
    );
    assert_eq!(
        find_tool(None, &voice, &["nothing-here"], Some(&path_var)),
        None
    );
    assert_eq!(find_tool(Some("/no/such/tool"), &voice, &names, None), None);
}

#[test]
fn a_missing_program_is_not_found() {
    let err = run(
        Path::new("/no/such/program-xyz"),
        &[],
        None,
        &[],
        Duration::from_secs(1),
    )
    .unwrap_err();
    assert!(matches!(err, RunError::NotFound), "{err:?}");
}

#[cfg(unix)]
#[test]
fn the_runner_kills_a_child_that_runs_too_long() {
    let started = std::time::Instant::now();
    let err = run(
        Path::new("/bin/sh"),
        &["-c".into(), "sleep 5".into()],
        None,
        &[],
        Duration::from_millis(200),
    )
    .unwrap_err();
    assert!(matches!(err, RunError::Timeout), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[cfg(unix)]
#[test]
fn the_runner_passes_stdin_and_env_and_reports_a_failed_exit() {
    let out = run(
        Path::new("/bin/sh"),
        &["-c".into(), "printf '%s|' \"$COPILOT_X\"; cat".into()],
        Some("hello"),
        &[("COPILOT_X", "v1".to_string())],
        Duration::from_secs(5),
    )
    .unwrap();
    assert!(out.success);
    assert_eq!(out.stdout, "v1|hello");
    let err = run(
        Path::new("/bin/sh"),
        &["-c".into(), "echo boom >&2; exit 3".into()],
        None,
        &[],
        Duration::from_secs(5),
    )
    .unwrap();
    assert!(!err.success);
    assert_eq!(err.stderr.trim(), "boom");
}

#[test]
fn a_temp_wav_is_a_new_file_and_skips_names_that_exist() {
    // Review round 1 finding 7: never write through a file or link someone
    // else put at the name.
    let dir = tempdir("tempwav");
    let first = create_temp_wav(&dir, "listen", 0x10).unwrap();
    assert!(first.is_file());
    let name = first.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("blender-copilot-") && name.ends_with(".wav"),
        "{name}"
    );
    // The same seed again: the first name exists, so the next one is used.
    let second = create_temp_wav(&dir, "listen", 0x10).unwrap();
    assert_ne!(first, second);
    #[cfg(unix)]
    {
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, "keep").unwrap();
        let third_name = dir.join(
            second
                .file_name()
                .unwrap()
                .to_string_lossy()
                .replace("-11.wav", "-12.wav"),
        );
        std::os::unix::fs::symlink(&victim, &third_name).unwrap();
        let third = create_temp_wav(&dir, "listen", 0x10).unwrap();
        assert_ne!(third, third_name, "a planted link is never used");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&third).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "only the owner can read the recording");
    }
}

// -- Protocol round trips with fake tools (Unix) -----------------------------------

fn tempdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "copilot-voice-test-{}-{tag}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
mod round_trips {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use copilot_core::llm::KeySource;
    use copilot_core::protocol::{dispatch, Dispatch, Response};
    use copilot_core::session::Session;
    use copilot_core::voice::{Platform, VoiceEnv};
    use serde_json::Value;

    use super::tempdir;

    fn script(dir: &Path, name: &str, body: &str) {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn session(voice_dir: &Path, path_dir: &Path) -> Session {
        let env = VoiceEnv {
            platform: Platform::Linux,
            voice_dir: voice_dir.to_path_buf(),
            path: Some(std::env::join_paths([path_dir]).unwrap()),
        };
        Session::with_voice(KeySource::Fixed(None), env)
    }

    /// Runs a line; a voice job runs at once and every reply is collected.
    fn replies(s: &Session, line: &str) -> Vec<Value> {
        let mut out = Vec::new();
        match dispatch(s, line) {
            Dispatch::Reply(r) => out.push(serde_json::to_value(r).unwrap()),
            Dispatch::Llm(_) => panic!("unexpected LLM job"),
            Dispatch::Voice(job) => s.voice().run(job, &mut |r: Response| {
                out.push(serde_json::to_value(r).unwrap())
            }),
            Dispatch::Task(task) => s.run_task(task, &mut |r: Response| {
                out.push(serde_json::to_value(r).unwrap())
            }),
        }
        out
    }

    #[test]
    fn status_says_what_is_missing_for_voice() {
        let empty = tempdir("status");
        let s = session(&empty, &empty);
        let v = &replies(&s, r#"{"type":"status","id":1}"#)[0];
        assert_eq!(v["stt"]["ready"], false);
        let problem = v["stt"]["problem"].as_str().unwrap();
        assert!(problem.contains("ffmpeg"), "{problem}");
        assert_eq!(v["tts"]["ready"], false);
        assert!(v["tts"]["problem"].as_str().unwrap().contains("espeak-ng"));
        assert_eq!(v["tts"]["engine"], "espeak-ng");
    }

    #[test]
    fn listen_without_ffmpeg_gives_a_clear_message_and_typing_still_works() {
        let empty = tempdir("noffmpeg");
        let s = session(&empty, &empty);
        let v = &replies(&s, r#"{"type":"listen_start","id":2}"#)[0];
        assert_eq!(v["code"], "stt_unavailable");
        let text = v["text"].as_str().unwrap();
        assert!(text.contains("ffmpeg") && text.contains("type"), "{text}");
        let v = &replies(
            &s,
            r#"{"type":"ask","id":3,"question":"how do I extrude?"}"#,
        )[0];
        assert_eq!(v["source"], "router");
    }

    #[test]
    fn listen_with_no_microphone_says_so() {
        let dir = tempdir("nomic");
        script(&dir, "ffmpeg", "echo 'default: No such device' >&2; exit 1");
        script(&dir, "whisper-cli", "echo hi");
        std::fs::write(dir.join("ggml-base.en.bin"), "m").unwrap();
        let s = session(&dir, &dir);
        let v = &replies(&s, r#"{"type":"listen_start","id":4}"#)[0];
        assert_eq!(v["code"], "no_microphone");
        assert!(
            v["text"].as_str().unwrap().contains("No such device"),
            "{v}"
        );
    }

    #[test]
    fn transcribe_reads_a_wav_file_with_whisper() {
        let dir = tempdir("transcribe");
        script(
            &dir,
            "whisper-cli",
            "echo ' [00:00:00.000 --> 00:00:01.000]  how do I bevel'",
        );
        std::fs::write(dir.join("ggml-base.en.bin"), "m").unwrap();
        let wav = dir.join("q.wav");
        std::fs::write(&wav, "RIFF").unwrap();
        let s = session(&dir, &dir);
        let line = serde_json::json!({"type": "transcribe", "id": 5, "file": wav}).to_string();
        let out = replies(&s, &line);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0]["type"], "transcript");
        assert_eq!(out[0]["id"], 5);
        assert_eq!(out[0]["text"], "how do I bevel");
        assert!(wav.exists(), "the input file is kept");
    }

    #[test]
    fn transcribe_without_a_model_names_the_download_script() {
        let dir = tempdir("nomodel");
        script(&dir, "whisper-cli", "echo hi");
        let wav = dir.join("q.wav");
        std::fs::write(&wav, "RIFF").unwrap();
        let s = session(&dir, &dir);
        let line = serde_json::json!({"type": "transcribe", "id": 6, "file": wav}).to_string();
        let v = &replies(&s, &line)[0];
        assert_eq!(v["code"], "stt_unavailable");
        assert!(v["text"].as_str().unwrap().contains("fetch_voice"), "{v}");
    }

    #[test]
    fn speak_to_a_file_writes_it_and_reports_spoken() {
        let dir = tempdir("speak");
        // The fake engine writes its stdin to the -w file.
        script(
            &dir,
            "espeak-ng",
            "while [ $# -gt 0 ]; do [ \"$1\" = -w ] && out=$2; shift; done; cat > \"$out\"",
        );
        let s = session(&dir, &dir);
        let out_file = dir.join("answer.wav");
        let line = serde_json::json!({"type": "speak", "id": 7,
            "text": "**Press** `E`.\n{\"highlight\":{\"kind\":\"none\"}}",
            "tts": {"out_file": out_file}})
        .to_string();
        let out = replies(&s, &line);
        let types: Vec<&str> = out.iter().map(|v| v["type"].as_str().unwrap()).collect();
        assert_eq!(types, ["speaking", "spoken"], "{out:?}");
        assert_eq!(out[1]["cancelled"], false);
        assert_eq!(std::fs::read_to_string(&out_file).unwrap(), "Press E.");
    }

    #[test]
    fn speak_stop_without_speech_is_fine() {
        let empty = tempdir("stop");
        let s = session(&empty, &empty);
        let v = &replies(&s, r#"{"type":"speak_stop","id":8}"#)[0];
        assert_eq!(v["type"], "speak_stopped");
        let v = &replies(&s, r#"{"type":"listen_cancel","id":9}"#)[0];
        assert_eq!(v["type"], "listen_cancelled");
    }

    #[test]
    fn listen_stop_without_listen_is_an_error() {
        let empty = tempdir("nolisten");
        let s = session(&empty, &empty);
        let v = &replies(&s, r#"{"type":"listen_stop","id":10}"#)[0];
        assert_eq!(v["code"], "stt_failed");
        assert!(v["text"].as_str().unwrap().contains("not listening"), "{v}");
    }

    #[test]
    fn two_speeches_that_start_together_leave_only_one_voice() {
        // Review round 1 finding 6: the second store must kill the first child.
        for round in 0..5 {
            let dir = tempdir(&format!("race{round}"));
            let marker = dir.join("spoken.txt");
            // The fake engine "speaks" for 0.6 s, then writes one line.
            script(
                &dir,
                "espeak-ng",
                &format!(
                    "cat > /dev/null; sleep 0.6; echo x >> '{}'",
                    marker.display()
                ),
            );
            let s = std::sync::Arc::new(session(&dir, &dir));
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
            let threads: Vec<_> = (1..=2u64)
                .map(|id| {
                    let s = std::sync::Arc::clone(&s);
                    let barrier = std::sync::Arc::clone(&barrier);
                    std::thread::spawn(move || {
                        let line = serde_json::json!({"type": "speak", "id": id,
                                                      "text": "Press E."})
                        .to_string();
                        let Dispatch::Voice(job) = dispatch(&s, &line) else {
                            panic!("not a voice job");
                        };
                        barrier.wait();
                        s.voice().run(job, &mut |_r: Response| {});
                    })
                })
                .collect();
            for t in threads {
                t.join().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(900));
            let lines = std::fs::read_to_string(&marker).unwrap_or_default();
            assert!(lines.lines().count() <= 1, "round {round}: {lines:?}");
        }
    }
}
