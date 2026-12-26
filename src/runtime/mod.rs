//! Threads around the director. The loop owns the director; everything reaches it as an [`Event`].

mod faces;
mod pictures;

use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use moonbase_director_podcast::director::{Director, FramePlan};
use moonbase_director_podcast::protocol::{self, Incoming, Outgoing};
use moonbase_director_podcast::tools::face::Reading;
use moonbase_director_podcast::tools::occlusion::Grey;

/// A line of the log, on stderr.
macro_rules! log {
    ($($arg:tt)*) => {
        eprintln!($($arg)*)
    };
}
pub(crate) use log;

/// Time between two looks at the scores.
const TICK: Duration = Duration::from_millis(50);
/// The longest line of the standard.
const MAX_LINE: u64 = 1024 * 1024;

pub(crate) enum Event {
    Message(Incoming),
    Picture {
        camera_id: String,
        grey: Grey,
    },
    Face(Reading),
    /// stdin closed: Bridge asks the plugin to end.
    End,
}

/// Reads stdin until it closes. A line over the limit is skipped.
fn read_stdin(events: &Sender<Event>) {
    let mut input = std::io::stdin().lock();
    let mut line = Vec::new();
    let mut skipping = false;
    loop {
        line.clear();
        match (&mut input).take(MAX_LINE).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let whole = line.ends_with(b"\n");
        if std::mem::replace(&mut skipping, !whole) || !whole {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&line) else {
            log!("a line that is not UTF-8 is ignored");
            continue;
        };
        match protocol::parse(text) {
            Ok(Some(message)) => {
                if events.send(Event::Message(message)).is_err() {
                    break;
                }
            }
            Ok(None) => {}
            Err(error) => log!("a message is ignored: {error}"),
        }
    }
    let _ = events.send(Event::End);
}

/// Writes messages, each on a line of its own. A Bridge that does not read blocks only this thread.
fn write_stdout(messages: &Receiver<Outgoing>) {
    let out = std::io::stdout();
    for message in messages {
        let Ok(mut line) = serde_json::to_vec(&message) else {
            continue;
        };
        line.push(b'\n');
        let mut out = out.lock();
        if out.write_all(&line).and_then(|()| out.flush()).is_err() {
            break;
        }
    }
}

/// `models` in the plugin folder, or beside the program.
fn models_dir() -> PathBuf {
    let plugin = std::env::var_os("MOONBASE_DIRECTOR_PLUGIN_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok()?.parent().map(PathBuf::from))
        .unwrap_or_default();
    plugin.join("models")
}

pub(crate) fn run() {
    let (events, inbox) = channel();
    let (to_bridge, messages) = channel();
    let plan = Arc::new(Mutex::new(FramePlan::default()));
    thread::spawn(move || write_stdout(&messages));
    let faces = faces::spawn(models_dir(), events.clone());
    {
        let (events, plan, faces) = (events.clone(), Arc::clone(&plan), faces.clone());
        thread::spawn(move || pictures::run(&plan, &events, &faces));
    }
    thread::spawn(move || read_stdin(&events));

    let start = Instant::now();
    let now = || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut director = Director::new();
    let mut next_tick = Instant::now();
    'run: loop {
        let mut out = Vec::new();
        match inbox.recv_timeout(next_tick.saturating_duration_since(Instant::now())) {
            Ok(Event::Message(message)) => out = director.handle(message, now()),
            Ok(Event::Picture { camera_id, grey }) => director.on_picture(&camera_id, &grey, now()),
            Ok(Event::Face(reading)) => director.on_face(&reading, now()),
            Ok(Event::End) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() >= next_tick {
            next_tick = Instant::now() + TICK;
            out.extend(director.tick(now()));
            if let Ok(mut shared) = plan.lock() {
                *shared = director.frame_plan();
            }
        }
        for message in out {
            if to_bridge.send(message).is_err() {
                break 'run;
            }
        }
    }
    faces.stop();
}
