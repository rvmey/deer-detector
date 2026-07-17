use image::{imageops::FilterType, RgbImage};
use ndarray::{Array4, ArrayView2};
use ort::session::Session;
use ort::value::TensorRef;

use crate::detection::{non_max_suppression, BoundingBox, Candidate};

/// Describes the resize+pad transform applied to fit a source frame into a
/// square model-input size (Ultralytics "letterbox" convention: scale to fit,
/// pad the remainder with mid-gray).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LetterboxTransform {
    pub scale: f32,
    pub pad_x: f32,
    pub pad_y: f32,
}

pub fn compute_letterbox(src_w: u32, src_h: u32, dst: u32) -> LetterboxTransform {
    let scale = (dst as f32 / src_w as f32).min(dst as f32 / src_h as f32);
    let new_w = (src_w as f32 * scale).round();
    let new_h = (src_h as f32 * scale).round();
    LetterboxTransform {
        scale,
        pad_x: (dst as f32 - new_w) / 2.0,
        pad_y: (dst as f32 - new_h) / 2.0,
    }
}

/// Resizes `img` to fit inside a `dst`x`dst` square, padding with mid-gray
/// (114,114,114), matching the Ultralytics preprocessing convention.
pub fn letterbox_image(img: &RgbImage, dst: u32) -> (RgbImage, LetterboxTransform) {
    let (src_w, src_h) = img.dimensions();
    let transform = compute_letterbox(src_w, src_h, dst);
    let new_w = ((src_w as f32) * transform.scale).round().max(1.0) as u32;
    let new_h = ((src_h as f32) * transform.scale).round().max(1.0) as u32;

    let resized = image::imageops::resize(img, new_w, new_h, FilterType::Triangle);
    let mut canvas = RgbImage::from_pixel(dst, dst, image::Rgb([114, 114, 114]));
    image::imageops::overlay(
        &mut canvas,
        &resized,
        transform.pad_x.round() as i64,
        transform.pad_y.round() as i64,
    );
    (canvas, transform)
}

/// Converts an HWC rgb8 image into a normalized NCHW f32 tensor (values in
/// `[0, 1]`), the input layout Ultralytics ONNX exports expect.
pub fn to_chw_normalized(img: &RgbImage) -> Array4<f32> {
    let (w, h) = img.dimensions();
    let mut arr = Array4::<f32>::zeros((1, 3, h as usize, w as usize));
    for (x, y, pixel) in img.enumerate_pixels() {
        arr[[0, 0, y as usize, x as usize]] = pixel[0] as f32 / 255.0;
        arr[[0, 1, y as usize, x as usize]] = pixel[1] as f32 / 255.0;
        arr[[0, 2, y as usize, x as usize]] = pixel[2] as f32 / 255.0;
    }
    arr
}

fn invert_letterbox_point(x: f32, y: f32, t: &LetterboxTransform) -> (f32, f32) {
    ((x - t.pad_x) / t.scale, (y - t.pad_y) / t.scale)
}

/// Maps a model-space candidate back into preview-frame pixel space and
/// resolves its class name.
pub fn candidate_to_bbox(
    candidate: &Candidate,
    transform: &LetterboxTransform,
    class_names: &[String],
) -> BoundingBox {
    let (cx, cy) = invert_letterbox_point(candidate.cx, candidate.cy, transform);
    let w = candidate.w / transform.scale;
    let h = candidate.h / transform.scale;
    let class_name = class_names
        .get(candidate.class_id)
        .cloned()
        .unwrap_or_else(|| format!("class_{}", candidate.class_id));

    BoundingBox {
        class_name,
        confidence: candidate.confidence,
        x: cx - w / 2.0,
        y: cy - h / 2.0,
        width: w,
        height: h,
    }
}

/// Decodes a YOLOv8/v11-style output tensor, already transposed to shape
/// `[N, 4 + num_classes]` (box in `cx,cy,w,h` model-pixel space followed by
/// per-class scores, no separate objectness column), keeping only rows whose
/// best class score clears `confidence_threshold`.
pub fn decode_output(output: ArrayView2<f32>, confidence_threshold: f32) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for row in output.rows() {
        let cx = row[0];
        let cy = row[1];
        let w = row[2];
        let h = row[3];

        let mut best_idx = 0usize;
        let mut best_score = f32::MIN;
        for (idx, &score) in row.iter().skip(4).enumerate() {
            if score > best_score {
                best_score = score;
                best_idx = idx;
            }
        }

        if best_score >= confidence_threshold {
            candidates.push(Candidate {
                class_id: best_idx,
                confidence: best_score,
                cx,
                cy,
                w,
                h,
            });
        }
    }
    candidates
}

/// Parses Ultralytics' ONNX metadata `names` field, stored as a Python
/// dict-repr string (e.g. `"{0: 'deer', 1: 'person'}"`), not JSON. Returns
/// `None` if the string doesn't look like that shape, so callers can fall
/// back to synthetic `class_N` labels.
pub fn parse_class_names(repr: &str) -> Option<Vec<String>> {
    let trimmed = repr.trim();
    let inner = trimmed.strip_prefix('{')?.strip_suffix('}')?;

    let mut entries: Vec<(usize, String)> = Vec::new();
    for part in inner.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (key, value) = part.split_once(':')?;
        let idx: usize = key.trim().parse().ok()?;
        let name = value
            .trim()
            .trim_matches(|c| c == '\'' || c == '"')
            .to_string();
        entries.push((idx, name));
    }

    if entries.is_empty() {
        return None;
    }
    entries.sort_by_key(|(idx, _)| *idx);
    Some(entries.into_iter().map(|(_, name)| name).collect())
}

