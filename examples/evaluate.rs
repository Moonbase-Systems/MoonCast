//! Offline evaluator: plays a simulation pack through the director on a virtual clock and measures
//! what Program would have shown. A development tool; it is not part of the plugin package.
//!
//! ```text
//! cargo run --release --example evaluate -- <pack dir> [--set key=value ...] [--json]
//!     [--trace from-to] [--phase-ms n] [--phases n]
//! ```
//!
//! What it does like Bridge: the levels of `audio.levels` (15 readings a second, RMS of the last
//! 2048 samples at 48 kHz, after a centred pan, floor -60 dB), the stage of the Studio project of a
//! pack (one scene per camera), and `auto` with every cut accepted. What it leaves out: pictures (so
//! covered lens and face do nothing), the operator, and timing jitter. Real readings do not come
//! exactly 1/15 s apart and a director that flickers is sensitive to that, so `--phases n` runs the
//! pack `n` times with the readings shifted by parts of one period and averages the numbers.

#![allow(clippy::print_stdout, clippy::print_stderr)]
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use moonbase_director_podcast::config::Config;
use moonbase_director_podcast::director::Director;
use moonbase_director_podcast::protocol::{self, Channel, CutResult, Incoming, Levels, Outgoing, State};
use moonbase_director_podcast::signal::SPEAKING;
use moonbase_director_podcast::stage::Stage;
use moonbase_director_podcast::tools::speaker::Speaker;
use serde_json::{Value, json};

const RATE: u64 = 48_000;
const READINGS_PER_SECOND: u64 = 15;
const WINDOW: usize = 2048;
const FLOOR_DB: f64 = -60.0;
/// The mixer pans a mono microphone to both sides at `cos(45°)`, so its meter reads 3 dB less than
/// the file.
const PAN_DB: f64 = -3.010_299_956_639_812;
/// Time between two looks of the plugin at its scores.
const TICK_MS: u64 = 50;

/// Ground truth: the window, the lowest level and the lead of "one microphone clearly dominates".
const TRUTH_WINDOW_MS: u64 = 500;
const TRUTH_DB: f64 = -35.0;
const TRUTH_LEAD_DB: f64 = 10.0;
/// A person takes the floor after dominating this long with nobody else dominating in between.
const TURN_MS: u64 = 1000;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Options {
    pack: PathBuf,
    values: BTreeMap<String, Value>,
    json: bool,
    trace: Option<(u64, u64)>,
    phase_ms: u64,
    phases: u64,
}

struct Camera {
    id: String,
    shot: String,
    people: Vec<u64>,
    name: String,
}

struct Pack {
    duration_ms: u64,
    cameras: Vec<Camera>,
    /// Person and samples of each microphone.
    microphones: Vec<(u64, Vec<i16>)>,
}

fn options() -> Result<Options> {
    let mut args = std::env::args().skip(1);
    let mut pack = None;
    let mut values = BTreeMap::new();
    let (mut json, mut trace, mut phase_ms, mut phases) = (false, None, 0, 1);
    let known = manifest_keys()?;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--set" => {
                let pair = args.next().ok_or("--set needs key=value")?;
                let (key, value) = pair.split_once('=').ok_or("--set needs key=value")?;
                if !known.iter().any(|k| k == key) {
                    return Err(format!("unknown field {key}; the manifest has: {}", known.join(", ")).into());
                }
                values.insert(key.to_owned(), serde_json::from_str(value)?);
            }
            "--trace" => {
                let range = args.next().ok_or("--trace needs from-to in seconds")?;
                let (from, to) = range.split_once('-').ok_or("--trace needs from-to in seconds")?;
                let ms = |s: &str| s.parse::<f64>().map(|s| (s * 1000.0) as u64);
                trace = Some((ms(from)?, ms(to)?));
            }
            "--phase-ms" => phase_ms = args.next().ok_or("--phase-ms needs a number")?.parse()?,
            "--phases" => phases = args.next().ok_or("--phases needs a number")?.parse::<u64>()?.max(1),
            other if !other.starts_with("--") => pack = Some(PathBuf::from(other)),
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    Ok(Options {
        pack: pack.ok_or("usage: evaluate <pack dir> [--set key=value ...] [--json] [--trace from-to]")?,
        values,
        json,
        trace,
        phase_ms,
        phases,
    })
}

