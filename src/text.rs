// Project: audiobook-to-mp3
// File: src/text.rs
// Description: Transcribes a time range of an audio file with whisper.cpp.
// Author: Jan Alexandr Kopřiva
// License: AGPL-3.0-or-later

use crate::audio::pcm;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin";

/// Prints `start-end text` per segment, with times relative to the whole file.
pub fn cmd_text(file: &str, from: f64, to: f64) -> Result<(), String> {
    let model =
        std::env::var("AUDIOBOOK_TO_MP3_MODEL").unwrap_or_else(|_| "ggml-small.bin".to_string());
    if !std::path::Path::new(&model).is_file() {
        return Err(format!(
            "whisper model not found: {model}\n\
             Download {MODEL_URL} and put it in the working directory,\n\
             or point AUDIOBOOK_TO_MP3_MODEL at it."
        ));
    }
    let samples: Vec<f32> = pcm(file, Some(from), Some(to), 16000)?
        .iter()
        .map(|v| (v / 32768.0) as f32)
        .collect();
    if samples.is_empty() {
        return Err(format!("no audio decoded from {file} in {from}-{to} s"));
    }

    // silence the whisper.cpp / ggml log chatter on stderr
    whisper_rs::install_logging_hooks();
    let ctx = WhisperContext::new_with_params(&model, WhisperContextParameters::default())
        .map_err(|e| format!("cannot load {model}: {e}"))?;
    let mut state = ctx.create_state().map_err(|e| e.to_string())?;
    let mut params = FullParams::new(SamplingStrategy::BeamSearch {
        beam_size: 5,
        patience: -1.0,
    });
    params.set_language(Some("cs"));
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_special(false);
    params.set_print_timestamps(false);
    state.full(params, &samples).map_err(|e| e.to_string())?;

    for segment in state.as_iter() {
        // whisper.cpp times are in centiseconds
        let start = from + segment.start_timestamp() as f64 / 100.0;
        let end = from + segment.end_timestamp() as f64 / 100.0;
        let text = segment.to_str_lossy().map_err(|e| e.to_string())?;
        println!("{start:8.1}-{end:8.1} {text}");
    }
    Ok(())
}
