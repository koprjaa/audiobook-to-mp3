// Project: audiobook-to-mp3
// File: tests/differential.rs
// Description: Replay original Python observations against the Rust CLI on synthetic audio.
// Author: Jan Alexandr Kopřiva
// License: AGPL-3.0-or-later

use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn ffmpeg(args: &[&str]) {
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .status()
        .expect("ffmpeg must be installed to run these tests");
    assert!(status.success(), "ffmpeg {args:?}");
}

/// Speech-like tones with a one second pause every 14 s, plus a chirp "jingle".
const SPEECH: &str = "(sin(2*PI*220*t)+0.5*sin(2*PI*330*t*(1+0.1*sin(t))))*(0.3+0.2*sin(2*PI*3*t))";
const GATE: &str = "lt(mod(t,14),13)";

fn chirp(x: &str) -> String {
    format!("sin(2*PI*(400*({x})+150*({x})*({x})))*0.5")
}

fn synth(dir: &Path) {
    let d = dir.to_str().unwrap();
    let mono = format!(
        "if(between(t,10,13),{},if(between(t,200,203),{},if({GATE},{SPEECH},0)))",
        chirp("t-10"),
        chirp("t-200")
    );
    let tpl = format!("if(between(t,1,4),{},0)", chirp("t-1"));
    let stereo = format!("if({GATE},{SPEECH},0)|if({GATE},0.5*({SPEECH})+0.1*sin(2*PI*500*t),0)");
    let short = format!("if({GATE},{SPEECH},0)");
    for (name, expr, secs) in [
        ("a_mono.wav", mono, "330"),
        ("tpl.wav", tpl, "5"),
        ("b_stereo.wav", stereo, "320"),
        ("c_short.wav", short, "30"),
    ] {
        let source = format!("aevalsrc='{expr}':s=8000:d={secs}");
        ffmpeg(&["-f", "lavfi", "-i", &source, &format!("{d}/{name}")]);
    }
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=320x240:d=1",
        "-frames:v",
        "1",
        &format!("{d}/cover.png"),
    ]);
}

fn specs() -> Vec<(&'static str, Value)> {
    vec![
        (
            "mono",
            json!({"author": "Test Author", "author_short": "T. Author",
                "sort_author": "Author, Test", "album": "Test Album", "year": 1999,
                "description": "Synthetic test.", "cover_crop": "240:240:0:0",
                "track_minutes": 0.25,
                "chapters": [
                    {"file": "a_mono.wav", "end": 50.0, "title": "Úvod: Test", "short": "Uvod"},
                    {"file": "a_mono.wav", "start": 50.0, "end": 80.0, "title": "Kapitola 1: Čeština"}]}),
        ),
        (
            "stereo",
            json!({"author": "Autor Čtvrtý", "album": "Album č. 2", "language": "eng",
                "track_minutes": 0.5,
                "chapters": [
                    {"file": "b_stereo.wav", "start": 10, "end": 70, "title": "Čtvrtá část: konec"},
                    {"file": "c_short.wav", "title": "Druhý"}]}),
        ),
        (
            "missing_cover",
            json!({"author": "A", "album": "Nocover", "cover": "/nonexistent/cover.png",
                "chapters": [{"file": "c_short.wav", "title": "x"}]}),
        ),
        (
            "short",
            json!({"author": "A", "album": "Short", "year": "2001", "track_minutes": 0.25,
                "chapters": [{"file": "c_short.wav", "title": "Only: one"}]}),
        ),
    ]
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The muxer version ffprobe reports depends on the local ffmpeg build, and
/// ffprobe ends its lines with CRLF on Windows.
fn mask_encoder(s: &str) -> String {
    let s = s.replace("\r\n", "\n");
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(at) = rest.find("tag:encoder=Lavf") {
        let start = at + "tag:encoder=Lavf".len();
        let len = rest[start..]
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len() - start);
        out.push_str(&rest[..start]);
        out.push_str("<V>");
        rest = &rest[start + len..];
    }
    out.push_str(rest);
    out
}

/// Output duration depends on the encoder build, so it is not compared.
fn normalise_stdout(s: &str) -> String {
    let Some(at) = s.find("výstup ") else {
        return s.to_string();
    };
    let start = at + "výstup ".len();
    let len = s[start..]
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(0);
    format!("{}<T>{}", &s[..start], &s[start + len..])
}

