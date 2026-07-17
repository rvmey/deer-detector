mod commands;
mod config;
mod detection;
mod ffmpeg;
mod inference;
mod onvif;
mod pipeline;
mod state;
mod trigger;

use tauri::Manager;

use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Without a subscriber, `tracing::warn!`/`debug!` calls (including ort's
    // own internal EP-fallback logging) are silently dropped. Default to
    // "info" so DirectML-unavailable warnings are visible in the terminal;
    // override with RUST_LOG for more detail (e.g. RUST_LOG=debug shows the
    // per-frame ffmpeg stderr lines logged in ffmpeg.rs).
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Registers DirectML as the preferred execution provider globally; ort
    // falls back to CPU per-session (logged via `tracing`) if DirectML isn't
    // actually available on this machine at session-creation time.
    let committed = ort::init()
        .with_execution_providers([ort::ep::DirectML::default().build()])
        .commit();
    if !committed {
        tracing::warn!("ONNX Runtime environment was already initialized; DirectML EP config may not have applied");
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let settings_path = app
                .path()
                .app_config_dir()
                .map(|dir| dir.join("settings.json"))
                .unwrap_or_else(|_| std::path::PathBuf::from("settings.json"));
            app.manage(AppState::new(config::load(&settings_path)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::get_model_classes,
            commands::start_rtsp_analysis,
            commands::stop_analysis,
            commands::run_test_image,
            commands::start_test_video_analysis,
            commands::discover_onvif_cameras,
            commands::get_onvif_profiles,
            commands::get_onvif_stream_uri,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
