use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tauri::AppHandle;
use tauri_plugin_shell::process::CommandEvent;
use tauri_plugin_shell::ShellExt;

/// Builds the ffmpeg argument list for reading an RTSP stream and emitting
/// fixed-size rgb24 rawvideo frames on stdout at a capped analysis fps, with
/// the source letterboxed into `preview_width`x`preview_height` so every
/// frame is exactly `preview_width * preview_height * 3` bytes.
pub fn rtsp_args(url: &str, preview_width: u32, preview_height: u32, fps: u32) -> Vec<String> {
    vec![
        "-rtsp_transport".into(),
        "tcp".into(),
        "-i".into(),
        url.into(),
        "-an".into(),
        "-fflags".into(),
        "nobuffer".into(),
        "-flags".into(),
        "low_delay".into(),
        "-vf".into(),
        letterbox_filter(preview_width, preview_height, fps),
        "-pix_fmt".into(),
        "rgb24".into(),
        "-f".into(),
        "rawvideo".into(),
        "-".into(),
    ]
}

/// Same output framing as [`rtsp_args`], but for decoding a local `.mp4` test
/// file as fast as possible instead of a live RTSP source.
pub fn file_args(path: &str, preview_width: u32, preview_height: u32, fps: u32) -> Vec<String> {
    vec![
        "-i".into(),
        path.into(),
        "-an".into(),
        "-vf".into(),
        letterbox_filter(preview_width, preview_height, fps),
        "-pix_fmt".into(),
        "rgb24".into(),
        "-f".into(),
        "rawvideo".into(),
        "-".into(),
    ]
}

fn letterbox_filter(width: u32, height: u32, fps: u32) -> String {
    format!(
        "fps={fps},scale={width}:{height}:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black"
    )
}

pub fn frame_size(width: u32, height: u32) -> usize {
    (width as usize) * (height as usize) * 3
}

/// Accumulates arbitrarily-sized byte chunks (as delivered by the sidecar's
/// raw stdout reader) into fixed-size rawvideo frames. ffmpeg's stdout is not
/// naturally frame-aligned per read, so this must buffer and slice.
pub struct FrameAccumulator {
    buffer: Vec<u8>,
    frame_size: usize,
}

impl FrameAccumulator {
    pub fn new(frame_size: usize) -> Self {
        Self {
            buffer: Vec::new(),
            frame_size,
        }
    }

    /// Push a chunk of stdout bytes, returning zero or more complete frames
    /// drained from the front of the accumulated buffer. Any leftover partial
    /// frame is retained for the next call.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Vec<u8>> {
        self.buffer.extend_from_slice(chunk);

        let mut frames = Vec::new();
        while self.buffer.len() >= self.frame_size {
            let frame = self.buffer.drain(..self.frame_size).collect();
            frames.push(frame);
        }
        frames
    }
}

/// Exponential backoff for RTSP reconnect attempts: 2s, 4s, 8s, 16s, capped
/// at 30s, retried indefinitely until the caller stops the session.
pub fn backoff_duration(attempt: u32) -> Duration {
    let attempt = attempt.clamp(1, 62);
    let secs = 2u64.saturating_mul(1u64 << (attempt - 1));
    Duration::from_secs(secs.min(30))
}

/// Frame-source events surfaced to the pipeline layer while an ffmpeg sidecar
/// session is running.
pub enum FrameSourceEvent {
    Frame(Vec<u8>),
    StatusLine(String),
    Ended,
}

