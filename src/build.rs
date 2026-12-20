// Project: audiobook-to-mp3
// File: src/build.rs
// Description: Cuts chapters at pauses and writes tagged MP3 files with a cover and playlist.
// Author: Jan Alexandr Kopřiva
// License: AGPL-3.0-or-later

use crate::audio::{ascii, dur, is_mono, py_float, run, strings};
use id3::{
    frame::{Content, Picture, PictureType, Unknown},
    Encoder, Encoding, Frame, Tag, TagLike, Version,
};
use serde_json::Value;
use std::{fs, io::Write, path::Path, process::Command};

/// Python truthiness of a JSON value (missing, null, 0, "" and empty containers are false).
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Python `str()` of a JSON scalar.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn req_str(spec: &Value, key: &str) -> Result<String, String> {
    match spec.get(key) {
        Some(v) => Ok(text_of(v)),
        None => Err(format!("missing \"{key}\" in the book spec")),
    }
}

fn opt_str(spec: &Value, key: &str, default: &str) -> String {
    spec.get(key).map_or_else(|| default.to_string(), text_of)
}

/// A JSON number, or nothing when the key is absent or null; anything else is an error
/// instead of a silent default.
fn opt_num(v: &Value, key: &str) -> Result<Option<f64>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(n) if n.is_number() => Ok(n.as_f64()),
        Some(other) => Err(format!("\"{key}\" must be a number, got {other}")),
    }
}

/// File name made safe for Windows and Unix: path separators and reserved characters become "_".
fn file_safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect()
}

fn silences(file: &str, a: f64, b: f64) -> Result<Vec<f64>, String> {
    let out = run(
        "ffmpeg",
        &strings([
            "-ss",
            &py_float(a),
            "-to",
            &py_float(b),
            "-i",
            file,
            "-map",
            "0:a",
            "-af",
            "silencedetect=n=-40dB:d=0.5",
            "-f",
            "null",
            "-",
        ]),
    )?;
    parse_silences(&String::from_utf8_lossy(&out.stderr), a)
}

/// Midpoints of the pauses reported by silencedetect, offset by the range start.
fn parse_silences(err: &str, a: f64) -> Result<Vec<f64>, String> {
    let find = |marker: &str| -> Result<Vec<f64>, String> {
        err.split(marker)
            .skip(1)
            .map(|rest| {
                // values are printed with %g: may be negative or have an exponent
                let num: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || ".eE+-".contains(*c))
                    .collect();
                num.parse()
                    .map_err(|_| format!("bad silencedetect value: {num}"))
            })
            .collect()
    };
    let starts = find("silence_start: ")?;
    let ends = find("silence_end: ")?;
    Ok(starts
        .iter()
        .zip(&ends)
        .map(|(s, e)| a + (s + e) / 2.0)
        .collect())
}

/// Cut points for tracks of about `target` seconds, always in the middle of a pause.
fn split_points(file: &str, a: f64, b: f64, target: f64) -> Result<Vec<f64>, String> {
    cut_at(&silences(file, a, b)?, a, b, target).map_err(|at| {
        format!("no pause to cut {file} after {at:.0} s; raise track_minutes or fix start/end")
    })
}

/// `Err(position)` when the rest of the range is too long and has no usable pause.
fn cut_at(mids: &[f64], a: f64, b: f64, target: f64) -> Result<Vec<f64>, f64> {
    let mut c = vec![a];
    while b - c[c.len() - 1] > target * 1.5 {
        let last = c[c.len() - 1];
        let mut cand: Vec<f64> = mids
            .iter()
            .copied()
            .filter(|m| (0.8 * target..=1.4 * target).contains(&(m - last)))
            .collect();
        if cand.is_empty() {
            cand = mids.iter().copied().filter(|m| m - last > 60.0).collect();
        }
        let mut best: Option<f64> = None;
        for m in cand {
            if best.is_none_or(|bm| (m - last - target).abs() < (bm - last - target).abs()) {
                best = Some(m);
            }
        }
        // A pause is the only safe cut; a track of hours is not a fallback.
        c.push(best.ok_or(last)?);
    }
    c.push(b);
    Ok(c)
}

/// Python-style `repr` of a list of strings.
fn py_list(items: &[String]) -> String {
    let quoted: Vec<String> = items
        .iter()
        .map(|s| {
            if s.contains('\'') && !s.contains('"') {
                format!("\"{s}\"")
            } else {
                format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
            }
        })
        .collect();
    format!("[{}]", quoted.join(", "))
}