fn manifest_keys() -> Result<Vec<String>> {
    let manifest: Value = serde_json::from_str(include_str!("../manifest.json"))?;
    let ids = |fields: &Value, prefix: &str| -> Vec<String> {
        fields
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|field| field["id"].as_str().map(|id| format!("{prefix}{id}")))
            .collect()
    };
    let mut keys = ids(&manifest["fields"], "");
    for tool in manifest["tools"].as_array().into_iter().flatten() {
        let prefix = format!("{}.", tool["id"].as_str().unwrap_or_default());
        keys.extend(ids(&tool["fields"], &prefix));
    }
    Ok(keys)
}

/// The samples of a 16 bit mono PCM WAV file at 48 kHz. Kept as integers: a long pack in `f64`
/// takes four times the memory.
fn read_wav(path: &Path) -> Result<Vec<i16>> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let bad = || format!("{}: not a 16 bit mono 48 kHz PCM WAV", path.display());
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(bad().into());
    }
    let mut at = 12;
    let mut format_ok = false;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into()?) as usize;
        let body = &bytes[at + 8..bytes.len().min(at + 8 + size)];
        match &bytes[at..at + 4] {
            b"fmt " if body.len() >= 16 => {
                let short = |i: usize| u16::from_le_bytes([body[i], body[i + 1]]);
                let rate = u32::from_le_bytes(body[4..8].try_into()?);
                format_ok = short(0) == 1 && short(2) == 1 && u64::from(rate) == RATE && short(14) == 16;
            }
            b"data" if format_ok => {
                return Ok(body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|sample| i16::from_le_bytes([sample[0], sample[1]]))
                    .collect());
            }
            _ => {}
        }
        at += 8 + size + size % 2;
    }
    Err(bad().into())
}

