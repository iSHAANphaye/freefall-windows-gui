#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod commands;
mod overlay_tauri;
mod overlay_trait;
mod protocol;
mod session_worker;
mod settings;
mod speech_models;
mod tray;
mod windows;

use tauri::{Emitter, Manager, WindowEvent};

use crate::commands::SpeechInstallCancel;
use crate::overlay_tauri::TauriOverlayRenderer;
use crate::protocol::CropStore;
use crate::session_worker::SessionWorker;

fn main() {
    let crops = CropStore::default();
    let crops_proto = crops.clone();
    let overlay = TauriOverlayRenderer::new();
    let worker = SessionWorker::spawn(crops, overlay.clone()).expect("session worker must initialize MTA COM");

    tauri::Builder::default()
        .manage(worker)
        .manage(overlay)
        .manage(SpeechInstallCancel::default())
        .register_uri_scheme_protocol("freefall-img", move |_ctx, request| {
            protocol::handle_request(&crops_proto, request)
        })
        .setup(|app| {
            let show_onboarding = app
                .state::<SessionWorker>()
                .get_settings()
                .map(|s| !s.onboarded)
                .unwrap_or(false);
            if let Some(popover) = app.get_webview_window("popover") {
                windows::configure_popover(&popover);
            }
            windows::create_overlay(app.handle())?;
            tray::setup_tray(app.handle())?;
            if show_onboarding {
                let _ = windows::open_onboarding(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "popover" {
                match event {
                    WindowEvent::Focused(true) => {
                        let _ = window.emit("freefall://focus-input", ());
                    }
                    WindowEvent::Focused(false) => {
                        let _ = window.hide();
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_theme_info,
            commands::popover_ready,
            commands::hide_popover,
            commands::ping_session_worker,
            commands::get_consent_state,
            commands::accept_consent,
            commands::start_task,
            commands::stop_task,
            commands::set_mic_active,
            commands::subscribe_ptt,
            commands::list_audio_devices,
            commands::get_speech_models,
            commands::install_speech_model,
            commands::cancel_speech_model_install,
            commands::remove_speech_model,
            commands::reply_confirm,
            commands::subscribe_overlay,
            commands::clear_overlay_drawings,
            commands::get_settings,
            commands::update_settings,
            commands::complete_onboarding,
            commands::open_settings,
            commands::open_onboarding,
            commands::list_api_keys,
            commands::save_api_key,
            commands::delete_api_key,
            commands::list_running_windows,
            commands::run_diagnostics,
            commands::run_demo_check,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Freefall GUI");
}