/// UTF-16 with a little-endian BOM, the way mutagen encodes ID3 text (encoding byte 1).
fn utf16(text: &str) -> Vec<u8> {
    let mut b = vec![0xFF, 0xFE];
    b.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    b
}

/// A text frame body as mutagen writes it: UTF-16 text followed by a UTF-16 terminator.
/// The id3 crate cannot emit that terminator for text frames, so the body is built here
/// and handed over as raw content.
fn text_body(text: &str) -> Vec<u8> {
    [&[1][..], &utf16(text), &[0, 0]].concat()
}

fn comment_body(lang: &str, text: &str) -> Vec<u8> {
    let empty_desc = [0xFF, 0xFE, 0, 0];
    [
        &[1][..],
        lang.as_bytes(),
        &empty_desc,
        &utf16(text),
        &[0, 0],
    ]
    .concat()
}

fn raw_frame(id: &str, body: Vec<u8>) -> Frame {
    let data = Content::Unknown(Unknown {
        data: body,
        version: Version::Id3v23,
    });
    Frame::with_content(id, data)
}

/// Fixed-width ASCII field of an ID3v1 tag.
fn fx(s: &str, width: usize) -> Vec<u8> {
    let mut b: Vec<u8> = ascii(s).bytes().take(width).collect();
    b.resize(width, 0);
    b
}

struct Chapter {
    file: String,
    mono: bool,
    title: String,
    short: String,
    points: Vec<f64>,
}

