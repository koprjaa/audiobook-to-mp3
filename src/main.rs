// Project: audiobook-to-mp3
// File: src/main.rs
// Description: Command line tool that analyses, transcribes and builds MP3 audiobook sets.
// Author: Jan Alexandr Kopřiva
// License: AGPL-3.0-or-later

mod audio;
mod build;
mod text;

use std::process::ExitCode;

const USAGE: &str = "usage:
  audiobook-to-mp3 info   <folder>
  audiobook-to-mp3 jingle <template> <from_s> <to_s> <folder>
  audiobook-to-mp3 text   <file> <from_s> <to_s>
  audiobook-to-mp3 build  <book.json>";

fn number(s: &str) -> Result<f64, String> {
    s.parse().map_err(|_| format!("not a number: {s}"))
}

fn run(args: &[String]) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["info", dir] => audio::cmd_info(dir),
        ["jingle", tpl, from, to, dir] => audio::cmd_jingle(tpl, number(from)?, number(to)?, dir),
        ["text", file, from, to] => text::cmd_text(file, number(from)?, number(to)?),
        ["build", spec] => build::cmd_build(spec),
        _ => Err(USAGE.to_string()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
