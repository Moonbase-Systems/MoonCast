//! The `UltraFace` RFB-320 model (MIT), run by ONNX Runtime 1.31, which is loaded at run time from
//! the plugin's `models` folder. The model's graph decodes the boxes itself: `boxes` holds corners
//! in 0..1 and `scores` holds `[background, face]` for each of 4420 anchors. What is left is a
//! threshold and non-maximum suppression.

use std::path::Path;

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;

/// Model input width.
pub const INPUT_WIDTH: u32 = 320;
/// Model input height.
pub const INPUT_HEIGHT: u32 = 240;
/// File name of the model.
pub const MODEL_FILE: &str = "version-RFB-320.onnx";
/// File name of ONNX Runtime on this system.
pub const RUNTIME_FILE: &str = if cfg!(windows) {
    "onnxruntime.dll"
} else {
    "libonnxruntime.so.1.31.0"
};
/// Boxes overlapping more than this are one face.
const IOU_THRESHOLD: f32 = 0.3;
/// Best candidates kept before suppression.
const CANDIDATES: usize = 200;
const ANCHORS: i64 = 4420;
const SCORES: &str = "scores";
const BOXES: &str = "boxes";

/// A face in 0..1 picture coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceBox {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub score: f32,
}

/// `[1, 3, 240, 320]` f32, RGB, `(v - 127) / 128`, the picture stretched to 320x240 by the nearest
/// row and column (as the model's reference code does). `None` when `rgba` is short or a side is 0.
pub fn input_tensor(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<f32>> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }
    let (out_w, out_h) = (INPUT_WIDTH as usize, INPUT_HEIGHT as usize);
    let plane = out_w * out_h;
    let mut out = vec![0.0_f32; 3 * plane];
    for y in 0..out_h {
        let source_row = (y * h / out_h) * w;
        for x in 0..out_w {
            let pixel = (source_row + x * w / out_w) * 4;
            for channel in 0..3 {
                out[channel * plane + y * out_w + x] = (f32::from(rgba[pixel + channel]) - 127.0) / 128.0;
            }
        }
    }
    Some(out)
}

/// Intersection over union of two boxes.
fn iou(a: &FaceBox, b: &FaceBox) -> f32 {
    let width = (a.x2.min(b.x2) - a.x1.max(b.x1)).max(0.0);
    let height = (a.y2.min(b.y2) - a.y1.max(b.y1)).max(0.0);
    let inter = width * height;
    let area = |f: &FaceBox| (f.x2 - f.x1).max(0.0) * (f.y2 - f.y1).max(0.0);
    let union = area(a) + area(b) - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// Faces from the two outputs: score above `threshold`, the 200 best, then greedy suppression,
/// best first.
pub fn decode(scores: &[f32], boxes: &[f32], threshold: f32) -> Vec<FaceBox> {
    let n = (scores.len() / 2).min(boxes.len() / 4);
    let mut candidates: Vec<FaceBox> = (0..n)
        .filter_map(|i| {
            let score = scores[2 * i + 1];
            (score > threshold).then(|| FaceBox {
                x1: boxes[4 * i],
                y1: boxes[4 * i + 1],
                x2: boxes[4 * i + 2],
                y2: boxes[4 * i + 3],
                score,
            })
        })
        .collect();
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
    candidates.truncate(CANDIDATES);
    let mut kept: Vec<FaceBox> = Vec::new();
    for candidate in candidates {
        if kept.iter().all(|k| iou(k, &candidate) <= IOU_THRESHOLD) {
            kept.push(candidate);
        }
    }
    kept
}

/// The loaded model. One thread owns it.
pub struct Detector {
    // The session keeps its own clone of the environment; this one is held for clarity.
    _env: Environment,
    session: Session,
    input: String,
}

impl std::fmt::Debug for Detector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Detector")
            .field("input", &self.input)
            .finish_non_exhaustive()
    }
}

