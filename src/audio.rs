// Project: audiobook-to-mp3
// File: src/audio.rs
// Description: ffmpeg helpers plus the info and jingle commands.
// Author: Jan Alexandr Kopřiva
// License: AGPL-3.0-or-later

use rustfft::{num_complex::Complex, FftPlanner};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use unicode_normalization::UnicodeNormalization;

/// Sample rate for correlation; speech and jingle are recognisable below 2 kHz.
pub const SR: usize = 4000;

const EXTENSIONS: [&str; 8] = [
    ".m4a", ".m4b", ".mp3", ".flac", ".ogg", ".opus", ".wav", ".aac",
];

/// Runs a tool and fails on a non-zero exit status, like `check=True` in Python.
pub fn run(program: &str, args: &[String]) -> Result<Output, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if output.status.success() {
        Ok(output)
    } else {
        Err(format!(
            "{program} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

pub fn strings<const N: usize>(args: [&str; N]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// Formats a number the way Python's `str(float)` does for ordinary values.
pub fn py_float(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e16 {
        format!("{x:.1}")
    } else {
        format!("{x}")
    }
}

pub fn ascii(s: &str) -> String {
    s.nfkd().filter(char::is_ascii).collect()
}

fn s16_samples(bytes: &[u8]) -> Vec<f64> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b) as f64)
        .collect()
}

/// Decodes audio to mono 16-bit samples; empty when ffmpeg fails to decode (as in the Python tool),
/// an error when ffmpeg cannot be started at all.
pub fn pcm(file: &str, ss: Option<f64>, to: Option<f64>, sr: usize) -> Result<Vec<f64>, String> {
    let mut a = strings(["-v", "error"]);
    if let Some(ss) = ss {
        a.extend(strings(["-ss", &py_float(ss)]));
    }
    if let Some(to) = to {
        a.extend(strings(["-to", &py_float(to)]));
    }
    a.extend(strings(["-i", file, "-map", "0:a", "-ac", "1", "-ar"]));
    a.push(sr.to_string());
    a.extend(strings(["-f", "s16le", "-"]));
    Command::new("ffmpeg")
        .args(&a)
        .output()
        .map(|o| s16_samples(&o.stdout))
        .map_err(|e| format!("cannot run ffmpeg: {e}"))
}

pub fn dur(file: &str) -> Result<f64, String> {
    let out = run(
        "ffprobe",
        &strings([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
            file,
        ]),
    )?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim()
        .parse()
        .map_err(|_| format!("ffprobe gave no duration for {file}"))
}

fn std_dev(x: &[f64]) -> f64 {
    let mean = x.iter().sum::<f64>() / x.len() as f64;
    (x.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

fn stereo_window(file: &str, ss: &str) -> Vec<f64> {
    let args = strings([
        "-v", "error", "-ss", ss, "-t", "60", "-i", file, "-map", "0:a", "-f", "s16le", "-ac", "2",
        "-",
    ]);
    Command::new("ffmpeg")
        .args(&args)
        .output()
        .map(|o| s16_samples(&o.stdout))
        .unwrap_or_default()
}

/// True when the left and right channels are (almost) identical.
pub fn is_mono(file: &str) -> bool {
    let mut x = stereo_window(file, "300");
    if x.is_empty() {
        // Python bug fixed: files shorter than 300 s gave an empty window and were always "stereo".
        x = stereo_window(file, "0");
    }
    let diff: Vec<f64> = x.as_chunks::<2>().0.iter().map(|p| p[0] - p[1]).collect();
    let sum: Vec<f64> = x.as_chunks::<2>().0.iter().map(|p| p[0] + p[1]).collect();
    if diff.is_empty() {
        return false;
    }
    20.0 * (std_dev(&diff) / (std_dev(&sum) + 1e-9) + 1e-12).log10() < -40.0
}

/// Sort key that reads digit runs as numbers: "2" before "10".
fn natural_key(s: &str) -> Vec<(u8, u64, String)> {
    let mut key = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let digits = rest.starts_with(|c: char| c.is_ascii_digit());
        let end = rest
            .find(|c: char| c.is_ascii_digit() != digits)
            .unwrap_or(rest.len());
        let (part, tail) = rest.split_at(end);
        key.push(if digits {
            // Overlong runs compare as text instead of overflowing.
            (0, part.parse().unwrap_or(u64::MAX), part.to_string())
        } else {
            (1, 0, part.to_string())
        });
        rest = tail;
    }
    key
}

pub fn audio_files(dir: &str) -> Result<Vec<String>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {dir}: {e}"))?;
    let mut files: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path().to_string_lossy().into_owned())
        .filter(|p| {
            let lower = p.to_lowercase();
            EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
        })
        .collect();
    files.sort_by_cached_key(|f| natural_key(f));
    Ok(files)
}

