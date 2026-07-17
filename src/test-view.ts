import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { open } from "@tauri-apps/plugin-dialog";

import { runTestImage, startTestVideoAnalysis, stopAnalysis } from "./api";
import { decodeJpegFrame, drawBoxes, drawFrame } from "./canvas-overlay";
import type {
  BoundingBox,
  DetectionEventPayload,
  DetectionSummaryEntry,
  PipelineStatusPayload,
} from "./types";

const VIDEO_EXTENSIONS = [".mp4"];

function isVideoPath(path: string): boolean {
  const lower = path.toLowerCase();
  return VIDEO_EXTENSIONS.some((ext) => lower.endsWith(ext));
}

export function initTestView(root: HTMLElement): void {
  const pickBtn = root.querySelector<HTMLButtonElement>("#test-pick-file");
  const stopBtn = root.querySelector<HTMLButtonElement>("#test-stop");
  const dropZone = root.querySelector<HTMLElement>("#test-drop-zone");
  const canvas = root.querySelector<HTMLCanvasElement>("#test-canvas");
  const statusEl = root.querySelector<HTMLElement>("#test-status");
  const resultsEl = root.querySelector<HTMLElement>("#test-results");

  const ctx = canvas?.getContext("2d") ?? null;
  let latestBoxes: BoundingBox[] = [];
  let videoRunning = false;
  let unlistenDetection: (() => void) | null = null;
  let unlistenStatus: (() => void) | null = null;

  function setVideoRunning(running: boolean): void {
    videoRunning = running;
    if (pickBtn) pickBtn.disabled = running;
    if (stopBtn) stopBtn.disabled = !running;
  }

  function teardownListeners(): void {
    unlistenDetection?.();
    unlistenStatus?.();
    unlistenDetection = null;
    unlistenStatus = null;
  }

  function renderSummary(entries: DetectionSummaryEntry[]): void {
    if (!resultsEl) return;
    resultsEl.innerHTML = "";
    if (entries.length === 0) {
      resultsEl.textContent = "No detections found.";
      return;
    }
    for (const entry of entries) {
      const row = document.createElement("div");
      const seconds = (entry.timestamp_ms / 1000).toFixed(1);
      const names = entry.boxes.map((b) => b.class_name).join(", ");
      row.textContent = `${seconds}s — ${names}`;
      resultsEl.appendChild(row);
    }
  }

  async function processImage(path: string): Promise<void> {
    if (statusEl) statusEl.textContent = "Analyzing image...";
    if (resultsEl) resultsEl.innerHTML = "";
    try {
      const result = await runTestImage(invoke, path);
      if (ctx) {
        const bitmap = await decodeJpegFrame(new Uint8Array(result.annotated_jpeg));
        drawFrame(ctx, bitmap);
      }
      if (statusEl) {
        statusEl.textContent = result.boxes.length
          ? `Detected: ${result.boxes.map((b) => b.class_name).join(", ")}`
          : "No detections.";
      }
    } catch (e) {
      if (statusEl) statusEl.textContent = `Failed to analyze image: ${e}`;
    }
  }

  async function processVideo(path: string): Promise<void> {
    if (statusEl) statusEl.textContent = "Analyzing video...";
    if (resultsEl) resultsEl.innerHTML = "";
    latestBoxes = [];

    const channel = new Channel<ArrayBuffer | Uint8Array>();
    channel.onmessage = async (data) => {
      if (!ctx) return;
      const bitmap = await decodeJpegFrame(data);
      drawFrame(ctx, bitmap);
      drawBoxes(ctx, latestBoxes);
    };

    // Build the results list live as frames are analyzed, the same way
    // live-view.ts does, rather than waiting for a final return value —
    // analysis now runs as a stoppable background session (see stopBtn
    // below), so there's no single call that resolves with a full summary.
    const liveEntries: DetectionSummaryEntry[] = [];
    unlistenDetection = await listen<DetectionEventPayload>("detection", (event) => {
      latestBoxes = event.payload.boxes;
      if (event.payload.is_alerting) {
        liveEntries.push({ timestamp_ms: event.payload.timestamp_ms, boxes: event.payload.boxes });
        renderSummary(liveEntries);
      }
    });
    unlistenStatus = await listen<PipelineStatusPayload>("pipeline-status", (event) => {
      if (statusEl) statusEl.textContent = event.payload.message;
      if (event.payload.state === "stopped" || event.payload.state === "error") {
        setVideoRunning(false);
        teardownListeners();
      }
    });

    setVideoRunning(true);
    try {
      await startTestVideoAnalysis(invoke, path, channel);
    } catch (e) {
      if (statusEl) statusEl.textContent = `Failed to analyze video: ${e}`;
      setVideoRunning(false);
      teardownListeners();
    }
  }

  async function stopVideo(): Promise<void> {
    try {
      await stopAnalysis(invoke);
    } finally {
      setVideoRunning(false);
      teardownListeners();
    }
  }

  async function processPath(path: string): Promise<void> {
    if (videoRunning) return;
    if (isVideoPath(path)) {
      await processVideo(path);
    } else {
      await processImage(path);
    }
  }

  pickBtn?.addEventListener("click", async () => {
    const path = await open({
      multiple: false,
      filters: [{ name: "Image or Video", extensions: ["jpg", "jpeg", "png", "mp4"] }],
    });
    if (typeof path === "string") {
      await processPath(path);
    }
  });

  stopBtn?.addEventListener("click", () => void stopVideo());

  dropZone?.addEventListener("dragover", (e) => e.preventDefault());

  void getCurrentWebviewWindow().onDragDropEvent((event) => {
    if (event.payload.type === "drop" && event.payload.paths.length > 0) {
      void processPath(event.payload.paths[0]);
    }
  });

  setVideoRunning(false);
}