fn tag_dump(path: &Path, cover: &[u8]) -> Vec<String> {
    let d = fs::read(path).unwrap();
    let size = d[6..10]
        .iter()
        .fold(0usize, |acc, b| (acc << 7) | (*b as usize & 127));
    let mut out = vec![format!("  header {}", hex(&d[..6]))];
    let mut i = 10;
    while i < 10 + size && d[i] != 0 {
        let id = std::str::from_utf8(&d[i..i + 4]).unwrap();
        let len = u32::from_be_bytes(d[i + 4..i + 8].try_into().unwrap()) as usize;
        let mut body = &d[i + 10..i + 10 + len];
        let shown = if id == "APIC" {
            let k = body.windows(2).position(|w| w == [0xFF, 0xD8]).unwrap();
            let verdict = if &body[k..] == cover {
                "+cover"
            } else {
                "+MISMATCH"
            };
            body = &body[..k];
            format!("{}{verdict}", hex(body))
        } else {
            hex(body)
        };
        out.push(format!("  {id} {} {shown}", hex(&d[i + 8..i + 10])));
        i += 10 + len;
    }
    let audio = d.len() - 10 - size - 128;
    let padding_ok = if 10 + size - i == 1024 + audio / 1000 {
        "True"
    } else {
        "False"
    };
    out.push(format!("  padding_ok {padding_ok}"));
    out.push(format!("  v1 {}", hex(&d[d.len() - 128..])));
    out
}

fn report(out: &Path, stdout: &str) -> String {
    let mut lines = vec![format!("stdout {}", normalise_stdout(stdout.trim()))];
    let cover = fs::read(out.join("folder.jpg")).unwrap();
    let mut names: Vec<String> = fs::read_dir(out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names.iter().filter(|n| n.ends_with(".m3u")) {
        let text = fs::read_to_string(out.join(name)).unwrap();
        lines.push(format!("m3u {name} {}", text.replace('\n', "|")));
    }
    for name in names.iter().filter(|n| n.ends_with(".mp3")) {
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,channels,sample_rate",
            ])
            .args(["-of", "csv=p=0"])
            .arg(out.join(name))
            .output()
            .unwrap();
        let probe = String::from_utf8_lossy(&probe.stdout);
        lines.push(format!("file {name} {}", probe.trim()));
        lines.extend(tag_dump(&out.join(name), &cover));
    }
    lines.join("\n")
}

struct Run {
    data: PathBuf,
    work: PathBuf,
}

impl Run {
    fn exec(&self, args: &[String], build: Option<&str>) -> (i32, String) {
        let result = Command::new(env!("CARGO_BIN_EXE_audiobook-to-mp3"))
            .args(args)
            .output()
            .unwrap();
        let status = result.status.code().unwrap();
        let mut stdout = String::from_utf8_lossy(&result.stdout).into_owned();
        if let (Some(name), 0) = (build, status) {
            stdout = report(&self.work.join(format!("out_{name}")), &stdout);
        }
        (status, stdout)
    }

    fn args(&self, kind: &str, name: &str) -> (Vec<String>, Option<String>) {
        let d = self.data.to_str().unwrap();
        let s = |x: &str| x.to_string();
        match name {
            "info" => (vec![s("info"), s(d)], None),
            "jingle_full" => (
                vec![s("jingle"), format!("{d}/tpl.wav"), s("1"), s("4"), s(d)],
                None,
            ),
            "jingle_fragment" => (
                vec![
                    s("jingle"),
                    format!("{d}/tpl.wav"),
                    s("1.5"),
                    s("2.5"),
                    s(d),
                ],
                None,
            ),
            "jingle_missing_template" => (
                vec![s("jingle"), format!("{d}/nope.wav"), s("1"), s("4"), s(d)],
                None,
            ),
            "jingle_silent_template" => (
                vec![s("jingle"), format!("{d}/tpl.wav"), s("0"), s("0.5"), s(d)],
                None,
            ),
            _ => {
                assert_eq!(kind, "build");
                let book = name.strip_prefix("build_").unwrap();
                let (_, mut spec) = specs().into_iter().find(|(n, _)| *n == book).unwrap();
                spec["src"] = json!(d);
                spec["out"] = json!(self.work.join(format!("out_{book}")));
                if spec.get("cover").is_none() {
                    spec["cover"] = json!(format!("{d}/cover.png"));
                }
                let path = self.work.join(format!("{book}.json"));
                fs::write(&path, spec.to_string()).unwrap();
                (
                    vec![s("build"), path.to_string_lossy().into_owned()],
                    Some(book.to_string()),
                )
            }
        }
    }
}

#[test]
fn replay_python_differential_corpus() {
    let tmp = tempfile::tempdir().unwrap();
    let run = Run {
        data: tmp.path().join("data"),
        work: tmp.path().to_path_buf(),
    };
    fs::create_dir(&run.data).unwrap();
    synth(&run.data);

    for line in include_str!("fixtures/differential.tsv")
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
    {
        let fields: Vec<_> = line.split('\t').collect();
        assert_eq!(fields.len(), 7, "{line}");
        let [name, kind, py_status, py_out, rs_status, rs_out, reason] = fields[..] else {
            unreachable!()
        };
        if (py_status, py_out) != (rs_status, rs_out) {
            assert!(
                reason.starts_with("intentional:"),
                "undocumented difference: {name}"
            );
        } else {
            assert_eq!(reason, "compatible", "{name}");
        }
        let (args, build) = run.args(kind, name);
        let (status, stdout) = run.exec(&args, build.as_deref());
        assert_eq!(status.to_string(), rs_status, "{name}: exit status");
        assert_eq!(
            mask_encoder(&stdout),
            mask_encoder(&unescape(rs_out)),
            "{name}"
        );
    }
}
