# audiobook-to-mp3

Converts an audiobook into MP3 files for CDs, car radios and phones.

[![CI](https://github.com/koprjaa/audiobook-to-mp3/actions/workflows/ci.yml/badge.svg)](https://github.com/koprjaa/audiobook-to-mp3/actions/workflows/ci.yml)
[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE)

The workflow is written for Czech audiobooks.

## Commands

| Command | Purpose |
|---|---|
| `info <folder>` | Durations, codec, tags, and whether the source is really mono |
| `jingle <template> <from_s> <to_s> <folder>` | Find every place a jingle segment plays, to locate chapter breaks |
| `text <file> <from_s> <to_s>` | Transcribe a time range (Whisper small, CPU) to check where a chapter starts |
| `build <book.json>` | Build the MP3 set |

`build` cuts chapters into tracks of about five minutes at pauses and writes tagged MP3s with a cover and a playlist.

## Install

Install a current stable Rust toolchain, `cmake` and a C++ compiler (they build whisper.cpp), then:

```bash
cargo build --release
```

The executable is `target/release/audiobook-to-mp3` (`audiobook-to-mp3.exe` on Windows). `ffmpeg` and `ffprobe` must be on `PATH`.

`text` needs the Whisper `small` model in whisper.cpp format. Download it once (about 465 MB):

```bash
curl -L -o ggml-small.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin
```

Put it in the working directory, or set `AUDIOBOOK_TO_MP3_MODEL` to its path. The other commands do not need it.

## Use

```bash
audiobook-to-mp3 info "<folder>"
audiobook-to-mp3 jingle "<file>.m4a" 30 33 "<folder>"
audiobook-to-mp3 text "<file>.m4a" 600 660
audiobook-to-mp3 build book.json
```

Describe a book in a JSON file:

```json
{
  "src": "/audio/source-folder",
  "out": "/audio/output-folder",
  "author": "Author Name",
  "album": "Book Title",
  "year": 1972,
  "description": "One paragraph about the book.",
  "cover": "/audio/cover.jpg",
  "chapters": [
    {"file": "01.m4a", "end": 462.0, "title": "Prologue", "short": "Prologue"},
    {"file": "01.m4a", "start": 462.0, "title": "Chapter 1"},
    {"file": "02.m4a", "title": "Chapter 2"}
  ]
}
```

`src`, `out`, `author`, `album`, `cover` and each chapter's `file` and `title` are required. `start` and `end` are in seconds. Optional keys: `year`, `description`, `short` per chapter, `author_short`, `sort_author`, `cover_crop` (an ffmpeg crop such as `844:844:0:0`), `language` (default `ces`) and `track_minutes` (default 5). Other keys are ignored, so you can keep notes in the file.

`build book.json` with this spec writes:

```
001 - Prologue (01).mp3
002 - Prologue (02).mp3
003 - Chapter 1 (01).mp3
004 - Chapter 2 (01).mp3
Book Title.m3u
folder.jpg
```

Each MP3 carries the cover and tags such as `title=Prologue (01/02)`, `artist=Author Name`, `track=1/4`.

## License

AGPL-3.0-or-later.
