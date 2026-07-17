use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use image::{ImageEncoder, RgbImage};
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter};

use crate::config::Settings;
use crate::detection::{any_target_detected, BoundingBox, DetectionDebouncer};
use crate::ffmpeg::{self, FrameSourceEvent};
use crate::inference::Model;
use crate::trigger::{self, TriggerContext};

pub const PREVIEW_WIDTH: u32 = 960;
pub const PREVIEW_HEIGHT: u32 = 540;
/// Test-video safety cap: whichever limit is hit first stops processing.
const MAX_TEST_VIDEO_SECONDS: u64 = 10 * 60;

#[derive(Serialize, Clone)]
pub struct DetectionEventPayload {
    pub boxes: Vec<BoundingBox>,
    pub is_alerting: bool,
    pub timestamp_ms: u64,
}

#[derive(Serialize, Clone)]
pub struct PipelineStatusPayload {
    pub state: String,
    pub message: String,
}

#[derive(Serialize, Clone)]
pub struct TestImageResult {
    pub boxes: Vec<BoundingBox>,
    pub annotated_jpeg: Vec<u8>,
}

/// Handle to a running background analysis session (live RTSP or test
/// video); dropping/stopping it signals the background task to wind down.
pub struct SessionHandle {
    stop_flag: Arc<AtomicBool>,
}

