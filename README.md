# MoonBase podcast director

The official podcast director plugin of [MoonBase](https://app.moonbasestudio.pl) Bridge. It decides
which scene goes on Program and when: it shows who speaks, leaves a covered lens and a close-up
without a face. Plugin id `moonbase.podcast`, director plugin API 1.

Bridge starts the program, talks to it in JSON lines on stdin and stdout, and serves it camera
pictures on `127.0.0.1`. The standard is `docs/director-plugins.md` of moonbase-bridge. How this
plugin works, in Polish: [docs/jak-to-dziala.md](docs/jak-to-dziala.md).

## Install

Unpack the package into the directors folder of Bridge, one folder per plugin:

| System | Directors folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\MoonBase\Bridge\directors\` |
| Linux | `~/.local/share/moonbase/bridge/directors/` |

Then rescan the folder (or restart Bridge) and choose the director in Studio. Face detection on
Windows needs the Microsoft Visual C++ Redistributable 2019 or later. A plugin runs with your
rights and these packages are not signed.

## Build

Needs Rust (see `rust-toolchain.toml`), [just](https://just.systems), `curl`, `unzip`, `zip`,
`python3`, and for Windows [cargo-xwin](https://github.com/rust-cross/cargo-xwin) with clang.

| Command | What it does |
| --- | --- |
| `just lint` | `cargo fmt --check` and clippy with warnings as errors |
| `just test` | Unit, manifest and host tests (the host tests run the built program; about 10 s) |
| `just test-model <photo>` | The tests with ONNX Runtime and the face model; the photo must show a face |
| `just package` | `dist/moonbase-podcast-<version>-linux-x86_64/` and `.tar.gz` |
| `just package-win` | `dist/moonbase-podcast-<version>-windows-x86_64/` and `.zip`, cross-compiled |
| `just notices` | `THIRD-PARTY-NOTICES.txt` (cargo-about 0.9.3) |
| `just deny` | Licences and advisories (cargo-deny) |

`tools/fetch-models.sh` downloads ONNX Runtime 1.31.0 and the UltraFace model into `.cache/` and
checks size and SHA-256 (pins in `tools/pins.sh`). No binary or model is in git.

The host tests can run on another system than the one that built them: set
`MOONBASE_PLUGIN_PROGRAM` to the program to test.

`cargo run --release --example evaluate -- <pack dir> [--set key=value] [--phases 5] [--json]
[--pictures] [--events]` plays a simulation pack through the director on a virtual clock and says
what Program would have shown. `--pictures` also feeds camera pictures (needs `ffmpeg`, and
`MOONBASE_FACE_DIR` for faces); `--events` lists covered or faceless cameras and every
announcement. It is a development tool and is not in the packages.

## Settings

`manifest.json` is the source of truth; Studio draws its form from it.

| Key | Range | Default | Meaning |
| --- | --- | --- | --- |
| `minShotMs` | 500..20000 ms | 3000 | Shortest shot |
| `maxShotMs` | 0..120000 ms | 0 (off) | Longest shot |
| `switchMargin` | 0..0.5 | 0.15 | Lead a scene needs to take over |
| `cutDelayMs` | 0..5000 ms | 1000 | A scene leads this long before the cut |
| `announceAfterMs` | 0..5000 ms | 500 | It is announced after leading this long (at most `cutDelayMs`); 0 = at once |
| `operatorHoldMs` | 1000..60000 ms | 8000 | How long the operator's pick and a cancel are respected |
| `speaker.enabled`, `.weight` | on/off, 0..5 | on, 5 | Who speaks |
| `speaker.thresholdDb` | -60..0 dB | -40 | Level from which sound is speech |
| `speaker.holdMs` | 0..5000 ms | 1000 | A voice counts this long after the last word |
| `speaker.crosstalkDb` | 3..30 dB | 10 | A microphone this much quieter than the loudest one hears only bleed |
| `speaker.attackMs` | 0..1000 ms | 300 | Voice needed before a person counts as speaking |
| `speaker.overlapMs` | 0..5000 ms | 1500 | Talking over the speaker this long makes a conversation; 0 = at once |
| `shot.enabled`, `.weight` | on/off, 0..5 | on, 3 | Close-up for one speaker, wide otherwise |
| `priority.enabled`, `.weight` | on/off, 0..5 | on, 1 | Camera priority of the studio |
| `occlusion.enabled`, `.weight` | on/off, 0..5 | on, 5 | Covered lens penalty |
| `occlusion.darkLevel` | 0..60 | 20 | Mean brightness below which a picture is covered |
| `occlusion.delayMs` | 500..5000 ms | 1000 | Time to react |
| `face.enabled`, `.weight` | on/off, 0..5 | on, 3 | No-face penalty |
| `face.delayMs` | 500..10000 ms | 2000 | Time to react |
| `face.minScore` | 0.5..0.95 | 0.7 | Detection confidence |

## Licence

MIT OR Apache-2.0, at your choice. ONNX Runtime and UltraFace are MIT; see
`THIRD-PARTY-NOTICES.txt`.
