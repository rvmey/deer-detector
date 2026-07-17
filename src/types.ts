// Mirrors the Rust serde structs in src-tauri/src/{config,detection,pipeline,onvif}.rs 1:1.

export interface OnvifSettings {
  host: string;
  port: number;
  username: string;
  password: string;
  profile_token: string;
}

export interface Settings {
  model_path: string | null;
  rtsp_url: string;
  confidence_threshold: number;
  iou_threshold: number;
  model_input_size: number;
  target_classes: string[];
  cooldown_seconds: number;
  trigger_command: string;
  analysis_fps: number;
  onvif: OnvifSettings;
}

export interface DiscoveredOnvifCamera {
  xaddr: string;
  scopes: string[];
  name: string | null;
}

export interface OnvifProfile {
  token: string;
  name: string;
}

export interface OnvifConnectRequest {
  host: string;
  port: number;
  username: string;
  password: string;
  xaddr: string | null;
}

export interface BoundingBox {
  class_name: string;
  confidence: number;
  x: number;
  y: number;
  width: number;
  height: number;
}

export type PipelineState =
  | "connecting"
  | "running"
  | "reconnecting"
  | "stopped"
  | "error";

export interface DetectionEventPayload {
  boxes: BoundingBox[];
  is_alerting: boolean;
  timestamp_ms: number;
}

export interface PipelineStatusPayload {
  state: PipelineState;
  message: string;
}

export interface TestImageResult {
  boxes: BoundingBox[];
  annotated_jpeg: number[];
}

export interface DetectionSummaryEntry {
  timestamp_ms: number;
  boxes: BoundingBox[];
}