fn read_pack(dir: &Path) -> Result<Pack> {
    let text = std::fs::read_to_string(dir.join("symulacja.json"))?;
    let pack: Value = serde_json::from_str(&text)?;
    let list = |key: &str| pack[key].as_array().cloned().ok_or(format!("no {key}"));
    let labels: BTreeMap<u64, String> = list("people")?
        .iter()
        .filter_map(|p| Some((p["id"].as_u64()?, p["label"].as_str()?.to_owned())))
        .collect();
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut cameras = Vec::new();
    for camera in list("cameras")? {
        let id = camera["id"].as_str().ok_or("camera without id")?.to_owned();
        let shot = camera["shot"].as_str().ok_or("camera without shot")?.to_owned();
        let people: Vec<u64> = camera["people"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        // The names the Studio project of a pack gives the scenes.
        let number = counts.entry(shot.clone()).or_default();
        *number += 1;
        let name = match (shot.as_str(), people.as_slice()) {
            ("close", [person]) => labels.get(person).cloned().unwrap_or_else(|| id.clone()),
            ("close", _) => format!("Zbliżenie {number}"),
            ("medium", _) => format!("Plan średni {number}"),
            _ => format!("Ogólna {number}"),
        };
        cameras.push(Camera { id, shot, people, name });
    }
    let mut microphones = Vec::new();
    for microphone in list("microphones")? {
        let file = microphone["file"].as_str().ok_or("microphone without file")?;
        if let Some(person) = microphone["person"].as_u64() {
            microphones.push((person, read_wav(&dir.join(file))?));
        }
    }
    let duration = pack["durationSeconds"].as_f64().ok_or("no durationSeconds")?;
    Ok(Pack {
        duration_ms: (duration * 1000.0) as u64,
        cameras,
        microphones,
    })
}

fn db(mean_square: f64) -> f64 {
    if mean_square > 0.0 {
        (10.0 * mean_square.log10() + PAN_DB).max(FLOOR_DB)
    } else {
        FLOOR_DB
    }
}

/// The level of `samples[end - length..end]`, as the mixer meter reads it.
fn level(samples: &[i16], end: usize, length: usize) -> f64 {
    let end = end.min(samples.len());
    let start = end.saturating_sub(length);
    let squares = samples[start..end].iter().map(|&s| (f64::from(s) / 32_768.0).powi(2));
    db(squares.sum::<f64>() / length as f64)
}

fn sample_at(ms: u64) -> usize {
    (ms * RATE / 1000) as usize
}

/// The microphone that clearly dominates around `ms`, from the files alone.
fn dominant(pack: &Pack, ms: u64) -> Option<u64> {
    let start = sample_at(ms.saturating_sub(TRUTH_WINDOW_MS / 2));
    let end = sample_at(ms + TRUTH_WINDOW_MS / 2);
    let mut per_person: BTreeMap<u64, f64> = BTreeMap::new();
    for (person, samples) in &pack.microphones {
        let level = level(samples, end, end - start);
        per_person
            .entry(*person)
            .and_modify(|best| *best = best.max(level))
            .or_insert(level);
    }
    let (&person, &loudest) = per_person.iter().max_by(|a, b| a.1.total_cmp(b.1))?;
    let clear = per_person
        .iter()
        .all(|(&other, &level)| other == person || loudest - level >= TRUTH_LEAD_DB);
    (loudest >= TRUTH_DB && clear).then_some(person)
}

/// `(start, person)` of each turn: who took the floor and since when.
fn turns(truth: &[Option<u64>]) -> Vec<(u64, u64)> {
    let mut turns: Vec<(u64, u64)> = Vec::new();
    // Person, start and dominated time of the run that may become a turn.
    let mut run: Option<(u64, u64, u64)> = None;
    for (step, person) in truth.iter().enumerate() {
        let now = step as u64 * TICK_MS;
        let Some(person) = *person else { continue };
        let (_, start, length) = match run {
            Some((of, start, length)) if of == person => (of, start, length + TICK_MS),
            _ => (person, now, TICK_MS),
        };
        run = Some((person, start, length));
        if length >= TURN_MS && turns.last().is_none_or(|&(_, of)| of != person) {
            turns.push((start, person));
        }
    }
    turns
}

fn stage_line(pack: &Pack) -> Value {
    let person = |id: u64| format!("p{id}");
    let mut people: Vec<u64> = pack.cameras.iter().flat_map(|c| c.people.iter().copied()).collect();
    people.extend(pack.microphones.iter().map(|m| m.0));
    people.sort_unstable();
    people.dedup();
    json!({
        "type": "stage",
        "project": { "id": "evaluate" },
        "people": people.iter().map(|&id| json!({ "id": person(id) })).collect::<Vec<_>>(),
        "cameras": pack.cameras.iter().map(|c| json!({
            "id": c.id, "shot": c.shot, "priority": 3, "frameUrl": null,
            "personIds": c.people.iter().map(|&id| person(id)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "microphones": pack.microphones.iter().enumerate().map(|(i, m)| json!({
            "channelId": format!("ch{i}"), "personId": person(m.0),
        })).collect::<Vec<_>>(),
        "scenes": pack.cameras.iter().map(|c| json!({
            "id": c.id, "cameraIds": [c.id],
            "personIds": c.people.iter().map(|&id| person(id)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

fn state(program: &str, cause: &str) -> Incoming {
    Incoming::State(State {
        mode: "auto".to_owned(),
        paused: false,
        can_cut: true,
        program_scene_id: Some(program.to_owned()),
        cause: cause.to_owned(),
    })
}

struct Run {
    /// Scene on Program at each tick.
    program: Vec<usize>,
    cuts: Vec<(u64, usize)>,
    announced: u32,
    withdrawn: u32,
    trace: String,
}

fn run(pack: &Pack, options: &Options, phase_ms: u64) -> Result<Run> {
    let mut director = Director::new();
    director.handle(protocol::parse(r#"{"type":"hello","api":1}"#)?.ok_or("hello")?, 0);
    let stage = protocol::parse(&stage_line(pack).to_string())?.ok_or("stage")?;
    let Incoming::Stage(message) = &stage else {
        return Err("stage".into());
    };
    let trace_stage = Stage::from_message(message);
    director.handle(stage.clone(), 0);
    let settings = json!({ "type": "settings", "values": options.values }).to_string();
    director.handle(protocol::parse(&settings)?.ok_or("settings")?, 0);
    let config = Config::from_values(&options.values);
    let mut trace_speaker = Speaker::default();

    let index = |id: &str| pack.cameras.iter().position(|c| c.id == id).ok_or("unknown scene");
    let mut program = 0;
    director.handle(state(&pack.cameras[program].id, "start"), 0);

    let mut out = Run {
        program: Vec::new(),
        cuts: Vec::new(),
        announced: 0,
        withdrawn: 0,
        trace: String::new(),
    };
    let mut reading = 0_u64;
    for now in (0..pack.duration_ms).step_by(TICK_MS as usize) {
        let mut messages = Vec::new();
        loop {
            let at = phase_ms + reading * 1000 / READINGS_PER_SECOND;
            if at > now {
                break;
            }
            let channels: Vec<Channel> = pack
                .microphones
                .iter()
                .enumerate()
                .map(|(i, (_, samples))| Channel {
                    channel_id: format!("ch{i}"),
                    rms_db: Some(level(samples, sample_at(at), WINDOW)),
                })
                .collect();
            let levels = Levels { channels };
            if options.trace.is_some_and(|(from, to)| (from..to).contains(&at)) {
                let mut seen = Vec::new();
                trace_speaker.on_levels(&levels, &trace_stage, &config, at, &mut seen);
                let speaking: Vec<&str> = seen
                    .iter()
                    .filter(|o| o.kind == SPEAKING && o.value >= 0.5)
                    .map(|o| o.subject.id.as_str())
                    .collect();
                write!(out.trace, "{:7.2}", at as f64 / 1000.0)?;
                for channel in &levels.channels {
                    write!(out.trace, " {:4.0}", channel.rms_db.unwrap_or(FLOOR_DB))?;
                }
                writeln!(
                    out.trace,
                    "  speaking {:<12} program {}",
                    speaking.join(","),
                    pack.cameras[program].id
                )?;
            } else {
                trace_speaker.on_levels(&levels, &trace_stage, &config, at, &mut Vec::new());
            }
            messages.extend(director.handle(Incoming::Levels(levels), now));
            reading += 1;
        }
        messages.extend(director.tick(now));
        for message in messages {
            match message {
                Outgoing::Next { id: Some(_), .. } => out.announced += 1,
                Outgoing::Next { id: None, .. } => out.withdrawn += 1,
                Outgoing::Cut { scene_id, .. } => {
                    program = index(&scene_id)?;
                    out.cuts.push((now, program));
                    director.handle(
                        Incoming::CutResult(CutResult {
                            scene_id: scene_id.clone(),
                            ok: true,
                            code: None,
                        }),
                        now,
                    );
                    director.handle(state(&scene_id, "director"), now);
                }
                Outgoing::Ready { .. } | Outgoing::Status { .. } => {}
            }
        }
        out.program.push(program);
    }
    Ok(out)
}

fn report(pack: &Pack, options: &Options, run: &Run) -> Value {
    let truth: Vec<Option<u64>> = (0..run.program.len())
        .map(|step| dominant(pack, step as u64 * TICK_MS))
        .collect();
    let close_of = |scene: usize, person: u64| {
        let camera = &pack.cameras[scene];
        camera.shot == "close" && camera.people == [person]
    };
    let (mut clear, mut close, mut other) = (0_u32, 0_u32, 0_u32);
    for (&scene, person) in run.program.iter().zip(&truth) {
        let Some(person) = *person else { continue };
        clear += 1;
        if close_of(scene, person) {
            close += 1;
        } else if pack.cameras[scene].people.contains(&person) {
            other += 1;
        }
    }
    let percent = |part: u32| 100.0 * f64::from(part) / f64::from(clear.max(1));

    let turns = turns(&truth);
    // The same, only while the person who dominates also has the turn: without the short
    // interjections of others, which a director rightly does not follow.
    let (mut in_turn, mut turn_close, mut turn_shown) = (0_u32, 0_u32, 0_u32);
    for (step, (&scene, person)) in run.program.iter().zip(&truth).enumerate() {
        let Some(person) = *person else { continue };
        let turn = turns.iter().rev().find(|turn| turn.0 <= step as u64 * TICK_MS);
        if turn.is_none_or(|turn| turn.1 != person) {
            continue;
        }
        in_turn += 1;
        turn_close += u32::from(close_of(scene, person));
        turn_shown += u32::from(pack.cameras[scene].people.contains(&person));
    }
    let of_turn = |part: u32| 100.0 * f64::from(part) / f64::from(in_turn.max(1));

    let mut delays = Vec::new();
    let mut missed = 0;
    for (i, &(start, person)) in turns.iter().enumerate() {
        let end = turns.get(i + 1).map_or(run.program.len() as u64 * TICK_MS, |t| t.0);
        let first = (start / TICK_MS..end / TICK_MS).find(|&step| close_of(run.program[step as usize], person));
        match first {
            Some(step) => delays.push((step * TICK_MS - start) as f64 / 1000.0),
            None => missed += 1,
        }
    }
    let mean_delay = delays.iter().sum::<f64>() / delays.len().max(1) as f64;

    let mut shots: Vec<f64> = run.cuts.windows(2).map(|c| (c[1].0 - c[0].0) as f64 / 1000.0).collect();
    shots.sort_by(f64::total_cmp);
    let median = shots.get(shots.len() / 2).copied().unwrap_or_default();

    let scenes: BTreeMap<&str, f64> = pack
        .cameras
        .iter()
        .enumerate()
        .map(|(i, camera)| {
            let ticks = run.program.iter().filter(|&&scene| scene == i).count();
            (camera.name.as_str(), ticks as f64 * TICK_MS as f64 / 1000.0)
        })
        .collect();

    json!({
        "pack": options.pack.display().to_string(),
        "set": options.values,
        "seconds": pack.duration_ms as f64 / 1000.0,
        "cuts": run.cuts.len(),
        "secondsPerCut": pack.duration_ms as f64 / 1000.0 / run.cuts.len().max(1) as f64,
        "shotSeconds": { "median": median, "shortest": shots.first(), "longest": shots.last() },
        "clearSeconds": f64::from(clear) * TICK_MS as f64 / 1000.0,
        "clearShownPercent": percent(close + other),
        "clearClosePercent": percent(close),
        "clearWidePercent": percent(other),
        "turns": turns.len(),
        "turnSeconds": f64::from(in_turn) * TICK_MS as f64 / 1000.0,
        "turnShownPercent": of_turn(turn_shown),
        "turnClosePercent": of_turn(turn_close),
        "turnsWithoutCloseUp": missed,
        "meanDelaySeconds": mean_delay,
        "announced": run.announced,
        "withdrawn": run.withdrawn,
        "sceneSeconds": scenes,
    })
}

/// The mean of each number of the reports; anything else is taken from the first.
fn mean(reports: &[&Value]) -> Value {
    match reports.first() {
        Some(Value::Object(first)) => first
            .keys()
            .map(|key| {
                let of: Vec<&Value> = reports.iter().map(|report| &report[key]).collect();
                (key.clone(), mean(&of))
            })
            .collect(),
        Some(Value::Number(_)) => {
            let numbers: Vec<f64> = reports.iter().filter_map(|report| report.as_f64()).collect();
            let value = numbers.iter().sum::<f64>() / numbers.len() as f64;
            json!((value * 10.0).round() / 10.0)
        }
        Some(&first) => first.clone(),
        None => Value::Null,
    }
}

fn print(report: &Value) {
    let number = |key: &str| report[key].as_f64().unwrap_or_default();
    println!(
        "pack {}  set {}  runs averaged {}",
        report["pack"].as_str().unwrap_or_default(),
        report["set"],
        report["phases"]
    );
    println!(
        "ground truth: one microphone clearly dominates when, over {TRUTH_WINDOW_MS} ms around the instant,\n  its level is at least {TRUTH_DB} dB and {TRUTH_LEAD_DB} dB above every other person's. A turn starts when a\n  person dominates for {TURN_MS} ms with nobody else dominating in between."
    );
    println!(
        "cuts {} (one every {:.1} s), announced {}, withdrawn {}",
        report["cuts"],
        number("secondsPerCut"),
        report["announced"],
        report["withdrawn"]
    );
    let shot = |key: &str| report["shotSeconds"][key].as_f64().unwrap_or_default();
    println!(
        "shot length: median {:.1} s, shortest {:.1} s, longest {:.1} s",
        shot("median"),
        shot("shortest"),
        shot("longest")
    );
    println!(
        "while one microphone clearly dominates ({:.0} s): that person on Program {:.0} % (close-up {:.0} %, wide {:.0} %)",
        number("clearSeconds"),
        number("clearShownPercent"),
        number("clearClosePercent"),
        number("clearWidePercent")
    );
    println!(
        "of that, while the person also has the turn ({:.0} s): on Program {:.0} %, close-up {:.0} %",
        number("turnSeconds"),
        number("turnShownPercent"),
        number("turnClosePercent")
    );
    println!(
        "turns {}: close-up after {:.1} s on average, never shown in {}",
        report["turns"],
        number("meanDelaySeconds"),
        report["turnsWithoutCloseUp"]
    );
    let scenes: Vec<String> = report["sceneSeconds"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, seconds)| format!("{name} {:.0} s", seconds.as_f64().unwrap_or_default()))
        .collect();
    println!("on Program: {}", scenes.join(", "));
}

fn main() -> Result<()> {
    let options = options()?;
    let pack = read_pack(&options.pack)?;
    let mut reports = Vec::new();
    let mut trace = String::new();
    for i in 0..options.phases {
        let shift = i * 1000 / READINGS_PER_SECOND / options.phases;
        let run = run(&pack, &options, options.phase_ms + shift)?;
        reports.push(report(&pack, &options, &run));
        if i == 0 {
            trace = run.trace;
        }
    }
    let mut report = mean(&reports.iter().collect::<Vec<_>>());
    report["phases"] = json!(options.phases);
    if !trace.is_empty() {
        println!("time    levels per microphone (dB), who counts as speaking");
        print!("{trace}");
    }
    if options.json {
        println!("{report}");
    } else {
        print(&report);
    }
    Ok(())
}
