// Project: audiobook-to-mp3
// File: tests/text.rs
// Description: Transcription checks; the model-based one is opt-in because it needs the Whisper model.
// Author: Jan Alexandr Kopřiva
// License: AGPL-3.0-or-later

use std::process::Command;

fn run_text(model: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_audiobook-to-mp3"))
        .env("AUDIOBOOK_TO_MP3_MODEL", model)
        .args([
            "text",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/speech.flac"),
            "0",
            "100",
        ])
        .output()
        .unwrap()
}

fn words(text: &str) -> Vec<String> {
    text.lines()
        .flat_map(|l| l.split_whitespace().skip(1))
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// 2 * LCS / (len a + len b), like a word-level similarity ratio.
fn similarity(a: &[String], b: &[String]) -> f64 {
    let mut table = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in 0..a.len() {
        for j in 0..b.len() {
            table[i + 1][j + 1] = if a[i] == b[j] {
                table[i][j] + 1
            } else {
                table[i][j + 1].max(table[i + 1][j])
            };
        }
    }
    2.0 * table[a.len()][b.len()] as f64 / (a.len() + b.len()) as f64
}

#[test]
fn missing_model_is_reported() {
    let out = run_text("/nonexistent/ggml-small.bin");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("whisper model not found"));
}

/// Needs ggml-small.bin: `AUDIOBOOK_TO_MP3_MODEL=/path/ggml-small.bin cargo test -- --ignored`.
#[test]
#[ignore = "needs the Whisper model, see README"]
fn transcription_is_close_to_faster_whisper() {
    let model = std::env::var("AUDIOBOOK_TO_MP3_MODEL").expect("set AUDIOBOOK_TO_MP3_MODEL");
    let out = run_text(&model);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ours = String::from_utf8(out.stdout).unwrap();
    for line in ours.lines() {
        // "%8.1f-%8.1f text"
        let (times, text) = line.split_at(17);
        assert_eq!(times.as_bytes()[8], b'-', "{line}");
        assert!(times[..8].trim().parse::<f64>().is_ok(), "{line}");
        assert!(times[9..].trim().parse::<f64>().is_ok(), "{line}");
        assert!(text.starts_with(' '), "{line}");
    }
    let python = include_str!("fixtures/speech_python.txt");
    let ratio = similarity(&words(python), &words(&ours));
    assert!(ratio >= 0.8, "word similarity {ratio}\n{ours}");
}

#[test]
fn usage_errors_exit_nonzero() {
    let out = Command::new(env!("CARGO_BIN_EXE_audiobook-to-mp3"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage:"));
}
