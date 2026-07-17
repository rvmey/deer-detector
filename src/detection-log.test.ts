import { describe, expect, it } from "vitest";

import { formatLogLine, pushEntry } from "./detection-log";
import type { LogEntry } from "./detection-log";

function makeEntry(timestamp_ms: number): LogEntry {
  return { timestamp_ms, boxes: [{ class_name: "deer", confidence: 0.9, x: 0, y: 0, width: 1, height: 1 }] };
}

describe("pushEntry", () => {
  it("prepends the new entry", () => {
    const entries = pushEntry([makeEntry(1)], makeEntry(2));
    expect(entries.map((e) => e.timestamp_ms)).toEqual([2, 1]);
  });

  it("trims to the max size", () => {
    const existing = [makeEntry(1), makeEntry(2), makeEntry(3)];
    const entries = pushEntry(existing, makeEntry(4), 3);
    expect(entries).toHaveLength(3);
    expect(entries.map((e) => e.timestamp_ms)).toEqual([4, 1, 2]);
  });
});

describe("formatLogLine", () => {
  it("summarizes detected classes and confidence", () => {
    const line = formatLogLine(makeEntry(0));
    expect(line).toContain("deer (90%)");
  });

  it("reports no detections for an empty box list", () => {
    const line = formatLogLine({ timestamp_ms: 0, boxes: [] });
    expect(line).toContain("no detections");
  });
});
