// Project: audiobook-to-mp3
// File: tests/audit.rs
// Description: Regression tests for problems found when auditing the Rust port against the Python tool.
// Author: Jan Alexandr Kopřiva
// License: AGPL-3.0-or-later

use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn ffmpeg(args: &[&str]) {
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .status()
        .expect("ffmpeg must be installed to run these tests");
    assert!(status.success(), "ffmpeg {args:?}");
}

fn tool() -> Command {
    Command::new(env!("CARGO_BIN_EXE_audiobook-to-mp3"))
}

/// A tone with a pause every 14 s, a PNG cover, and a spec that points at them.
fn book(dir: &Path) -> Value {
    let tone = "aevalsrc='if(lt(mod(t,14),13),0.3*sin(2*PI*220*t),0)':s=8000:d=40";
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        tone,
        dir.join("ch.wav").to_str().unwrap(),
    ]);
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=320x240:d=1",
        "-frames:v",
        "1",
        dir.join("cover.png").to_str().unwrap(),
    ]);
    json!({"src": dir, "out": dir.join("out"), "author": "A", "album": "Alb",
        "cover": dir.join("cover.png"),
        "chapters": [{"file": "ch.wav", "title": "T"}]})
}

fn build(dir: &Path, spec: &Value) -> std::process::Output {
    let path = dir.join("book.json");
    fs::write(&path, spec.to_string()).unwrap();
    tool().arg("build").arg(&path).output().unwrap()
}

#[test]
fn build_replaces_characters_that_cannot_be_in_file_names() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("Složka s mezerou ř");
    fs::create_dir(&dir).unwrap();
    let mut spec = book(&dir);
    spec["album"] = json!("Ál/bum: ?");
    spec["chapters"][0]["title"] = json!("A/B: x");
    let out = build(&dir, &spec);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut names: Vec<String> = fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert!(
        names.contains(&"001 - A_B (01).mp3".to_string()),
        "{names:?}"
    );
    assert!(names.contains(&"Al_bum_ _.m3u".to_string()), "{names:?}");
    let m3u = fs::read_to_string(dir.join("out/Al_bum_ _.m3u")).unwrap();
    assert!(m3u.starts_with("#EXTM3U\n001 - A_B (01).mp3\n"), "{m3u}");
}

#[test]
fn build_rejects_times_that_are_not_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let spec = book(tmp.path());
    for (field, value) in [("start", "5"), ("end", "30")] {
        let mut s = spec.clone();
        s["chapters"][0][field] = json!(value);
        let out = build(tmp.path(), &s);
        assert!(!out.status.success(), "{field} as a string was accepted");
        assert!(String::from_utf8_lossy(&out.stderr).contains(field));
    }
    let mut s = spec.clone();
    s["track_minutes"] = json!("1");
    let out = build(tmp.path(), &s);
    assert!(
        !out.status.success(),
        "track_minutes as a string was accepted"
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("track_minutes"));
}

#[test]
fn jingle_fails_on_a_file_that_cannot_be_decoded() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    book(dir);
    fs::write(dir.join("bogus.mp3"), "not audio").unwrap();
    let ch = dir.join("ch.wav");
    let out = tool()
        .args([
            "jingle",
            ch.to_str().unwrap(),
            "1",
            "3",
            dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("bogus.mp3"));
}

#[test]
fn missing_ffmpeg_is_named_in_the_error() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    book(dir);
    let ch = dir.join("ch.wav");
    let out = tool()
        .env("PATH", dir.join("empty"))
        .args([
            "jingle",
            ch.to_str().unwrap(),
            "1",
            "3",
            dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("cannot run ffmpeg"), "{err}");
}

#[cfg(unix)]
#[test]
fn info_joins_ffprobe_lines_even_when_they_end_in_crlf() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    book(dir);
    fs::remove_file(dir.join("cover.png")).unwrap();
    let bin = dir.join("bin");
    fs::create_dir(&bin).unwrap();
    let shim = bin.join("ffprobe");
    fs::write(&shim, "#!/bin/sh\nprintf 'one\\r\\ntwo\\r\\n'\n").unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = tool()
        .env("PATH", path)
        .args(["info", dir.to_str().unwrap()])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(text.trim(), "ch.wav one | two | mono", "{text:?}");
}

#[test]
fn a_chapter_without_pauses_fails_instead_of_one_huge_track() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut spec = book(dir);
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:duration=30",
        dir.join("ch.wav").to_str().unwrap(),
    ]);
    spec["track_minutes"] = json!(0.1);
    let out = build(dir, &spec);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no pause"));
}

#[test]
fn each_chapter_keeps_its_own_channel_layout() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut spec = book(dir);
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:duration=6",
        "-ac",
        "2",
        dir.join("mono.wav").to_str().unwrap(),
    ]);
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "aevalsrc=sin(2*PI*220*t)|sin(2*PI*330*t):s=8000:d=6",
        dir.join("stereo.wav").to_str().unwrap(),
    ]);
    spec["chapters"] = json!([
        {"file": "mono.wav", "title": "M"},
        {"file": "stereo.wav", "title": "S"}
    ]);
    let out = build(dir, &spec);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let channels = |name: &str| {
        let o = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=channels",
                "-of",
                "csv=p=0",
            ])
            .arg(dir.join("out").join(name))
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    assert_eq!(channels("001 - M (01).mp3"), "1");
    assert_eq!(channels("002 - S (01).mp3"), "2");
}

#[test]
fn info_lists_the_readable_files_around_a_broken_one() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("a.mp3"), b"not audio").unwrap();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:duration=1",
        dir.join("b.wav").to_str().unwrap(),
    ]);
    let out = tool().arg("info").arg(dir).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("b.wav"));
}

#[test]
fn a_rebuild_with_fewer_tracks_reports_the_leftovers() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut spec = book(dir);
    spec["track_minutes"] = json!(0.2);
    assert!(build(dir, &spec).status.success());
    spec["track_minutes"] = json!(1);
    let out = build(dir, &spec);
    // Tracks 002 and 003 of the first build would still play from the CD.
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("002 - T (02).mp3"), "{err}");
    assert!(!err.contains("001 - T (01).mp3"), "{err}");
    assert!(dir.join("out/003 - T (03).mp3").exists());
}