/// Spawns the ffmpeg sidecar with the given arguments and forwards decoded
/// frames (and stderr status lines) to `on_event` until the process ends or
/// `stop_flag` is set.
///
/// `set_raw_out(true)` is load-bearing: tauri-plugin-shell's default stdout
/// reader splits on newlines, which silently corrupts binary rawvideo data.
/// Raw mode forwards whatever bytes are available per read with no
/// line-splitting.
///
/// `stop_flag` is polled (rather than relying solely on the caller breaking
/// out of its own loop) because `rx.recv().await` blocks until ffmpeg
/// produces more output; for a live RTSP stream or a still-decoding video
/// file, that can be indefinite, so without an active check here the child
/// process — and this whole future — would keep running long after the
/// caller asked to stop.
pub async fn spawn_frame_session<F>(
    app: &AppHandle,
    args: Vec<String>,
    frame_size: usize,
    stop_flag: Arc<AtomicBool>,
    mut on_event: F,
) -> Result<(), String>
where
    F: FnMut(FrameSourceEvent),
{
    let (mut rx, child) = app
        .shell()
        .sidecar("ffmpeg")
        .map_err(|e| e.to_string())?
        .args(args)
        .set_raw_out(true)
        .spawn()
        .map_err(|e| e.to_string())?;

    let mut accumulator = FrameAccumulator::new(frame_size);

    loop {
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }
        let event = tokio::select! {
            event = rx.recv() => event,
            _ = tokio::time::sleep(Duration::from_millis(150)) => continue,
        };
        match event {
            Some(CommandEvent::Stdout(bytes)) => {
                for frame in accumulator.push(&bytes) {
                    on_event(FrameSourceEvent::Frame(frame));
                }
            }
            Some(CommandEvent::Stderr(bytes)) => {
                on_event(FrameSourceEvent::StatusLine(
                    String::from_utf8_lossy(&bytes).into_owned(),
                ));
            }
            Some(CommandEvent::Terminated(_)) | Some(CommandEvent::Error(_)) => {
                on_event(FrameSourceEvent::Ended);
                break;
            }
            Some(_) => {}
            None => break,
        }
    }

    let _ = child.kill();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_size_is_width_times_height_times_three() {
        assert_eq!(frame_size(960, 540), 960 * 540 * 3);
    }

    #[test]
    fn accumulator_drains_frames_split_across_arbitrary_chunk_boundaries() {
        let mut acc = FrameAccumulator::new(4);

        // First chunk: not even one full frame yet.
        assert_eq!(acc.push(&[1, 2]).len(), 0);
        // Completes frame 1 ([1,2,3,4]) and leaves byte 5 buffered.
        assert_eq!(acc.push(&[3, 4, 5]).len(), 1);
        // Buffer is now [5,6,7,8,9,10]: drains frame 2 ([5,6,7,8]), leaves [9,10].
        assert_eq!(acc.push(&[6, 7, 8, 9, 10]).len(), 1);
    }

    #[test]
    fn accumulator_preserves_byte_order_and_leftover() {
        let mut acc = FrameAccumulator::new(3);

        let frames = acc.push(&[1, 2, 3, 4, 5, 6, 7]);

        assert_eq!(frames, vec![vec![1, 2, 3], vec![4, 5, 6]]);

        let more = acc.push(&[8, 9]);
        assert_eq!(more, vec![vec![7, 8, 9]]);
    }

    #[test]
    fn rtsp_args_produces_fixed_size_rawvideo_output_settings() {
        let args = rtsp_args("rtsp://camera.local/stream", 960, 540, 5);

        assert!(args.contains(&"-rtsp_transport".to_string()));
        assert!(args.contains(&"rtsp://camera.local/stream".to_string()));
        assert!(args.iter().any(|a| a.contains("scale=960:540")));
        assert!(args.contains(&"rgb24".to_string()));
        assert!(args.contains(&"rawvideo".to_string()));
    }

    #[test]
    fn file_args_omits_rtsp_specific_flags() {
        let args = file_args("C:/videos/test.mp4", 960, 540, 5);

        assert!(!args.contains(&"-rtsp_transport".to_string()));
        assert!(args.contains(&"C:/videos/test.mp4".to_string()));
    }

    #[test]
    fn backoff_grows_and_caps_at_thirty_seconds() {
        assert_eq!(backoff_duration(1), Duration::from_secs(2));
        assert_eq!(backoff_duration(2), Duration::from_secs(4));
        assert_eq!(backoff_duration(3), Duration::from_secs(8));
        assert_eq!(backoff_duration(4), Duration::from_secs(16));
        assert_eq!(backoff_duration(5), Duration::from_secs(30));
        assert_eq!(backoff_duration(20), Duration::from_secs(30));
    }
}
