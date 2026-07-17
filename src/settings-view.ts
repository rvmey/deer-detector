import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

import {
  discoverOnvifCameras,
  getModelClasses,
  getOnvifProfiles,
  getOnvifStreamUri,
  getSettings,
  saveSettings,
} from "./api";
import type { OnvifConnectRequest, Settings } from "./types";

export function initSettingsView(root: HTMLElement): void {
  const modelPathInput = root.querySelector<HTMLInputElement>("#model-path");
  const browseModelBtn = root.querySelector<HTMLButtonElement>("#browse-model");
  const rtspUrlInput = root.querySelector<HTMLInputElement>("#rtsp-url");
  const confidenceInput = root.querySelector<HTMLInputElement>("#confidence-threshold");
  const iouInput = root.querySelector<HTMLInputElement>("#iou-threshold");
  const inputSizeInput = root.querySelector<HTMLInputElement>("#model-input-size");
  const cooldownInput = root.querySelector<HTMLInputElement>("#cooldown-seconds");
  const fpsInput = root.querySelector<HTMLInputElement>("#analysis-fps");
  const commandInput = root.querySelector<HTMLInputElement>("#trigger-command");
  const targetClassesSelect = root.querySelector<HTMLSelectElement>("#target-classes");
  const saveBtn = root.querySelector<HTMLButtonElement>("#save-settings");
  const statusEl = root.querySelector<HTMLElement>("#settings-status");

  const onvifScanBtn = root.querySelector<HTMLButtonElement>("#onvif-scan");
  const onvifScanStatusEl = root.querySelector<HTMLElement>("#onvif-scan-status");
  const onvifDiscoveredSelect = root.querySelector<HTMLSelectElement>("#onvif-discovered");
  const onvifHostInput = root.querySelector<HTMLInputElement>("#onvif-host");
  const onvifPortInput = root.querySelector<HTMLInputElement>("#onvif-port");
  const onvifUsernameInput = root.querySelector<HTMLInputElement>("#onvif-username");
  const onvifPasswordInput = root.querySelector<HTMLInputElement>("#onvif-password");
  const onvifConnectBtn = root.querySelector<HTMLButtonElement>("#onvif-connect");
  const onvifProfilesSelect = root.querySelector<HTMLSelectElement>("#onvif-profiles");
  const onvifUseStreamBtn = root.querySelector<HTMLButtonElement>("#onvif-use-stream");
  const onvifStatusEl = root.querySelector<HTMLElement>("#onvif-status");

  // XAddr of the currently selected discovered camera, if any. Threaded
  // through to get_onvif_profiles/get_onvif_stream_uri instead of the
  // manual_xaddr() guess, since some devices report a stale/internal IP in
  // GetCapabilities responses but still respond correctly on the XAddr they
  // advertised via WS-Discovery.
  let selectedDiscoveredXaddr: string | null = null;
  let onvifProfileToken = "";

  function onvifRequest(): OnvifConnectRequest {
    return {
      host: onvifHostInput?.value.trim() ?? "",
      port: Number(onvifPortInput?.value ?? 80),
      username: onvifUsernameInput?.value ?? "",
      password: onvifPasswordInput?.value ?? "",
      xaddr: selectedDiscoveredXaddr,
    };
  }

  async function populateClasses(modelPath: string, selected: string[]): Promise<void> {
    if (!targetClassesSelect) return;
    targetClassesSelect.innerHTML = "";
    if (!modelPath) return;
    try {
      const classes = await getModelClasses(invoke, modelPath);
      for (const name of classes) {
        const option = document.createElement("option");
        option.value = name;
        option.textContent = name;
        option.selected = selected.includes(name);
        targetClassesSelect.appendChild(option);
      }
    } catch (e) {
      if (statusEl) statusEl.textContent = `Failed to read model classes: ${e}`;
    }
  }

  async function load(): Promise<void> {
    const settings = await getSettings(invoke);
    if (modelPathInput) modelPathInput.value = settings.model_path ?? "";
    if (rtspUrlInput) rtspUrlInput.value = settings.rtsp_url;
    if (confidenceInput) confidenceInput.value = String(settings.confidence_threshold);
    if (iouInput) iouInput.value = String(settings.iou_threshold);
    if (inputSizeInput) inputSizeInput.value = String(settings.model_input_size);
    if (cooldownInput) cooldownInput.value = String(settings.cooldown_seconds);
    if (fpsInput) fpsInput.value = String(settings.analysis_fps);
    if (commandInput) commandInput.value = settings.trigger_command;
    if (onvifHostInput) onvifHostInput.value = settings.onvif.host;
    if (onvifPortInput) onvifPortInput.value = String(settings.onvif.port || 80);
    if (onvifUsernameInput) onvifUsernameInput.value = settings.onvif.username;
    if (onvifPasswordInput) onvifPasswordInput.value = settings.onvif.password;
    onvifProfileToken = settings.onvif.profile_token;
    await populateClasses(settings.model_path ?? "", settings.target_classes);
  }

  browseModelBtn?.addEventListener("click", async () => {
    const path = await open({
      multiple: false,
      filters: [{ name: "ONNX Model", extensions: ["onnx"] }],
    });
    if (typeof path === "string" && modelPathInput) {
      modelPathInput.value = path;
      await populateClasses(path, []);
    }
  });

  saveBtn?.addEventListener("click", async () => {
    const settings: Settings = {
      model_path: modelPathInput?.value.trim() || null,
      rtsp_url: rtspUrlInput?.value ?? "",
      confidence_threshold: Number(confidenceInput?.value ?? 0.5),
      iou_threshold: Number(iouInput?.value ?? 0.45),
      model_input_size: Number(inputSizeInput?.value ?? 640),
      target_classes: targetClassesSelect
        ? Array.from(targetClassesSelect.selectedOptions).map((o) => o.value)
        : [],
      cooldown_seconds: Number(cooldownInput?.value ?? 60),
      trigger_command: commandInput?.value ?? "",
      analysis_fps: Number(fpsInput?.value ?? 5),
      onvif: {
        host: onvifHostInput?.value.trim() ?? "",
        port: Number(onvifPortInput?.value ?? 80),
        username: onvifUsernameInput?.value ?? "",
        password: onvifPasswordInput?.value ?? "",
        profile_token: onvifProfileToken,
      },
    };

    try {
      await saveSettings(invoke, settings);
      if (statusEl) statusEl.textContent = "Settings saved.";
    } catch (e) {
      if (statusEl) statusEl.textContent = `Failed to save settings: ${e}`;
    }
  });

  onvifScanBtn?.addEventListener("click", async () => {
    if (!onvifDiscoveredSelect) return;
    onvifScanBtn.disabled = true;
    if (onvifScanStatusEl) onvifScanStatusEl.textContent = "Scanning… (a few seconds)";
    onvifDiscoveredSelect.innerHTML = "";
    selectedDiscoveredXaddr = null;

    try {
      const cameras = await discoverOnvifCameras(invoke);
      if (cameras.length === 0) {
        if (onvifScanStatusEl) {
          onvifScanStatusEl.textContent =
            "No ONVIF cameras found. Check the camera is on the same subnet, " +
            "that Windows Firewall isn't blocking discovery, or enter its IP manually below.";
        }
      } else {
        for (const camera of cameras) {
          const option = document.createElement("option");
          option.value = camera.xaddr;
          option.textContent = camera.name ?? camera.xaddr;
          onvifDiscoveredSelect.appendChild(option);
        }
        if (onvifScanStatusEl) {
          onvifScanStatusEl.textContent = `Found ${cameras.length} camera(s).`;
        }
      }
    } catch (e) {
      if (onvifScanStatusEl) onvifScanStatusEl.textContent = `Scan failed: ${e}`;
    } finally {
      onvifScanBtn.disabled = false;
    }
  });

  onvifDiscoveredSelect?.addEventListener("change", () => {
    const xaddr = onvifDiscoveredSelect.value;
    if (!xaddr) return;
    selectedDiscoveredXaddr = xaddr;
    try {
      const url = new URL(xaddr);
      if (onvifHostInput) onvifHostInput.value = url.hostname;
      if (onvifPortInput && url.port) onvifPortInput.value = url.port;
    } catch {
      // xaddr wasn't a parseable URL; leave host/port fields as-is.
    }
  });

  onvifConnectBtn?.addEventListener("click", async () => {
    if (!onvifProfilesSelect) return;
    onvifConnectBtn.disabled = true;
    if (onvifStatusEl) onvifStatusEl.textContent = "Connecting…";
    onvifProfilesSelect.innerHTML = "";
    onvifProfilesSelect.hidden = true;
    if (onvifUseStreamBtn) onvifUseStreamBtn.hidden = true;

    try {
      const profiles = await getOnvifProfiles(invoke, onvifRequest());
      if (profiles.length === 0) {
        if (onvifStatusEl) onvifStatusEl.textContent = "Device reported no media profiles.";
      } else {
        for (const profile of profiles) {
          const option = document.createElement("option");
          option.value = profile.token;
          option.textContent = profile.name;
          onvifProfilesSelect.appendChild(option);
        }
        onvifProfilesSelect.hidden = false;
        if (onvifUseStreamBtn) onvifUseStreamBtn.hidden = false;
        if (onvifStatusEl) onvifStatusEl.textContent = "Select a profile, then click \"Use this stream\".";
      }
    } catch (e) {
      if (onvifStatusEl) onvifStatusEl.textContent = `${e}`;
    } finally {
      onvifConnectBtn.disabled = false;
    }
  });

  onvifUseStreamBtn?.addEventListener("click", async () => {
    if (!onvifProfilesSelect) return;
    const profileToken = onvifProfilesSelect.value;
    if (!profileToken) {
      if (onvifStatusEl) onvifStatusEl.textContent = "Select a profile first.";
      return;
    }

    onvifUseStreamBtn.disabled = true;
    try {
      const uri = await getOnvifStreamUri(invoke, onvifRequest(), profileToken);
      onvifProfileToken = profileToken;
      if (rtspUrlInput) rtspUrlInput.value = uri;
      if (onvifStatusEl) onvifStatusEl.textContent = "Resolved — click Save settings to persist.";
    } catch (e) {
      if (onvifStatusEl) onvifStatusEl.textContent = `${e}`;
    } finally {
      onvifUseStreamBtn.disabled = false;
    }
  });

  void load();
}
