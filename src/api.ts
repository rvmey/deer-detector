import type { Channel, invoke } from "@tauri-apps/api/core";
import type {
  DiscoveredOnvifCamera,
  OnvifConnectRequest,
  OnvifProfile,
  Settings,
  TestImageResult,
} from "./types";

// Each function takes the `invoke` function as its first argument so tests
// can inject a mock, the same pattern the original requestGreeting() used.

export async function getSettings(invokeFn: typeof invoke): Promise<Settings> {
  return invokeFn("get_settings");
}

export async function saveSettings(
  invokeFn: typeof invoke,
  settings: Settings,
): Promise<void> {
  return invokeFn("save_settings", { settings });
}

export async function getModelClasses(
  invokeFn: typeof invoke,
  modelPath: string,
): Promise<string[]> {
  return invokeFn("get_model_classes", { modelPath });
}

export async function startRtspAnalysis(
  invokeFn: typeof invoke,
  channel: Channel<ArrayBuffer | Uint8Array>,
): Promise<void> {
  return invokeFn("start_rtsp_analysis", { channel });
}

export async function stopAnalysis(invokeFn: typeof invoke): Promise<void> {
  return invokeFn("stop_analysis");
}

export async function runTestImage(
  invokeFn: typeof invoke,
  path: string,
): Promise<TestImageResult> {
  return invokeFn("run_test_image", { path });
}

export async function startTestVideoAnalysis(
  invokeFn: typeof invoke,
  path: string,
  channel: Channel<ArrayBuffer | Uint8Array>,
): Promise<void> {
  return invokeFn("start_test_video_analysis", { path, channel });
}

export async function discoverOnvifCameras(
  invokeFn: typeof invoke,
): Promise<DiscoveredOnvifCamera[]> {
  return invokeFn("discover_onvif_cameras");
}

export async function getOnvifProfiles(
  invokeFn: typeof invoke,
  req: OnvifConnectRequest,
): Promise<OnvifProfile[]> {
  return invokeFn("get_onvif_profiles", { req });
}

export async function getOnvifStreamUri(
  invokeFn: typeof invoke,
  req: OnvifConnectRequest,
  profileToken: string,
): Promise<string> {
  return invokeFn("get_onvif_stream_uri", { req, profileToken });
}