/// Runs full postprocessing (decode + NMS + letterbox inversion) for one
/// inference pass.
pub fn postprocess(
    output: ArrayView2<f32>,
    transform: &LetterboxTransform,
    class_names: &[String],
    confidence_threshold: f32,
    iou_threshold: f32,
) -> Vec<BoundingBox> {
    let candidates = decode_output(output, confidence_threshold);
    let kept = non_max_suppression(candidates, iou_threshold);
    kept.iter()
        .map(|c| candidate_to_bbox(c, transform, class_names))
        .collect()
}

/// Thin wrapper around an ONNX Runtime session for a loaded YOLO model.
pub struct Model {
    session: Session,
}

impl Model {
    pub fn load(model_path: &str) -> Result<Self, String> {
        let session = Session::builder()
            .map_err(|e| e.to_string())?
            .commit_from_file(model_path)
            .map_err(|e| e.to_string())?;
        Ok(Self { session })
    }

    /// Best-effort extraction of class names embedded in the ONNX model's
    /// metadata by Ultralytics' exporter. Falls back to an empty list (the
    /// caller then labels boxes as `class_N`) if metadata is absent or in an
    /// unrecognized format.
    pub fn class_names(&self) -> Vec<String> {
        self.session
            .metadata()
            .ok()
            .and_then(|metadata| metadata.custom("names"))
            .and_then(|raw| parse_class_names(&raw))
            .unwrap_or_default()
    }

    /// Runs inference on a single letterboxed+normalized frame and returns
    /// the finalized, preview-space bounding boxes.
    pub fn infer(
        &mut self,
        rgb_frame: &RgbImage,
        input_size: u32,
        class_names: &[String],
        confidence_threshold: f32,
        iou_threshold: f32,
    ) -> Result<Vec<BoundingBox>, String> {
        let (letterboxed, transform) = letterbox_image(rgb_frame, input_size);
        let input = to_chw_normalized(&letterboxed);

        let input_value = TensorRef::from_array_view(&input).map_err(|e| e.to_string())?;
        let outputs = self
            .session
            .run(ort::inputs!["images" => input_value])
            .map_err(|e| e.to_string())?;
        let output = outputs["output0"]
            .try_extract_array::<f32>()
            .map_err(|e| e.to_string())?;
        // Model output is [1, 4+num_classes, N]; squeeze the batch dim and
        // transpose to [N, 4+num_classes] for row-wise decoding.
        let output = output
            .index_axis(ndarray::Axis(0), 0)
            .t()
            .as_standard_layout()
            .to_owned()
            .into_dimensionality::<ndarray::Ix2>()
            .map_err(|e| e.to_string())?;

        Ok(postprocess(
            output.view(),
            &transform,
            class_names,
            confidence_threshold,
            iou_threshold,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ndarray::array;

    #[test]
    fn letterbox_computes_scale_and_centers_padding_for_wide_source() {
        let transform = compute_letterbox(1920, 1080, 640);

        assert!((transform.scale - (640.0 / 1920.0)).abs() < 1e-6);
        assert!(transform.pad_x.abs() < 1e-3);
        assert!(transform.pad_y > 0.0);
    }

    #[test]
    fn letterbox_image_produces_target_square_size() {
        let img = RgbImage::from_pixel(960, 540, image::Rgb([10, 20, 30]));
        let (out, _transform) = letterbox_image(&img, 640);
        assert_eq!(out.dimensions(), (640, 640));
    }

    #[test]
    fn invert_letterbox_point_round_trips_center() {
        let transform = compute_letterbox(960, 540, 640);
        // Center of the source image should map to the center of the padded
        // square after forward+inverse transform.
        let model_x = 320.0;
        let model_y = 320.0;
        let (x, y) = invert_letterbox_point(model_x, model_y, &transform);
        assert!((x - 480.0).abs() < 1.0);
        assert!((y - 270.0).abs() < 1.0);
    }

    #[test]
    fn decode_output_picks_best_class_and_filters_by_threshold() {
        // Two rows: [cx,cy,w,h, class0_score, class1_score]
        let output = array![
            [100.0, 100.0, 20.0, 20.0, 0.9, 0.05],
            [200.0, 200.0, 20.0, 20.0, 0.1, 0.2],
        ];

        let candidates = decode_output(output.view(), 0.5);

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].class_id, 0);
        assert_eq!(candidates[0].confidence, 0.9);
    }

    #[test]
    fn parse_class_names_handles_python_dict_repr() {
        let names = parse_class_names("{0: 'deer', 1: 'person'}").unwrap();
        assert_eq!(names, vec!["deer".to_string(), "person".to_string()]);
    }

    #[test]
    fn parse_class_names_returns_none_for_unrecognized_format() {
        assert!(parse_class_names("not a dict").is_none());
    }

    #[test]
    fn candidate_to_bbox_falls_back_to_synthetic_name_when_out_of_range() {
        let transform = LetterboxTransform {
            scale: 1.0,
            pad_x: 0.0,
            pad_y: 0.0,
        };
        let candidate = Candidate {
            class_id: 5,
            confidence: 0.7,
            cx: 100.0,
            cy: 100.0,
            w: 20.0,
            h: 20.0,
        };

        let bbox = candidate_to_bbox(&candidate, &transform, &[]);

        assert_eq!(bbox.class_name, "class_5");
    }
}