impl SessionHandle {
    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn emit_status(app: &AppHandle, state: &str, message: &str) {
    let _ = app.emit(
        "pipeline-status",
        PipelineStatusPayload {
            state: state.to_string(),
            message: message.to_string(),
        },
    );
}

/// Draws a colored rectangle outline for each detection onto `img` in place.
pub fn draw_boxes(img: &mut RgbImage, boxes: &[BoundingBox]) {
    let (w, h) = img.dimensions();
    let color = image::Rgb([255, 32, 32]);

    for b in boxes {
        if w == 0 || h == 0 {
            continue;
        }
        let x0 = b.x.max(0.0).min((w - 1) as f32) as u32;
        let y0 = b.y.max(0.0).min((h - 1) as f32) as u32;
        let x1 = (b.x + b.width).max(0.0).min((w - 1) as f32) as u32;
        let y1 = (b.y + b.height).max(0.0).min((h - 1) as f32) as u32;

        for x in x0..=x1 {
            img.put_pixel(x, y0, color);
            img.put_pixel(x, y1, color);
        }
        for y in y0..=y1 {
            img.put_pixel(x0, y, color);
            img.put_pixel(x1, y, color);
        }
    }
}

fn encode_jpeg(img: &RgbImage) -> Result<Vec<u8>, String> {
    let mut bytes: Vec<u8> = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut bytes), 75);
    encoder
        .write_image(
            img,
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn resolved_class_names(model: &Model) -> Vec<String> {
    model.class_names()
}

/// Starts a live RTSP analysis session in the background. Returns
/// immediately with a handle the caller uses to stop it later; all progress
/// is reported via the `detection` and `pipeline-status` events plus the
/// supplied preview `Channel`.
pub fn start_rtsp_session(
    app: AppHandle,
    settings: Settings,
    preview_channel: Channel<tauri::ipc::Response>,
) -> Result<SessionHandle, String> {
    if settings.model_path.is_none() {
        return Err("No model configured. Set a model path in Settings first.".to_string());
    }
    if settings.rtsp_url.trim().is_empty() {
        return Err("No RTSP URL configured.".to_string());
    }

    let stop_flag = Arc::new(AtomicBool::new(false));
    let handle = SessionHandle {
        stop_flag: stop_flag.clone(),
    };

    tauri::async_runtime::spawn(run_rtsp_loop(app, settings, preview_channel, stop_flag));

    Ok(handle)
}

async fn run_rtsp_loop(
    app: AppHandle,
    settings: Settings,
    preview_channel: Channel<tauri::ipc::Response>,
    stop_flag: Arc<AtomicBool>,
) {
    let model_path = settings.model_path.clone().unwrap_or_default();
    let mut model = match Model::load(&model_path) {
        Ok(m) => m,
        Err(e) => {
            emit_status(&app, "error", &format!("Failed to load model: {e}"));
            return;
        }
    };
    let class_names = resolved_class_names(&model);
    let mut debouncer =
        DetectionDebouncer::new(Duration::from_secs(settings.cooldown_seconds as u64));
    let frame_size = ffmpeg::frame_size(PREVIEW_WIDTH, PREVIEW_HEIGHT);
    let mut attempt: u32 = 0;

    while !stop_flag.load(Ordering::SeqCst) {
        attempt += 1;
        emit_status(&app, "connecting", "Connecting to RTSP stream...");

        let args = ffmpeg::rtsp_args(
            &settings.rtsp_url,
            PREVIEW_WIDTH,
            PREVIEW_HEIGHT,
            settings.analysis_fps,
        );

        let mut first_frame_seen = false;
        let stop_flag_inner = stop_flag.clone();
        let app_inner = app.clone();
        let channel_inner = preview_channel.clone();

        let result =
            ffmpeg::spawn_frame_session(&app, args, frame_size, stop_flag.clone(), |event| {
                if stop_flag_inner.load(Ordering::SeqCst) {
                    return;
                }
                match event {
                    FrameSourceEvent::Frame(bytes) => {
                        if !first_frame_seen {
                            first_frame_seen = true;
                            emit_status(&app_inner, "running", "Receiving stream");
                        }
                        process_live_frame(
                            &app_inner,
                            &mut model,
                            &settings,
                            &class_names,
                            &mut debouncer,
                            &channel_inner,
                            bytes,
                        );
                    }
                    FrameSourceEvent::StatusLine(line) => tracing::debug!("ffmpeg: {line}"),
                    FrameSourceEvent::Ended => {}
                }
            })
            .await;

        if stop_flag.load(Ordering::SeqCst) {
            break;
        }

        if let Err(e) = result {
            emit_status(&app, "error", &format!("ffmpeg error: {e}"));
        }
        if first_frame_seen {
            attempt = 0; // sustained success resets backoff
        }

        let backoff = ffmpeg::backoff_duration(attempt.max(1));
        emit_status(
            &app,
            "reconnecting",
            &format!("Reconnecting in {}s...", backoff.as_secs()),
        );
        tokio::time::sleep(backoff).await;
    }

    emit_status(&app, "stopped", "Stopped");
}

#[allow(clippy::too_many_arguments)]
fn process_live_frame(
    app: &AppHandle,
    model: &mut Model,
    settings: &Settings,
    class_names: &[String],
    debouncer: &mut DetectionDebouncer,
    channel: &Channel<tauri::ipc::Response>,
    frame_bytes: Vec<u8>,
) {
    let Some(image) = RgbImage::from_raw(PREVIEW_WIDTH, PREVIEW_HEIGHT, frame_bytes) else {
        return;
    };

    let boxes = match model.infer(
        &image,
        settings.model_input_size,
        class_names,
        settings.confidence_threshold,
        settings.iou_threshold,
    ) {
        Ok(b) => b,
        Err(e) => {
            emit_status(app, "error", &format!("Inference error: {e}"));
            return;
        }
    };

    let detected = any_target_detected(
        &boxes,
        &settings.target_classes,
        settings.confidence_threshold,
    );
    let should_fire = debouncer.observe(detected, Instant::now());

    let timestamp_ms = now_ms();
    let _ = app.emit(
        "detection",
        DetectionEventPayload {
            boxes: boxes.clone(),
            is_alerting: detected,
            timestamp_ms,
        },
    );

    if should_fire {
        fire_trigger(app, settings, &boxes, timestamp_ms, "rtsp");
    }

    // Boxes are drawn client-side (see canvas-overlay.ts) using the
    // "detection" event above, so the preview frame streamed here is left
    // unannotated.
    if let Ok(jpeg) = encode_jpeg(&image) {
        let _ = channel.send(tauri::ipc::Response::new(jpeg));
    }
}

/// Formats and fires the trigger command for the highest-confidence box that
/// clears the confidence threshold. Shared by live RTSP mode and both test
/// modes, so testing against a file exercises the exact same trigger path a
/// real detection would.
fn fire_trigger(
    app: &AppHandle,
    settings: &Settings,
    boxes: &[BoundingBox],
    timestamp_ms: u64,
    source: &str,
) {
    if let Some(top) = boxes
        .iter()
        .filter(|b| b.confidence >= settings.confidence_threshold)
        .max_by(|a, b| {
            a.confidence
                .partial_cmp(&b.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    {
        let command = trigger::format_command(
            &settings.trigger_command,
            &TriggerContext {
                class: &top.class_name,
                confidence: top.confidence,
                timestamp_ms,
                source,
            },
        );
        if let Err(e) = trigger::execute(&command) {
            emit_status(app, "error", &format!("Trigger command failed: {e}"));
        }
    }
}

/// Runs a single-shot detection pass over a static test image, firing the
/// trigger command immediately if a target class is detected (no cooldown
/// needed for a single shot).
pub fn run_test_image(
    app: &AppHandle,
    settings: &Settings,
    path: &str,
) -> Result<TestImageResult, String> {
    let model_path = settings
        .model_path
        .as_ref()
        .ok_or("No model configured. Set a model path in Settings first.")?;

    let mut model = Model::load(model_path)?;
    let class_names = resolved_class_names(&model);

    let dynamic_image = image::open(path).map_err(|e| e.to_string())?;
    let mut rgb = dynamic_image.to_rgb8();

    let boxes = model.infer(
        &rgb,
        settings.model_input_size,
        &class_names,
        settings.confidence_threshold,
        settings.iou_threshold,
    )?;

    if any_target_detected(
        &boxes,
        &settings.target_classes,
        settings.confidence_threshold,
    ) {
        fire_trigger(app, settings, &boxes, now_ms(), "test-image");
    }

    draw_boxes(&mut rgb, &boxes);
    let annotated_jpeg = encode_jpeg(&rgb)?;

    Ok(TestImageResult {
        boxes,
        annotated_jpeg,
    })
}

/// Starts a `.mp4` test-video analysis session in the background, following
/// the same start-now/stop-later shape as [`start_rtsp_session`] (and
/// sharing the same [`SessionHandle`]/stop mechanism) so a run can be
/// interrupted mid-file instead of always running to completion.
pub fn start_test_video_session(
    app: AppHandle,
    settings: Settings,
    path: String,
    preview_channel: Channel<tauri::ipc::Response>,
) -> Result<SessionHandle, String> {
    if settings.model_path.is_none() {
        return Err("No model configured. Set a model path in Settings first.".to_string());
    }

    let stop_flag = Arc::new(AtomicBool::new(false));
    let handle = SessionHandle {
        stop_flag: stop_flag.clone(),
    };

    tauri::async_runtime::spawn(run_test_video_task(
        app,
        settings,
        path,
        preview_channel,
        stop_flag,
    ));

    Ok(handle)
}

/// Runs detection over a `.mp4` test file, streaming annotated preview
/// frames through `preview_channel` as they're processed, and emitting a
/// `"detection"` event per analyzed frame the UI accumulates into a results
/// list live (see `test-view.ts`) rather than waiting for a final return
/// value. Reported timestamps are the frame's position *within the video*
/// (e.g. "12.3s"), not wall-clock time. Fires the trigger command exactly as
/// live RTSP mode would (same debounce/cooldown logic, gated by real
/// wall-clock time regardless of how fast the file is processed), so testing
/// against a file exercises the real trigger path. Capped at
/// [`MAX_TEST_VIDEO_SECONDS`] worth of analyzed frames, or stopped early via
/// `stop_flag`.
async fn run_test_video_task(
    app: AppHandle,
    settings: Settings,
    path: String,
    preview_channel: Channel<tauri::ipc::Response>,
    stop_flag: Arc<AtomicBool>,
) {
    let model_path = settings.model_path.clone().unwrap_or_default();
    let mut model = match Model::load(&model_path) {
        Ok(m) => m,
        Err(e) => {
            emit_status(&app, "error", &format!("Failed to load model: {e}"));
            return;
        }
    };
    let class_names = resolved_class_names(&model);
    let mut debouncer =
        DetectionDebouncer::new(Duration::from_secs(settings.cooldown_seconds as u64));
    let frame_size = ffmpeg::frame_size(PREVIEW_WIDTH, PREVIEW_HEIGHT);
    let max_frames = MAX_TEST_VIDEO_SECONDS * settings.analysis_fps.max(1) as u64;

    let args = ffmpeg::file_args(&path, PREVIEW_WIDTH, PREVIEW_HEIGHT, settings.analysis_fps);

    emit_status(&app, "running", "Analyzing test video...");

    let mut frame_count: u64 = 0;
    let fps = settings.analysis_fps.max(1) as u64;

    let result = ffmpeg::spawn_frame_session(&app, args, frame_size, stop_flag.clone(), |event| {
        if frame_count >= max_frames {
            return;
        }
        if let FrameSourceEvent::Frame(bytes) = event {
            // Position within the video, not wall-clock time - this is what
            // the frontend displays as "12.3s" in the results list.
            let video_time_ms = (frame_count * 1000) / fps;
            frame_count += 1;
            process_test_video_frame(
                &app,
                &mut model,
                &settings,
                &class_names,
                &mut debouncer,
                &preview_channel,
                bytes,
                video_time_ms,
            );
        }
    })
    .await;

    if stop_flag.load(Ordering::SeqCst) {
        emit_status(&app, "stopped", "Test video analysis stopped");
    } else if let Err(e) = result {
        emit_status(&app, "error", &format!("ffmpeg error: {e}"));
    } else {
        emit_status(&app, "stopped", "Test video analysis complete");
    }
}

#[allow(clippy::too_many_arguments)]
fn process_test_video_frame(
    app: &AppHandle,
    model: &mut Model,
    settings: &Settings,
    class_names: &[String],
    debouncer: &mut DetectionDebouncer,
    channel: &Channel<tauri::ipc::Response>,
    frame_bytes: Vec<u8>,
    video_time_ms: u64,
) {
    let Some(image) = RgbImage::from_raw(PREVIEW_WIDTH, PREVIEW_HEIGHT, frame_bytes) else {
        return;
    };

    let Ok(boxes) = model.infer(
        &image,
        settings.model_input_size,
        class_names,
        settings.confidence_threshold,
        settings.iou_threshold,
    ) else {
        return;
    };

    let detected = any_target_detected(
        &boxes,
        &settings.target_classes,
        settings.confidence_threshold,
    );
    // Debounce timing still uses wall-clock time: it's gating how fast the
    // trigger command can re-fire in real time, same as live RTSP mode,
    // regardless of the video's own (possibly much faster-than-realtime)
    // processing rate.
    let should_fire = debouncer.observe(detected, Instant::now());
    let timestamp_ms = video_time_ms;

    // The frontend accumulates its own results list from this event (see
    // test-view.ts) rather than from a final return value, the same way
    // live RTSP mode already works.
    let _ = app.emit(
        "detection",
        DetectionEventPayload {
            boxes: boxes.clone(),
            is_alerting: detected,
            timestamp_ms,
        },
    );

    if should_fire {
        fire_trigger(app, settings, &boxes, timestamp_ms, "test-video");
    }

    // Boxes are drawn client-side (see canvas-overlay.ts) from the event
    // above, so the streamed preview frame is left unannotated.
    if let Ok(jpeg) = encode_jpeg(&image) {
        let _ = channel.send(tauri::ipc::Response::new(jpeg));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detection::BoundingBox;

    #[test]
    fn draw_boxes_does_not_panic_on_out_of_bounds_box() {
        let mut img = RgbImage::from_pixel(100, 100, image::Rgb([0, 0, 0]));
        let boxes = vec![BoundingBox {
            class_name: "deer".to_string(),
            confidence: 0.9,
            x: -50.0,
            y: -50.0,
            width: 1000.0,
            height: 1000.0,
        }];

        draw_boxes(&mut img, &boxes);
        // No panic is the assertion; spot-check a pixel inside the clamped box.
        assert_eq!(img.get_pixel(0, 0), &image::Rgb([255, 32, 32]));
    }

    #[test]
    fn encode_jpeg_produces_nonempty_bytes() {
        let img = RgbImage::from_pixel(16, 16, image::Rgb([1, 2, 3]));
        let bytes = encode_jpeg(&img).unwrap();
        assert!(!bytes.is_empty());
    }
}
