//! The host side of the standard, for the tests.
#![allow(dead_code, reason = "each test file uses a part of the host")]
#![allow(unreachable_pub, reason = "shared by test files")]

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const LOUD: f64 = -20.0;
pub const QUIET: f64 = -60.0;
const WIDTH: usize = 320;
const HEIGHT: usize = 180;

/// The program under test: the one of this build, or `MOONBASE_PLUGIN_PROGRAM` (to run these
/// tests on another system than the one that built them).
pub fn program() -> PathBuf {
    std::env::var_os("MOONBASE_PLUGIN_PROGRAM").map_or_else(
        || PathBuf::from(env!("CARGO_BIN_EXE_moonbase-director-podcast")),
        PathBuf::from,
    )
}

/// A folder of this test run, under `target/tmp` or beside `MOONBASE_PLUGIN_PROGRAM`.
pub fn folder(name: &str) -> PathBuf {
    let beside = std::env::var_os("MOONBASE_PLUGIN_PROGRAM").map(PathBuf::from);
    beside
        .and_then(|program| program.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")))
        .join(name)
}

/// What the camera server shows.
#[derive(Default)]
pub struct Cameras {
    covered: Mutex<HashSet<String>>,
    /// An RGBA picture of 320x180 every camera shows instead of the checkerboard.
    picture: Mutex<Option<Vec<u8>>>,
    seq: AtomicU64,
    requests: AtomicU64,
}

fn checkerboard() -> Vec<u8> {
    (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let luma = if (x / 40 + y / 40) % 2 == 0 { 40 } else { 200 };
            [luma, luma, luma, 255]
        })
        .collect()
}

fn answer(stream: TcpStream, cameras: &Cameras) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    loop {
        let mut request = String::new();
        if reader.read_line(&mut request)? == 0 {
            return Ok(());
        }
        let mut header = String::new();
        while reader.read_line(&mut header)? > 2 {
            header.clear();
        }
        let path = request.split(' ').nth(1).unwrap_or_default();
        let Some(camera) = path
            .strip_prefix("/director/cameras/")
            .and_then(|rest| rest.split_once(".rgba?width=320"))
        else {
            write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
            continue;
        };
        cameras.requests.fetch_add(1, Ordering::SeqCst);
        let covered = cameras.covered.lock().expect("lock").contains(camera.0);
        let body = if covered {
            vec![0; WIDTH * HEIGHT * 4]
        } else {
            cameras
                .picture
                .lock()
                .expect("lock")
                .clone()
                .unwrap_or_else(checkerboard)
        };
        let seq = cameras.seq.fetch_add(1, Ordering::SeqCst);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\
             X-Moonbase-Width: {WIDTH}\r\nX-Moonbase-Height: {HEIGHT}\r\nX-Moonbase-Seq: {seq}\r\n\
             X-Moonbase-Age-Ms: 5\r\n\r\n",
            body.len()
        )?;
        stream.write_all(&body)?;
    }
}

fn serve(cameras: Arc<Cameras>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let cameras = Arc::clone(&cameras);
            thread::spawn(move || answer(stream, &cameras));
        }
    });
    port
}

/// The plugin as a child process of the test.
pub struct Host {
    child: Child,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    lines: Receiver<Value>,
    cameras: Arc<Cameras>,
    port: u16,
    voices: Arc<Mutex<Option<(f64, f64)>>>,
    mode: String,
    program: String,
}

impl Host {
    /// The program of this build, with an empty plugin folder: no face model.
    pub fn start() -> Self {
        Self::start_from(&program(), &folder("plugin"))
    }

