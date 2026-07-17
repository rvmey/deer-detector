import type { BoundingBox } from "./types";

// Preview frames streamed from the backend are always this fixed size (see
// PREVIEW_WIDTH/PREVIEW_HEIGHT in src-tauri/src/pipeline.rs).
export const PREVIEW_WIDTH = 960;
export const PREVIEW_HEIGHT = 540;

export interface CanvasScale {
  scaleX: number;
  scaleY: number;
}

export function computeScale(
  frameWidth: number,
  frameHeight: number,
  canvasWidth: number,
  canvasHeight: number,
): CanvasScale {
  return {
    scaleX: frameWidth === 0 ? 1 : canvasWidth / frameWidth,
    scaleY: frameHeight === 0 ? 1 : canvasHeight / frameHeight,
  };
}

// Pure and Vitest-testable: maps a box from preview-frame pixel space into
// the (possibly different-sized) canvas' pixel space.
export function scaleBoxToCanvas(
  box: BoundingBox,
  scale: CanvasScale,
): BoundingBox {
  return {
    ...box,
    x: box.x * scale.scaleX,
    y: box.y * scale.scaleY,
    width: box.width * scale.scaleX,
    height: box.height * scale.scaleY,
  };
}

export async function decodeJpegFrame(
  bytes: ArrayBuffer | Uint8Array,
): Promise<ImageBitmap> {
  const blob = new Blob([bytes as BlobPart], { type: "image/jpeg" });
  return createImageBitmap(blob);
}

export function drawFrame(
  ctx: CanvasRenderingContext2D,
  bitmap: ImageBitmap,
): void {
  if (ctx.canvas.width !== bitmap.width) ctx.canvas.width = bitmap.width;
  if (ctx.canvas.height !== bitmap.height) ctx.canvas.height = bitmap.height;
  ctx.drawImage(bitmap, 0, 0);
}

export function drawBoxes(
  ctx: CanvasRenderingContext2D,
  boxes: BoundingBox[],
): void {
  const scale = computeScale(
    PREVIEW_WIDTH,
    PREVIEW_HEIGHT,
    ctx.canvas.width,
    ctx.canvas.height,
  );
  ctx.strokeStyle = "#ff3020";
  ctx.lineWidth = 2;
  ctx.font = "14px sans-serif";
  ctx.textBaseline = "bottom";

  for (const box of boxes) {
    const b = scaleBoxToCanvas(box, scale);
    ctx.strokeRect(b.x, b.y, b.width, b.height);
    const label = `${b.class_name} ${(b.confidence * 100).toFixed(0)}%`;
    const labelY = Math.max(14, b.y);
    const textWidth = ctx.measureText(label).width;
    ctx.fillStyle = "#ff3020";
    ctx.fillRect(b.x, labelY - 14, textWidth + 6, 14);
    ctx.fillStyle = "#ffffff";
    ctx.fillText(label, b.x + 3, labelY);
  }
}