impl Detector {
    /// Loads ONNX Runtime 1.31 and the model from `dir`. Call it inside `catch_unwind`: the
    /// library is native code.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let (runtime, model) = (dir.join(RUNTIME_FILE), dir.join(MODEL_FILE));
        for file in [&runtime, &model] {
            if !file.is_file() {
                return Err(format!("{} is missing", file.display()));
            }
        }
        let version = ort::util::probe(&runtime);
        if version != Some(31) {
            return Err(format!(
                "{} is not ONNX Runtime 1.31 (found {version:?}); on Windows it needs the Microsoft Visual C++ Redistributable",
                runtime.display()
            ));
        }
        let text = |error: &dyn std::fmt::Display| error.to_string();
        let env = ort::init_from(&runtime)
            .map_err(|e| text(&e))?
            .with_name("moonbase-director-podcast")
            .with_telemetry(false)
            .build()
            .map_err(|e| text(&e))?;
        let builder = Session::builder(&env).map_err(|e| text(&e))?;
        let builder = builder.with_intra_threads(1).map_err(|e| text(&e))?;
        let mut builder = builder.with_inter_threads(1).map_err(|e| text(&e))?;
        let session = builder.commit_from_file(&model).map_err(|e| text(&e))?;
        let input = session
            .inputs()
            .first()
            .map(|input| input.name().to_owned())
            .ok_or("the model has no input")?;
        for name in [SCORES, BOXES] {
            if !session.outputs().iter().any(|output| output.name() == name) {
                return Err(format!("the model has no output `{name}`"));
            }
        }
        Ok(Self {
            _env: env,
            session,
            input,
        })
    }

    /// Faces in a tight RGBA picture.
    pub fn detect(&mut self, width: u32, height: u32, rgba: &[u8], threshold: f32) -> Result<Vec<FaceBox>, String> {
        let data = input_tensor(width, height, rgba).ok_or("the picture is empty or short")?;
        let shape = [1_usize, 3, INPUT_HEIGHT as usize, INPUT_WIDTH as usize];
        let tensor = Tensor::from_array((shape, data.into_boxed_slice())).map_err(|e| e.to_string())?;
        let outputs = self
            .session
            .run(ort::inputs![self.input.as_str() => tensor])
            .map_err(|e| e.to_string())?;
        let (score_shape, scores) = outputs[SCORES].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let (box_shape, boxes) = outputs[BOXES].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        if score_shape[..] != [1, ANCHORS, 2] || box_shape[..] != [1, ANCHORS, 4] {
            return Err(format!(
                "unexpected shapes: scores {score_shape:?}, boxes {box_shape:?}"
            ));
        }
        Ok(decode(scores, boxes, threshold))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(x1: f32, y1: f32, x2: f32, y2: f32, score: f32) -> FaceBox {
        FaceBox { x1, y1, x2, y2, score }
    }

    #[test]
    fn input_tensor_normalises_and_orders_channels() {
        let tensor = input_tensor(2, 2, &[255, 127, 0, 255].repeat(4)).expect("tensor");
        let plane = (INPUT_WIDTH * INPUT_HEIGHT) as usize;
        assert_eq!(tensor.len(), 3 * plane);
        assert!((tensor[0] - 1.0).abs() < 1e-6);
        assert!(tensor[plane].abs() < 1e-6);
        assert!((tensor[2 * plane] + 127.0 / 128.0).abs() < 1e-6);
        assert_eq!(input_tensor(4, 4, &[0; 10]), None);
        assert_eq!(input_tensor(0, 4, &[]), None);
    }

    fn pack(boxes: &[FaceBox]) -> (Vec<f32>, Vec<f32>) {
        let scores = boxes.iter().flat_map(|b| [1.0 - b.score, b.score]).collect();
        let coords = boxes.iter().flat_map(|b| [b.x1, b.y1, b.x2, b.y2]).collect();
        (scores, coords)
    }

    #[test]
    fn decode_thresholds_and_merges() {
        let low = face(0.0, 0.0, 0.1, 0.1, 0.69);
        let high = face(0.3, 0.3, 0.4, 0.4, 0.71);
        let (s, c) = pack(&[low, high]);
        assert_eq!(decode(&s, &c, 0.7).len(), 1);
        assert_eq!(decode(&s, &c, 0.5).len(), 2);
        let a = face(0.0, 0.0, 0.4, 0.4, 0.9);
        let near = face(0.0, 0.0, 0.4, 0.2, 0.8); // IoU 0.5
        let far = face(0.0, 0.0, 0.08, 0.4, 0.8); // IoU 0.2
        let (s, c) = pack(&[a, near]);
        assert_eq!(decode(&s, &c, 0.7).len(), 1);
        let (s, c) = pack(&[a, far]);
        assert_eq!(decode(&s, &c, 0.7).len(), 2);
        assert!(decode(&[], &[], 0.7).is_empty());
    }

    #[test]
    fn a_missing_file_is_an_error_not_a_panic() {
        let error = Detector::load(Path::new("/nonexistent")).expect_err("no files");
        assert!(error.contains("is missing"), "{error}");
    }
}
