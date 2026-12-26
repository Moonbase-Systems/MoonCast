//! Fetches camera pictures from Bridge: one 320 px RGBA picture per camera, four times a second.
//! The 64 px grey picture of the occlusion tool is made from it here, so there is one request and
//! one age for both tools; the face model gets the same picture twice a second.

use std::collections::HashMap;
use std::io::Read;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use moonbase_director_podcast::director::{FramePlan, WatchedCamera};
use moonbase_director_podcast::tools::occlusion::{PICTURE_WIDTH, luma_grid};
use ureq::Agent;

use super::faces::{Faces, Job};
use super::{Event, log};

const WIDTH: u32 = 320;
const PERIOD: Duration = Duration::from_millis(250);
/// Outside `auto` Bridge answers 204; ask seldom.
const IDLE_PERIOD: Duration = Duration::from_millis(1000);
/// Time between two face pictures of one camera (a little under 500 ms, the period).
const FACE_PERIOD: Duration = Duration::from_millis(450);
/// A 640x640 RGBA picture and room to spare.
const MAX_BODY: u64 = 4 * 1024 * 1024;

#[derive(Default)]
struct Seen {
    seq: Option<String>,
    face_at: Option<Instant>,
}

struct Picture {
    seq: Option<String>,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn fetch(agent: &Agent, url: &str) -> Result<Option<Picture>, String> {
    // Pictures come from Bridge on this computer and nowhere else.
    if !url.starts_with("http://127.0.0.1:") {
        return Err("its address is not on 127.0.0.1".to_owned());
    }
    let mut response = agent
        .get(url)
        .query("width", WIDTH.to_string())
        .call()
        .map_err(|error| error.to_string())?;
    match response.status().as_u16() {
        200 => {}
        204 => return Ok(None),
        status => return Err(format!("status {status}")),
    }
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok());
    let size = |name: &str| {
        header(name)
            .and_then(|v| v.parse::<u32>().ok())
            .ok_or(format!("no {name}"))
    };
    let (width, height) = (size("x-moonbase-width")?, size("x-moonbase-height")?);
    let seq = header("x-moonbase-seq").map(str::to_owned);
    let mut rgba = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_BODY)
        .read_to_end(&mut rgba)
        .map_err(|error| error.to_string())?;
    if rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return Err(format!("{} bytes for {width}x{height}", rgba.len()));
    }
    Ok(Some(Picture {
        seq,
        width,
        height,
        rgba,
    }))
}

fn take(camera: &WatchedCamera, picture: Picture, seen: &mut Seen, min_score: f64, faces: &Faces) -> Option<Event> {
    if picture.seq.is_some() && picture.seq == seen.seq {
        return None;
    }
    seen.seq.clone_from(&picture.seq);
    let grey = camera
        .occlusion
        .then(|| luma_grid(picture.width, picture.height, &picture.rgba, PICTURE_WIDTH))
        .flatten();
    if camera.face && !faces.off() && seen.face_at.is_none_or(|at| at.elapsed() >= FACE_PERIOD) {
        seen.face_at = Some(Instant::now());
        #[expect(clippy::cast_possible_truncation, reason = "0.5..0.95")]
        faces.push(Job {
            camera_id: camera.id.clone(),
            width: picture.width,
            height: picture.height,
            rgba: picture.rgba,
            threshold: min_score as f32,
        });
    }
    grey.map(|grey| Event::Picture {
        camera_id: camera.id.clone(),
        grey,
    })
}

pub(crate) fn run(plan: &Arc<Mutex<FramePlan>>, events: &Sender<Event>, faces: &Faces) {
    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(500)))
        .http_status_as_error(false)
        .max_redirects(0)
        // A proxy of the environment has no business between two programs of one computer.
        .proxy(None)
        .build()
        .into();
    let mut seen: HashMap<String, Seen> = HashMap::new();
    let mut complained: HashMap<String, String> = HashMap::new();
    loop {
        let started = Instant::now();
        let Ok(plan) = plan.lock().map(|plan| plan.clone()) else {
            return;
        };
        for camera in &plan.cameras {
            match fetch(&agent, &camera.url) {
                Ok(Some(picture)) => {
                    complained.remove(&camera.id);
                    let seen = seen.entry(camera.id.clone()).or_default();
                    if let Some(event) = take(camera, picture, seen, plan.face_min_score, faces)
                        && events.send(event).is_err()
                    {
                        return;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    // Say it once per camera and kind of fault.
                    if complained.get(&camera.id) != Some(&error) {
                        log!("no picture of camera {}: {error}", camera.id);
                        complained.insert(camera.id.clone(), error);
                    }
                }
            }
        }
        let period = if plan.auto { PERIOD } else { IDLE_PERIOD };
        thread::sleep(period.saturating_sub(started.elapsed()));
    }
}