pub fn cmd_build(spec_path: &str) -> Result<(), String> {
    let raw = fs::read_to_string(spec_path).map_err(|e| format!("cannot read {spec_path}: {e}"))?;
    let spec: Value =
        serde_json::from_str(&raw).map_err(|e| format!("bad JSON in {spec_path}: {e}"))?;
    let src = req_str(&spec, "src")?;
    let out = req_str(&spec, "out")?;
    let author = req_str(&spec, "author")?;
    let album = req_str(&spec, "album")?;
    let sort_author = opt_str(&spec, "sort_author", &author);
    let author_short = opt_str(&spec, "author_short", &author);
    let language = opt_str(&spec, "language", "ces");
    let minutes = opt_num(&spec, "track_minutes")?.unwrap_or(5.0);
    if minutes <= 0.0 {
        return Err("\"track_minutes\" must be positive".to_string());
    }
    let target = minutes * 60.0;
    fs::create_dir_all(&out).map_err(|e| format!("cannot create {out}: {e}"))?;

    // Baseline JPEG 600x600 (~100 kB): car radios do not read large or progressive covers.
    let cov = Path::new(&out).join("folder.jpg");
    let crop = if truthy(spec.get("cover_crop")) {
        format!("crop={},", text_of(&spec["cover_crop"]))
    } else {
        String::new()
    };
    let vf = format!(
        "{crop}scale=600:600:force_original_aspect_ratio=decrease,pad=600:600:(ow-iw)/2:(oh-ih)/2"
    );
    run(
        "ffmpeg",
        &strings([
            "-v",
            "error",
            "-y",
            "-i",
            &req_str(&spec, "cover")?,
            "-vf",
            &vf,
            "-q:v",
            "5",
            &cov.to_string_lossy(),
        ]),
    )?;
    let cover = fs::read(&cov).map_err(|e| e.to_string())?;

    let mut chapters = Vec::new();
    let chapter_specs = spec
        .get("chapters")
        .and_then(Value::as_array)
        .ok_or("missing \"chapters\" in the book spec")?;
    for ch in chapter_specs {
        let file = Path::new(&src)
            .join(req_str(ch, "file")?)
            .to_string_lossy()
            .into_owned();
        let title = req_str(ch, "title")?;
        let a = opt_num(ch, "start")?.unwrap_or(0.0);
        let b = match opt_num(ch, "end")? {
            Some(end) if end != 0.0 => end,
            _ => dur(&file)?,
        };
        let short = if truthy(ch.get("short")) {
            text_of(&ch["short"])
        } else {
            ascii(title.split(':').next().unwrap_or(""))
        };
        let points = split_points(&file, a, b, target)?;
        // The layout belongs to the file: one stereo chapter must not be mixed down by a mono first one.
        let mono = match chapters.iter().find(|c: &&Chapter| c.file == file) {
            Some(same) => same.mono,
            None => is_mono(&file),
        };
        chapters.push(Chapter {
            file,
            mono,
            title,
            short,
            points,
        });
    }
    let total: usize = chapters.iter().map(|c| c.points.len() - 1).sum();
    if chapters.is_empty() {
        return Err("the book spec has no chapters".into());
    }

    let mut n = 0usize;
    let mut names = Vec::new();
    for ch in &chapters {
        let (c, mono) = (&ch.points, ch.mono);
        for k in 0..c.len() - 1 {
            n += 1;
            let part = format!("{:02}/{:02}", k + 1, c.len() - 1);
            let name = format!("{n:03} - {} ({:02}).mp3", file_safe(&ch.short), k + 1);
            let p = Path::new(&out).join(&name);
            let p_str = p.to_string_lossy().into_owned();
            run(
                "ffmpeg",
                &strings([
                    "-v",
                    "error",
                    "-y",
                    "-ss",
                    &format!("{:.3}", c[k]),
                    "-to",
                    &format!("{:.3}", c[k + 1]),
                    "-i",
                    &ch.file,
                    "-map",
                    "0:a",
                    "-ac",
                    if mono { "1" } else { "2" },
                    "-ar",
                    "44100",
                    // ffmpeg 9.1: bez přebalení do celých rámců libmp3lame odmítne zkrácený poslední rámec ("inadequate AVFrame plane padding")
                    "-af",
                    "asetnsamples=n=1152:p=0",
                    "-c:a",
                    "libmp3lame",
                    "-b:a",
                    if mono { "96k" } else { "128k" },
                    "-map_metadata",
                    "-1",
                    "-id3v2_version",
                    "0",
                    "-write_xing",
                    "1",
                    &p_str,
                ]),
            )?;
            names.push(name.clone());

            let title = format!("{} ({part})", ch.title);
            let mut frames: Vec<(&str, Vec<u8>)> = vec![
                ("TIT2", text_body(&title)),
                ("TPE1", text_body(&author)),
                ("TPE2", text_body(&author)),
                ("TALB", text_body(&album)),
                ("TRCK", text_body(&format!("{n}/{total}"))),
                ("TPOS", text_body("1/1")),
                ("TCON", text_body("Audiobook")),
                ("TLAN", text_body(&language)),
                ("TSOP", text_body(&sort_author)),
                ("TSO2", text_body(&sort_author)),
            ];
            if truthy(spec.get("year")) {
                frames.push(("TYER", text_body(&text_of(&spec["year"]))));
            }
            if truthy(spec.get("description")) {
                let text = text_of(&spec["description"]);
                frames.push(("COMM", comment_body("ces", &text)));
            }
            // Same order mutagen writes: a fixed priority list, then by frame size, then by id.
            const PRIORITY: [&str; 6] = ["TIT2", "TPE1", "TRCK", "TALB", "TPOS", "TCON"];
            frames.sort_by_key(|(id, body)| {
                let prio = PRIORITY
                    .iter()
                    .position(|x| x == id)
                    .unwrap_or(PRIORITY.len());
                (prio, body.len(), id.to_string())
            });
            let mut tag = Tag::new();
            for (id, body) in frames {
                tag.add_frame(raw_frame(id, body));
            }
            tag.add_frame(
                Frame::with_content(
                    "APIC",
                    Content::Picture(Picture {
                        mime_type: "image/jpeg".to_string(),
                        picture_type: PictureType::CoverFront,
                        description: String::new(),
                        data: cover.clone(),
                    }),
                )
                .set_encoding(Some(Encoding::Latin1)),
            );
            // mutagen pads by 1 KiB plus 0.1% of the audio that follows the tag
            let padding = 1024 + fs::metadata(&p).map_err(|e| e.to_string())?.len() as usize / 1000;
            Encoder::new()
                .version(Version::Id3v23)
                .padding(padding)
                .write_to_path(&tag, &p)
                .map_err(|e| format!("cannot tag {name}: {e}"))?;

            // ID3v1.1 by hand in ASCII (accents would become '?'); genre 101 = Speech
            let mut v1 = b"TAG".to_vec();
            v1.extend(fx(&format!("{} ({part})", ch.short), 30));
            v1.extend(fx(&author_short, 30));
            v1.extend(fx(&album, 30));
            let year = spec.get("year").map(text_of).unwrap_or_default();
            v1.extend(fx(&year, 4));
            v1.extend(fx("", 28));
            v1.extend([0, (n % 256) as u8, 101]);
            fs::OpenOptions::new()
                .append(true)
                .open(&p)
                .and_then(|mut f| f.write_all(&v1))
                .map_err(|e| e.to_string())?;
        }
    }
    let playlist = format!("#EXTM3U\n{}\n", names.join("\n"));
    fs::write(
        Path::new(&out).join(format!("{}.m3u", file_safe(&ascii(&album)))),
        playlist,
    )
    .map_err(|e| e.to_string())?;

    // check: every file decodes, durations add up to the source
    let tot_src: f64 = chapters
        .iter()
        .map(|c| c.points[c.points.len() - 1] - c.points[0])
        .sum();
    let mut tot_out = 0.0;
    let mut bad = Vec::new();
    for name in &names {
        let p = Path::new(&out).join(name).to_string_lossy().into_owned();
        tot_out += dur(&p)?;
        let decode = Command::new("ffmpeg")
            .args(["-v", "error", "-i", &p, "-f", "null", "-"])
            .output()
            .map_err(|e| e.to_string())?;
        if !String::from_utf8_lossy(&decode.stderr).trim().is_empty() {
            bad.push(name.clone());
        }
    }
    let counts: Vec<String> = chapters
        .iter()
        .map(|c| (c.points.len() - 1).to_string())
        .collect();
    println!(
        "{total} stop [{}], {}, zdroj {tot_src:.1}s / výstup {tot_out:.1}s, chyby dekódování: {}",
        counts.join(", "),
        if chapters.iter().all(|c| c.mono) {
            "mono 96k"
        } else if chapters.iter().all(|c| !c.mono) {
            "stereo 128k"
        } else {
            "mono 96k / stereo 128k"
        },
        if bad.is_empty() {
            "žádné".to_string()
        } else {
            py_list(&bad)
        }
    );
    check_decoded(&bad)?;
    check_leftovers(&out, &names)
}

