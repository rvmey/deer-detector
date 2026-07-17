import { describe, expect, it, vi } from "vitest";

import {
  discoverOnvifCameras,
  getModelClasses,
  getOnvifProfiles,
  getOnvifStreamUri,
  getSettings,
  runTestImage,
  saveSettings,
  startRtspAnalysis,
  startTestVideoAnalysis,
  stopAnalysis,
} from "./api";
import type { OnvifConnectRequest, Settings } from "./types";

const sampleSettings: Settings = {
  model_path: "C:/models/deer.onnx",
  rtsp_url: "rtsp://camera.local/stream",
  confidence_threshold: 0.5,
  iou_threshold: 0.45,
  model_input_size: 640,
  target_classes: ["deer"],
  cooldown_seconds: 60,
  trigger_command: "",
  analysis_fps: 5,
  onvif: {
    host: "",
    port: 80,
    username: "",
    password: "",
    profile_token: "",
  },
};

describe("api", () => {
  it("getSettings invokes get_settings with no args", async () => {
    const invokeFn = vi.fn().mockResolvedValue(sampleSettings);
    const result = await getSettings(invokeFn as never);
    expect(invokeFn).toHaveBeenCalledWith("get_settings");
    expect(result).toEqual(sampleSettings);
  });

  it("saveSettings invokes save_settings with the settings payload", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    await saveSettings(invokeFn as never, sampleSettings);
    expect(invokeFn).toHaveBeenCalledWith("save_settings", { settings: sampleSettings });
  });

  it("getModelClasses invokes get_model_classes with camelCase modelPath", async () => {
    const invokeFn = vi.fn().mockResolvedValue(["deer"]);
    const result = await getModelClasses(invokeFn as never, "C:/models/deer.onnx");
    expect(invokeFn).toHaveBeenCalledWith("get_model_classes", { modelPath: "C:/models/deer.onnx" });
    expect(result).toEqual(["deer"]);
  });

  it("startRtspAnalysis invokes start_rtsp_analysis with the channel", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const channel = {} as never;
    await startRtspAnalysis(invokeFn as never, channel);
    expect(invokeFn).toHaveBeenCalledWith("start_rtsp_analysis", { channel });
  });

  it("stopAnalysis invokes stop_analysis with no args", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    await stopAnalysis(invokeFn as never);
    expect(invokeFn).toHaveBeenCalledWith("stop_analysis");
  });

  it("runTestImage invokes run_test_image with the path", async () => {
    const invokeFn = vi.fn().mockResolvedValue({ boxes: [], annotated_jpeg: [] });
    await runTestImage(invokeFn as never, "C:/images/deer.jpg");
    expect(invokeFn).toHaveBeenCalledWith("run_test_image", { path: "C:/images/deer.jpg" });
  });

  it("startTestVideoAnalysis invokes start_test_video_analysis with path and channel", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const channel = {} as never;
    await startTestVideoAnalysis(invokeFn as never, "C:/videos/test.mp4", channel);
    expect(invokeFn).toHaveBeenCalledWith("start_test_video_analysis", {
      path: "C:/videos/test.mp4",
      channel,
    });
  });

  it("discoverOnvifCameras invokes discover_onvif_cameras with no args", async () => {
    const invokeFn = vi.fn().mockResolvedValue([]);
    const result = await discoverOnvifCameras(invokeFn as never);
    expect(invokeFn).toHaveBeenCalledWith("discover_onvif_cameras");
    expect(result).toEqual([]);
  });

  it("getOnvifProfiles invokes get_onvif_profiles with the request", async () => {
    const req: OnvifConnectRequest = {
      host: "192.168.1.50",
      port: 80,
      username: "admin",
      password: "secret",
      xaddr: null,
    };
    const invokeFn = vi.fn().mockResolvedValue([{ token: "p1", name: "Main" }]);
    const result = await getOnvifProfiles(invokeFn as never, req);
    expect(invokeFn).toHaveBeenCalledWith("get_onvif_profiles", { req });
    expect(result).toEqual([{ token: "p1", name: "Main" }]);
  });

  it("getOnvifStreamUri invokes get_onvif_stream_uri with request and profileToken", async () => {
    const req: OnvifConnectRequest = {
      host: "192.168.1.50",
      port: 80,
      username: "admin",
      password: "secret",
      xaddr: "http://192.168.1.50/onvif/device_service",
    };
    const invokeFn = vi.fn().mockResolvedValue("rtsp://192.168.1.50:554/stream1");
    const result = await getOnvifStreamUri(invokeFn as never, req, "p1");
    expect(invokeFn).toHaveBeenCalledWith("get_onvif_stream_uri", { req, profileToken: "p1" });
    expect(result).toEqual("rtsp://192.168.1.50:554/stream1");
  });
});
