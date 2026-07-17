use serde::Serialize;
use std::time::{Duration, Instant};

/// A raw model output candidate, in model-input pixel space (e.g. 640x640),
/// before non-max suppression and before mapping back to preview space.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub class_id: usize,
    pub confidence: f32,
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
}

/// A finalized detection box in preview-frame pixel space (top-left origin),
/// ready to serialize to the frontend.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct BoundingBox {
    pub class_name: String,
    pub confidence: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

fn corners(c: &Candidate) -> (f32, f32, f32, f32) {
    (
        c.cx - c.w / 2.0,
        c.cy - c.h / 2.0,
        c.cx + c.w / 2.0,
        c.cy + c.h / 2.0,
    )
}

fn iou(a: &Candidate, b: &Candidate) -> f32 {
    let (ax1, ay1, ax2, ay2) = corners(a);
    let (bx1, by1, bx2, by2) = corners(b);

    let ix1 = ax1.max(bx1);
    let iy1 = ay1.max(by1);
    let ix2 = ax2.min(bx2);
    let iy2 = ay2.min(by2);

    let intersection = (ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0);
    let area_a = (ax2 - ax1).max(0.0) * (ay2 - ay1).max(0.0);
    let area_b = (bx2 - bx1).max(0.0) * (by2 - by1).max(0.0);
    let union = area_a + area_b - intersection;

    if union <= 0.0 {
        0.0
    } else {
        intersection / union
    }
}

/// Greedy per-class non-max suppression: highest-confidence boxes are kept,
/// and any lower-confidence box of the *same class* that overlaps a kept box
/// past `iou_threshold` is discarded. Boxes of different classes never
/// suppress each other.
pub fn non_max_suppression(mut candidates: Vec<Candidate>, iou_threshold: f32) -> Vec<Candidate> {
    candidates.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut kept: Vec<Candidate> = Vec::new();
    'candidates: for candidate in candidates {
        for existing in &kept {
            if existing.class_id == candidate.class_id && iou(existing, &candidate) > iou_threshold
            {
                continue 'candidates;
            }
        }
        kept.push(candidate);
    }
    kept
}

/// A configured target-class list of `[]` means "alert on any detected
/// class" (the common case for a single-class deer model); a non-empty list
/// restricts alerting to those class names (case-insensitive).
pub fn is_target_class(class_name: &str, target_classes: &[String]) -> bool {
    target_classes.is_empty()
        || target_classes
            .iter()
            .any(|target| target.eq_ignore_ascii_case(class_name))
}

pub fn any_target_detected(
    boxes: &[BoundingBox],
    target_classes: &[String],
    confidence_threshold: f32,
) -> bool {
    boxes.iter().any(|b| {
        b.confidence >= confidence_threshold && is_target_class(&b.class_name, target_classes)
    })
}

/// Tracks whether a trigger should fire: it fires once on the rising edge of
/// a detection, then is suppressed until `cooldown` worth of *continuous*
/// non-detection has elapsed (a detection flicker resets the non-detection
/// clock, so brief gaps don't count toward re-arming).
pub struct DetectionDebouncer {
    cooldown: Duration,
    alerting: bool,
    clear_since: Option<Instant>,
}

impl DetectionDebouncer {
    pub fn new(cooldown: Duration) -> Self {
        Self {
            cooldown,
            alerting: false,
            clear_since: None,
        }
    }

