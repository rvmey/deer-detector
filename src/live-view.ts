import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { startRtspAnalysis, stopAnalysis } from "./api";
import { decodeJpegFrame, drawBoxes, drawFrame } from "./canvas-overlay";
import { DetectionLog } from "./detection-log";
import type { BoundingBox, DetectionEventPayload, PipelineStatusPayload } from "./types";

export function initLiveView(root: HTMLElement): void {
  const startBtn = root.querySelector<HTMLButtonElement>("#live-start");
  const stopBtn = root.querySelector<HTMLButtonElement>("#live-stop");
  const statusEl = root.querySelector<HTMLElement>("#live-status");
  const canvas = root.querySelector<HTMLCanvasElement>("#live-canvas");
  const logContainer = root.querySelector<HTMLElement>("#live-log");

  const ctx = canvas?.getContext("2d") ?? null;
  const log = logContainer ? new DetectionLog(logContainer) : null;

  let latestBoxes: BoundingBox[] = [];
  let unlistenDetection: (() => void) | null = null;
  let unlistenStatus: (() => void) | null = null;

  function setRunning(running: boolean): void {
    if (startBtn) startBtn.disabled = running;
    if (stopBtn) stopBtn.disabled = !running;
  }

  function teardownListeners(): void {
    unlistenDetection?.();
    unlistenStatus?.();
    unlistenDetection = null;
    unlistenStatus = null;
  }

  async function start(): Promise<void> {
    if (!ctx) return;
    setRunning(true);
    if (statusEl) statusEl.textContent = "Starting...";

    const channel = new Channel<ArrayBuffer | Uint8Array>();
    channel.onmessage = async (data) => {
      const bitmap = await decodeJpegFrame(data);
      drawFrame(ctx, bitmap);
      drawBoxes(ctx, latestBoxes);
    };

    unlistenDetection = await listen<DetectionEventPayload>("detection", (event) => {
      latestBoxes = event.payload.boxes;
      log?.add({ timestamp_ms: event.payload.timestamp_ms, boxes: event.payload.boxes });
    });
    unlistenStatus = await listen<PipelineStatusPayload>("pipeline-status", (event) => {
      if (statusEl) statusEl.textContent = event.payload.message;
      if (event.payload.state === "stopped" || event.payload.state === "error") {
        setRunning(false);
      }
    });

    try {
      await startRtspAnalysis(invoke, channel);
    } catch (e) {
      if (statusEl) statusEl.textContent = `Failed to start: ${e}`;
      setRunning(false);
      teardownListeners();
    }
  }

  async function stop(): Promise<void> {
    try {
      await stopAnalysis(invoke);
    } finally {
      setRunning(false);
      teardownListeners();
    }
  }

  startBtn?.addEventListener("click", () => void start());
  stopBtn?.addEventListener("click", () => void stop());
  setRunning(false);
}