pub fn base_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn cmd_info(dir: &str) -> Result<(), String> {
    let mut failed = Vec::new();
    for f in audio_files(dir)? {
        let probe = run(
            "ffprobe",
            &strings([
                "-v",
                "error",
                "-show_entries",
                "format=duration:format_tags:stream=codec_name,channels,bit_rate",
                "-of",
                "compact",
                &f,
            ]),
        );
        let probe = match probe {
            Ok(probe) => probe,
            // One unreadable file must not hide the rest of the folder.
            Err(e) => {
                eprintln!("{}: {e}", base_name(&f));
                failed.push(base_name(&f));
                continue;
            }
        };
        let probe = String::from_utf8_lossy(&probe.stdout);
        let kind = if is_mono(&f) { "mono" } else { "stereo" };
        println!(
            "{} {} | {kind}",
            base_name(&f),
            probe.replace('\r', "").trim().replace('\n', " | ")
        );
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("cannot read: {}", failed.join(", ")))
    }
}

/// Cross-correlation of `x` with `t` for every full overlap (overlap-save FFT).
fn correlate_valid(x: &[f64], t: &[f64]) -> Vec<f64> {
    let n = t.len();
    let size = (4 * n).next_power_of_two().max(1 << 16);
    let step = size - n + 1;
    let mut planner = FftPlanner::<f64>::new();
    let fwd = planner.plan_fft_forward(size);
    let inv = planner.plan_fft_inverse(size);

    let mut tf: Vec<Complex<f64>> = t.iter().map(|&v| Complex::new(v, 0.0)).collect();
    tf.resize(size, Complex::new(0.0, 0.0));
    fwd.process(&mut tf);
    for v in &mut tf {
        *v = v.conj();
    }

    let outputs = x.len() + 1 - n;
    let mut c = Vec::with_capacity(outputs);
    let mut buf = vec![Complex::new(0.0, 0.0); size];
    let mut start = 0;
    while start < outputs {
        for (i, slot) in buf.iter_mut().enumerate() {
            *slot = Complex::new(x.get(start + i).copied().unwrap_or(0.0), 0.0);
        }
        fwd.process(&mut buf);
        for (b, h) in buf.iter_mut().zip(&tf) {
            *b *= h;
        }
        inv.process(&mut buf);
        let take = step.min(outputs - start);
        c.extend(buf[..take].iter().map(|v| v.re / size as f64));
        start += take;
    }
    c
}

/// Normalised cross-correlation: a match scores ~0.9+, noise ~0.1-0.2.
pub fn cmd_jingle(tpl_file: &str, from: f64, to: f64, dir: &str) -> Result<(), String> {
    let thr = 0.5;
    let mut t = pcm(tpl_file, Some(from), Some(to), SR)?;
    let n = t.len();
    if n == 0 {
        return Err(format!("no audio decoded from {tpl_file} in {from}-{to} s"));
    }
    let mean = t.iter().sum::<f64>() / n as f64;
    let sd = std_dev(&t);
    if sd == 0.0 {
        return Err("the template segment is silent".to_string());
    }
    for v in &mut t {
        *v = (*v - mean) / sd;
    }
    let mut failed = Vec::new();
    for f in audio_files(dir)? {
        let x = pcm(&f, None, None, SR)?;
        if x.is_empty() {
            eprintln!("no audio decoded from {f}");
            failed.push(base_name(&f));
            continue;
        }
        let mut hits: Vec<usize> = Vec::new();
        let mut scores: Vec<f64> = Vec::new();
        if x.len() >= n {
            let c = correlate_valid(&x, &t);
            let mut cs = vec![0.0; x.len() + 1];
            let mut cs2 = vec![0.0; x.len() + 1];
            for (i, v) in x.iter().enumerate() {
                cs[i + 1] = cs[i] + v;
                cs2[i + 1] = cs2[i] + v * v;
            }
            let nf = n as f64;
            scores = c
                .iter()
                .enumerate()
                .map(|(i, &ci)| {
                    let m = (cs[i + n] - cs[i]) / nf;
                    let v = (cs2[i + n] - cs2[i]) / nf - m * m;
                    ci / (nf * v.max(1e-6).sqrt())
                })
                .collect();
            let mut order: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] >= thr).collect();
            order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(b.cmp(&a)));
            order.truncate(20000);
            for i in order {
                if hits.iter().all(|&h| i.abs_diff(h) > SR * 30) {
                    hits.push(i);
                }
            }
            hits.sort_unstable();
        }
        let line = hits
            .iter()
            .map(|&h| format!("{:.1}s ({:.2})", h as f64 / SR as f64, scores[h]))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "{} {}",
            base_name(&f),
            if line.is_empty() { "-" } else { &line }
        );
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("no audio decoded from: {}", failed.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::natural_key;

    #[test]
    fn numbers_in_names_sort_numerically() {
        let mut names = ["kap 10.m4a", "kap 2.m4a", "kap 1.m4a", "Kap 3.m4a"];
        names.sort_by_key(|n| natural_key(n));
        assert_eq!(names, ["Kap 3.m4a", "kap 1.m4a", "kap 2.m4a", "kap 10.m4a"]);
    }
}