    pub fn start_from(program: &std::path::Path, folder: &std::path::Path) -> Self {
        std::fs::create_dir_all(folder).expect("folder");
        let mut child = Command::new(program)
            .current_dir(folder)
            .env("MOONBASE_DIRECTOR_API", "1")
            .env("MOONBASE_DIRECTOR_PLUGIN_DIR", folder)
            .env("MOONBASE_DIRECTOR_DATA_DIR", folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("the plugin starts");
        let (sender, lines) = channel();
        let stdout = child.stdout.take().expect("stdout");
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("not a protocol line: {line}"));
                if sender.send(value).is_err() {
                    break;
                }
            }
        });
        let cameras = Arc::new(Cameras::default());
        let port = serve(Arc::clone(&cameras));
        let stdin = Arc::new(Mutex::new(child.stdin.take()));
        let voices: Arc<Mutex<Option<(f64, f64)>>> = Arc::default();
        let (input, heard) = (Arc::clone(&stdin), Arc::clone(&voices));
        // `levels`, about 15 times a second, as Bridge sends them.
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(66));
                let Some((anna, marek)) = *heard.lock().expect("lock") else {
                    continue;
                };
                let levels = json!({ "type": "levels", "channels": [
                    { "channelId": "ch-anna", "rmsDb": anna, "peakDb": anna },
                    { "channelId": "ch-marek", "rmsDb": marek, "peakDb": marek },
                ] });
                let mut input = input.lock().expect("lock");
                let Some(input) = input.as_mut() else { break };
                if writeln!(input, "{levels}").is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            stdin,
            lines,
            cameras,
            port,
            voices,
            mode: "manual".to_owned(),
            program: "scene-wide".to_owned(),
        }
    }

    /// Past the handshake, with two people, three cameras, the wide scene on Program, in manual.
    pub fn studio(settings: &Value) -> Self {
        let mut host = Self::start();
        host.open(settings);
        host
    }

    pub fn open(&mut self, settings: &Value) {
        self.send(&json!({ "type": "hello", "api": 1, "bridge": { "version": "0.4.0" } }));
        self.expect("ready", 2000, |m| m["type"] == "ready");
        let url = |id: &str| format!("http://127.0.0.1:{}/director/cameras/{id}.rgba", self.port);
        let camera = |id: &str, shot: &str, priority: u8, people: &[&str]| json!({ "id": id, "name": id, "shot": shot, "priority": priority, "personIds": people, "frameUrl": url(id) });
        let both = ["person-anna", "person-marek"];
        let stage = json!({
            "type": "stage",
            "project": { "id": "project-1", "name": "Podcast" },
            "people": [{ "id": "person-anna", "name": "Anna" }, { "id": "person-marek", "name": "Marek" }],
            "cameras": [
                camera("camera-1", "close", 4, &both[..1]),
                camera("camera-2", "close", 4, &both[1..]),
                camera("camera-3", "wide", 3, &both),
            ],
            "microphones": [
                { "id": "mic-1", "name": "Anna", "channelId": "ch-anna", "personId": "person-anna" },
                { "id": "mic-2", "name": "Marek", "channelId": "ch-marek", "personId": "person-marek" },
            ],
            "scenes": [
                { "id": "scene-anna", "name": "Anna", "cameraIds": ["camera-1"], "personIds": &both[..1] },
                { "id": "scene-marek", "name": "Marek", "cameraIds": ["camera-2"], "personIds": &both[1..] },
                { "id": "scene-wide", "name": "Wide", "cameraIds": ["camera-3"], "personIds": both },
            ],
        });
        self.send(&stage);
        self.settings(settings);
        self.state("start");
    }

    pub fn send(&self, message: &Value) {
        self.send_raw(&message.to_string());
    }

    pub fn send_raw(&self, line: &str) {
        let mut stdin = self.stdin.lock().expect("lock");
        writeln!(stdin.as_mut().expect("open"), "{line}").expect("write");
    }

    pub fn settings(&self, values: &Value) {
        self.send(&json!({ "type": "settings", "values": values }));
    }

    fn state(&self, cause: &str) {
        self.send(&json!({
            "type": "state", "mode": self.mode, "paused": false, "canCut": self.mode == "auto",
            "programSceneId": self.program, "session": "running", "cause": cause,
        }));
    }

    pub fn mode(&mut self, mode: &str) {
        mode.clone_into(&mut self.mode);
        self.state("operator");
    }

    pub fn pick(&mut self, scene: &str) {
        scene.clone_into(&mut self.program);
        self.state("operator");
    }

    /// Accept a cut, as Bridge does: the answer, then the new state.
    pub fn accept(&mut self, scene: &str) {
        self.send(&json!({ "type": "cut.result", "sceneId": scene, "ok": true }));
        scene.clone_into(&mut self.program);
        self.state("director");
    }

    pub fn speak(&self, anna: f64, marek: f64) {
        *self.voices.lock().expect("lock") = Some((anna, marek));
    }

    pub fn cover(&self, camera: &str, covered: bool) {
        let mut set = self.cameras.covered.lock().expect("lock");
        if covered {
            set.insert(camera.to_owned());
        } else {
            set.remove(camera);
        }
    }

    pub fn show(&self, picture: Option<Vec<u8>>) {
        *self.cameras.picture.lock().expect("lock") = picture;
    }

    pub fn requests(&self) -> u64 {
        self.cameras.requests.load(Ordering::SeqCst)
    }

    fn next_line(&self, deadline: Instant) -> Option<Value> {
        self.lines
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()
    }

    /// The first message that matches, within `ms`.
    pub fn expect(&self, what: &str, ms: u64, matches: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_millis(ms);
        while let Some(message) = self.next_line(deadline) {
            if matches(&message) {
                return message;
            }
        }
        panic!("no {what} within {ms} ms");
    }

    pub fn never(&self, what: &str, ms: u64, matches: impl Fn(&Value) -> bool) {
        let deadline = Instant::now() + Duration::from_millis(ms);
        while let Some(message) = self.next_line(deadline) {
            assert!(!matches(&message), "{what}: {message}");
        }
    }

    pub fn cut(&self, ms: u64) -> Value {
        self.expect("cut", ms, |m| m["type"] == "cut")
    }

    /// The first cut, which must go to `scene`.
    pub fn cut_to(&self, scene: &str, ms: u64) -> Value {
        let cut = self.cut(ms);
        assert_eq!(cut["sceneId"], scene, "{cut}");
        cut
    }

    /// Close stdin and wait for the exit code.
    pub fn close(mut self, within: Duration) -> Option<i32> {
        self.stdin.lock().expect("lock").take();
        let deadline = Instant::now() + within;
        loop {
            if let Some(status) = self.child.try_wait().expect("wait") {
                return status.code();
            }
            assert!(Instant::now() < deadline, "the plugin did not exit in {within:?}");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
