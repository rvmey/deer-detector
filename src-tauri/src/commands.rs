use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use crate::config::{self, Settings};
use crate::inference::Model;
use crate::onvif::{self, DiscoveredCamera, OnvifCredentials, OnvifProfile};
use crate::pipeline::{self, TestImageResult};
use crate::state::AppState;

fn settings_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|dir| dir.join("settings.json"))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_settings(state: State<AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<AppState>,
    settings: Settings,
) -> Result<(), String> {
    let path = settings_path(&app)?;
    config::save(&path, &settings).map_err(|e| e.to_string())?;
    *state.settings.lock().unwrap() = settings;
    Ok(())
}

#[tauri::command]
pub fn get_model_classes(model_path: String) -> Result<Vec<String>, String> {
    let model = Model::load(&model_path)?;
    Ok(model.class_names())
}

#[tauri::command]
pub fn start_rtsp_analysis(
    app: AppHandle,
    state: State<AppState>,
    channel: Channel<tauri::ipc::Response>,
) -> Result<(), String> {
    let settings = state.settings.lock().unwrap().clone();
    let handle = pipeline::start_rtsp_session(app, settings, channel)?;
    *state.session.lock().unwrap() = Some(handle);
    Ok(())
}

#[tauri::command]
pub fn stop_analysis(state: State<AppState>) -> Result<(), String> {
    if let Some(handle) = state.session.lock().unwrap().take() {
        handle.stop();
    }
    Ok(())
}

#[tauri::command]
pub fn run_test_image(
    app: AppHandle,
    state: State<AppState>,
    path: String,
) -> Result<TestImageResult, String> {
    let settings = state.settings.lock().unwrap().clone();
    pipeline::run_test_image(&app, &settings, &path)
}

#[tauri::command]
pub fn start_test_video_analysis(
    app: AppHandle,
    state: State<AppState>,
    path: String,
    channel: Channel<tauri::ipc::Response>,
) -> Result<(), String> {
    let settings = state.settings.lock().unwrap().clone();
    let handle = pipeline::start_test_video_session(app, settings, path, channel)?;
    *state.session.lock().unwrap() = Some(handle);
    Ok(())
}

#[derive(serde::Deserialize)]
pub struct OnvifConnectRequest {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    /// Device service address from a discovered camera's ProbeMatch; when
    /// absent (manual entry, not found via discovery) falls back to the
    /// conventional `onvif::manual_xaddr(host, port)` path.
    pub xaddr: Option<String>,
}

impl OnvifConnectRequest {
    fn resolved_xaddr(&self) -> String {
        self.xaddr
            .clone()
            .unwrap_or_else(|| onvif::manual_xaddr(&self.host, self.port))
    }

    fn credentials(&self) -> OnvifCredentials<'_> {
        OnvifCredentials {
            username: &self.username,
            password: &self.password,
        }
    }
}

#[tauri::command]
pub async fn discover_onvif_cameras() -> Result<Vec<DiscoveredCamera>, String> {
    onvif::discover(std::time::Duration::from_secs(4)).await
}

#[tauri::command]
pub async fn get_onvif_profiles(req: OnvifConnectRequest) -> Result<Vec<OnvifProfile>, String> {
    let xaddr = req.resolved_xaddr();
    onvif::get_profiles(&xaddr, &req.credentials()).await
}

#[tauri::command]
pub async fn get_onvif_stream_uri(
    req: OnvifConnectRequest,
    profile_token: String,
) -> Result<String, String> {
    let xaddr = req.resolved_xaddr();
    onvif::get_stream_uri(&xaddr, &req.credentials(), &profile_token).await
}
