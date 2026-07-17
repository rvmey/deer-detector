import { describe, expect, it } from "vitest";

import { computeScale, scaleBoxToCanvas } from "./canvas-overlay";
import type { BoundingBox } from "./types";

describe("computeScale", () => {
  it("computes independent x/y scale factors", () => {
    const scale = computeScale(960, 540, 480, 270);
    expect(scale.scaleX).toBeCloseTo(0.5);
    expect(scale.scaleY).toBeCloseTo(0.5);
  });

  it("falls back to 1 when the frame dimension is zero", () => {
    const scale = computeScale(0, 0, 480, 270);
    expect(scale.scaleX).toBe(1);
    expect(scale.scaleY).toBe(1);
  });
});

describe("scaleBoxToCanvas", () => {
  it("scales box geometry while preserving class/confidence", () => {
    const box: BoundingBox = {
      class_name: "deer",
      confidence: 0.87,
      x: 100,
      y: 50,
      width: 200,
      height: 150,
    };

    const scaled = scaleBoxToCanvas(box, { scaleX: 0.5, scaleY: 0.5 });

    expect(scaled).toEqual({
      class_name: "deer",
      confidence: 0.87,
      x: 50,
      y: 25,
      width: 100,
      height: 75,
    });
  });
});