    /// Feed the current frame's detection state. Returns `true` exactly when
    /// the trigger command should fire for this call.
    pub fn observe(&mut self, detected: bool, now: Instant) -> bool {
        if detected {
            self.clear_since = None;
            if !self.alerting {
                self.alerting = true;
                return true;
            }
            false
        } else {
            let clear_start = *self.clear_since.get_or_insert(now);
            if self.alerting && now.duration_since(clear_start) >= self.cooldown {
                self.alerting = false;
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(class_id: usize, confidence: f32, cx: f32, cy: f32, w: f32, h: f32) -> Candidate {
        Candidate {
            class_id,
            confidence,
            cx,
            cy,
            w,
            h,
        }
    }

    #[test]
    fn nms_suppresses_overlapping_same_class_boxes() {
        let candidates = vec![
            candidate(0, 0.9, 100.0, 100.0, 50.0, 50.0),
            candidate(0, 0.8, 105.0, 105.0, 50.0, 50.0), // heavily overlaps the above
        ];

        let kept = non_max_suppression(candidates, 0.45);

        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].confidence, 0.9);
    }

    #[test]
    fn nms_keeps_non_overlapping_boxes() {
        let candidates = vec![
            candidate(0, 0.9, 100.0, 100.0, 50.0, 50.0),
            candidate(0, 0.8, 500.0, 500.0, 50.0, 50.0),
        ];

        let kept = non_max_suppression(candidates, 0.45);

        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn nms_does_not_suppress_across_classes() {
        let candidates = vec![
            candidate(0, 0.9, 100.0, 100.0, 50.0, 50.0),
            candidate(1, 0.8, 105.0, 105.0, 50.0, 50.0), // overlaps but different class
        ];

        let kept = non_max_suppression(candidates, 0.45);

        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn empty_target_classes_matches_any_class() {
        assert!(is_target_class("deer", &[]));
        assert!(is_target_class("anything", &[]));
    }

    #[test]
    fn non_empty_target_classes_is_case_insensitive() {
        let targets = vec!["Deer".to_string()];
        assert!(is_target_class("deer", &targets));
        assert!(!is_target_class("person", &targets));
    }

    fn make_box(class_name: &str, confidence: f32) -> BoundingBox {
        BoundingBox {
            class_name: class_name.to_string(),
            confidence,
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        }
    }

    #[test]
    fn any_target_detected_respects_threshold_and_targets() {
        let boxes = vec![make_box("deer", 0.3), make_box("person", 0.9)];
        assert!(!any_target_detected(&boxes, &["deer".to_string()], 0.5));

        let boxes = vec![make_box("deer", 0.6)];
        assert!(any_target_detected(&boxes, &["deer".to_string()], 0.5));
    }

    #[test]
    fn debouncer_fires_once_then_suppresses_while_alerting() {
        let mut debouncer = DetectionDebouncer::new(Duration::from_secs(60));
        let t0 = Instant::now();

        assert!(debouncer.observe(true, t0));
        assert!(!debouncer.observe(true, t0 + Duration::from_secs(1)));
        assert!(!debouncer.observe(true, t0 + Duration::from_secs(5)));
    }

    #[test]
    fn debouncer_rearms_after_continuous_cooldown_of_non_detection() {
        let mut debouncer = DetectionDebouncer::new(Duration::from_secs(60));
        let t0 = Instant::now();

        assert!(debouncer.observe(true, t0));
        assert!(!debouncer.observe(false, t0 + Duration::from_secs(10)));
        // Not yet re-armed: only 10s of non-detection so far.
        assert!(!debouncer.observe(true, t0 + Duration::from_secs(15)));
        // Restart the clear streak from here.
        assert!(!debouncer.observe(false, t0 + Duration::from_secs(16)));
        assert!(!debouncer.observe(false, t0 + Duration::from_secs(76))); // 60s continuous clear
        assert!(debouncer.observe(true, t0 + Duration::from_secs(80)));
    }

    #[test]
    fn debouncer_flicker_resets_the_non_detection_clock() {
        let mut debouncer = DetectionDebouncer::new(Duration::from_secs(30));
        let t0 = Instant::now();

        assert!(debouncer.observe(true, t0));
        assert!(!debouncer.observe(false, t0 + Duration::from_secs(20)));
        // Flicker back to detected before the 30s clear window completes.
        assert!(!debouncer.observe(true, t0 + Duration::from_secs(25)));
        // Clear streak had to restart, so 20s later still isn't enough.
        assert!(!debouncer.observe(false, t0 + Duration::from_secs(45)));
        assert!(!debouncer.observe(true, t0 + Duration::from_secs(50)));
    }
}
