import type { BoundingBox } from "./types";

export interface LogEntry {
  timestamp_ms: number;
  boxes: BoundingBox[];
}

export const MAX_LOG_ENTRIES = 200;

// Pure and Vitest-testable: prepends `entry` and trims to `max` entries.
export function pushEntry(
  entries: LogEntry[],
  entry: LogEntry,
  max: number = MAX_LOG_ENTRIES,
): LogEntry[] {
  const next = [entry, ...entries];
  return next.length > max ? next.slice(0, max) : next;
}

export function formatLogLine(entry: LogEntry): string {
  const time = new Date(entry.timestamp_ms).toLocaleTimeString();
  const summary =
    entry.boxes
      .map((b) => `${b.class_name} (${(b.confidence * 100).toFixed(0)}%)`)
      .join(", ") || "no detections";
  return `${time} — ${summary}`;
}

export class DetectionLog {
  private entries: LogEntry[] = [];

  constructor(private readonly container: HTMLElement) {}

  add(entry: LogEntry): void {
    this.entries = pushEntry(this.entries, entry);
    this.render();
  }

  clear(): void {
    this.entries = [];
    this.render();
  }

  private render(): void {
    this.container.innerHTML = "";
    for (const entry of this.entries) {
      const row = document.createElement("div");
      row.className = "log-entry";
      row.textContent = formatLogLine(entry);
      this.container.appendChild(row);
    }
  }
}
