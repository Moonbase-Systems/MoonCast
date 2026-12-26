//! The face model on its own thread. A failure turns only the face tool off, and says so once.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use moonbase_director_podcast::face_model::Detector;
use moonbase_director_podcast::tools::face::Reading;

use super::{Event, log};

/// Pictures waiting for the model. A full queue drops the picture.
const QUEUE: usize = 4;
/// Failed runs in a row that turn the tool off.
const MAX_ERRORS: u32 = 3;

/// One picture for the model.
pub(crate) struct Job {
    pub(crate) camera_id: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
    pub(crate) threshold: f32,
}

#[derive(Clone)]
pub(crate) struct Faces {
    jobs: SyncSender<Option<Job>>,
    off: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

impl Faces {
    /// The tool turned itself off: no more pictures are needed.
    pub(crate) fn off(&self) -> bool {
        self.off.load(Ordering::SeqCst)
    }

    /// Never blocks.
    pub(crate) fn push(&self, job: Job) {
        let _ = self.jobs.try_send(Some(job));
    }

    /// Asks the thread to leave the library before the process ends, and waits a little.
    pub(crate) fn stop(&self) {
        let _ = self.jobs.try_send(None);
        let deadline = Instant::now() + Duration::from_millis(500);
        while !self.done.load(Ordering::SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn panic_text(panic: &(dyn Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

/// The model loads with the first picture.
pub(crate) fn spawn(models: PathBuf, events: Sender<Event>) -> Faces {
    let (jobs, inbox) = sync_channel::<Option<Job>>(QUEUE);
    let faces = Faces {
        jobs,
        off: Arc::new(AtomicBool::new(false)),
        done: Arc::new(AtomicBool::new(true)),
    };
    let (off, done) = (Arc::clone(&faces.off), Arc::clone(&faces.done));
    thread::spawn(move || {
        let turn_off = |why: String| {
            log!("face detection is off: {why}");
            off.store(true, Ordering::SeqCst);
        };
        let mut detector: Option<Detector> = None;
        let mut errors = 0;
        while let Ok(Some(job)) = inbox.recv() {
            done.store(false, Ordering::SeqCst);
            if detector.is_none() {
                match catch_unwind(AssertUnwindSafe(|| Detector::load(&models))) {
                    Ok(Ok(loaded)) => {
                        log!("face detection runs");
                        detector = Some(loaded);
                    }
                    Ok(Err(error)) => {
                        turn_off(error);
                        break;
                    }
                    Err(panic) => {
                        turn_off(format!("the library crashed while loading: {}", panic_text(&*panic)));
                        break;
                    }
                }
            }
            let Some(model) = detector.as_mut() else { break };
            let run = catch_unwind(AssertUnwindSafe(|| {
                model.detect(job.width, job.height, &job.rgba, job.threshold)
            }));
            match run {
                Ok(Ok(found)) => {
                    errors = 0;
                    let reading = Reading {
                        camera_id: job.camera_id,
                        faces: u32::try_from(found.len()).unwrap_or(u32::MAX),
                        best_score: found.first().map_or(0.0, |face| face.score),
                    };
                    if events.send(Event::Face(reading)).is_err() {
                        break;
                    }
                }
                Ok(Err(error)) => {
                    errors += 1;
                    log!("a face run failed ({errors}/{MAX_ERRORS}): {error}");
                    if errors >= MAX_ERRORS {
                        turn_off("the model failed three times in a row".to_owned());
                        break;
                    }
                }
                // After a panic inside native code the session is not safe to use again.
                Err(panic) => {
                    turn_off(format!("the model crashed: {}", panic_text(&*panic)));
                    break;
                }
            }
        }
        drop(detector);
        done.store(true, Ordering::SeqCst);
    });
    faces
}