/// A track that does not decode makes the whole build a failure.
fn check_decoded(bad: &[String]) -> Result<(), String> {
    if bad.is_empty() {
        Ok(())
    } else {
        Err(format!("decoding errors in: {}", py_list(bad)))
    }
}

/// MP3s this build did not write (left from an earlier build) would play from the CD too.
/// They are reported, not deleted: `out` may hold files that are not ours.
fn check_leftovers(out: &str, names: &[String]) -> Result<(), String> {
    let mut left: Vec<String> = fs::read_dir(out)
        .map_err(|e| format!("cannot read {out}: {e}"))?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_lowercase().ends_with(".mp3") && !names.contains(n))
        .collect();
    if left.is_empty() {
        return Ok(());
    }
    left.sort();
    Err(format!(
        "{out} also holds MP3s this build did not write, delete them before burning: {}",
        py_list(&left)
    ))
}

#[cfg(test)]
mod tests {
    use super::{check_decoded, cut_at, parse_silences};

    #[test]
    fn a_range_without_pauses_is_an_error_not_one_huge_track() {
        assert_eq!(cut_at(&[], 0.0, 4000.0, 300.0), Err(0.0));
        assert_eq!(cut_at(&[], 0.0, 400.0, 300.0), Ok(vec![0.0, 400.0]));
        assert_eq!(
            cut_at(&[300.0, 610.0], 0.0, 1000.0, 300.0),
            Ok(vec![0.0, 300.0, 610.0, 1000.0])
        );
    }

    #[test]
    fn decoding_errors_fail_the_build() {
        assert!(check_decoded(&[]).is_ok());
        assert!(check_decoded(&["001.mp3".to_string()]).is_err());
    }

    #[test]
    fn silencedetect_values_may_be_negative_or_use_an_exponent() {
        let err = "[silencedetect @ 0x1] silence_start: -0.00158\n\
                   [silencedetect @ 0x1] silence_end: 2.5 | silence_duration: 2.5\n\
                   [silencedetect @ 0x1] silence_start: 1e-05\n\
                   [silencedetect @ 0x1] silence_end: 4 | silence_duration: 4\n";
        let mids = parse_silences(err, 10.0).unwrap();
        assert_eq!(mids.len(), 2);
        assert!((mids[0] - (10.0 + (-0.00158 + 2.5) / 2.0)).abs() < 1e-9);
        assert!((mids[1] - (10.0 + (1e-5 + 4.0) / 2.0)).abs() < 1e-9);
    }
}
