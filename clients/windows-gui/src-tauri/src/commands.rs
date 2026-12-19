//! Async Tauri IPC commands.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use freefall_client_core::protocol::Mode;
use tauri::ipc::Channel;
use tauri::{AppHandle, State, WebviewWindow};

use crate::audio::{self, AudioDeviceEntry};
use crate::overlay_tauri::TauriOverlayRenderer;
use crate::overlay_trait::OverlayDelta;
use crate::session_worker::{ConsentState, SessionEvent, SessionWorker, SessionWorkerStatus, TaskRequest};
use crate::settings::{self, ApiKeyStatus, GuiSettings, RunningWindow};
use crate::speech_models::{self, SpeechInstallLine, SpeechModelInventory};
use crate::windows::{self, ThemeInfo};

#[derive(Default)]
pub struct SpeechInstallCancel(pub Arc<AtomicBool>);

#[tauri::command]
pub async fn get_theme_info(window: WebviewWindow) -> Result<ThemeInfo, String> {
    Ok(windows::theme_info(&window))
}

#[tauri::command]
pub async fn popover_ready(app: AppHandle) -> Result<(), String> {
    windows::mark_popover_ready(&app);
    Ok(())
}

#[tauri::command]
pub async fn hide_popover(app: AppHandle) -> Result<(), String> {
    windows::hide_popover(&app);
    Ok(())
}

#[tauri::command]
pub async fn ping_session_worker(worker: State<'_, SessionWorker>) -> Result<SessionWorkerStatus, String> {
    worker.ping()
}

#[tauri::command]
pub async fn get_consent_state(worker: State<'_, SessionWorker>) -> Result<ConsentState, String> {
    worker.get_consent()
}

#[tauri::command]
pub async fn accept_consent(
    recipients: Vec<String>,
    worker: State<'_, SessionWorker>,
) -> Result<ConsentState, String> {
    worker.accept_consent(recipients)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn start_task(
    app: AppHandle,
    prompt: String,
    mode: String,
    live: Option<bool>,
    tts_enabled: Option<bool>,
    on_event: Channel<SessionEvent>,
    overlay: State<'_, Arc<TauriOverlayRenderer>>,
    worker: State<'_, SessionWorker>,
) -> Result<(), String> {
    let _ = windows::sync_overlay_to_active_monitor(&app, &overlay);
    let parsed_mode = Mode::parse(&mode).ok_or_else(|| format!("unknown mode: {mode}"))?;
    worker.start_task(
        TaskRequest {
            prompt,
            mode: parsed_mode,
            live: live.unwrap_or(false),
            tts_enabled: tts_enabled.unwrap_or(false),
            mic_device: None,
            use_fake_backends: false,
        },
        Box::new(move |ev| {
            let _ = on_event.send(ev);
        }),
    )
}

#[tauri::command]
pub async fn set_mic_active(active: bool, worker: State<'_, SessionWorker>) -> Result<(), String> {
    worker.set_mic_active(active)
}

#[tauri::command]
pub async fn subscribe_ptt(on_ptt: Channel<bool>, worker: State<'_, SessionWorker>) -> Result<(), String> {
    worker.set_ptt_listener(Box::new(move |active| {
        let _ = on_ptt.send(active);
    }))
}

#[tauri::command]
pub async fn list_audio_devices() -> Result<Vec<AudioDeviceEntry>, String> {
    Ok(audio::list_input_devices())
}

#[tauri::command]
pub async fn get_speech_models() -> Result<SpeechModelInventory, String> {
    tauri::async_runtime::spawn_blocking(speech_models::run_status)
        .await
        .map_err(|e| format!("join speech-model status: {e}"))?
}

#[tauri::command]
pub async fn install_speech_model(
    model: String,
    on_progress: Channel<SpeechInstallLine>,
    cancel: State<'_, SpeechInstallCancel>,
) -> Result<(), String> {
    cancel.0.store(false, Ordering::Relaxed);
    let flag = Arc::clone(&cancel.0);
    tauri::async_runtime::spawn_blocking(move || {
        speech_models::run_install(&model, &flag, move |line| {
            let _ = on_progress.send(line);
        })
    })
    .await
    .map_err(|e| format!("join speech-model install: {e}"))?
}

#[tauri::command]
pub async fn cancel_speech_model_install(cancel: State<'_, SpeechInstallCancel>) -> Result<(), String> {
    cancel.0.store(true, Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
pub async fn remove_speech_model(model: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || speech_models::run_remove(&model))
        .await
        .map_err(|e| format!("join speech-model remove: {e}"))?
}

#[tauri::command]
pub async fn stop_task(worker: State<'_, SessionWorker>) -> Result<(), String> {
    worker.stop_task()
}

#[tauri::command]
pub async fn reply_confirm(
    confirm_id: String,
    approved: bool,
    worker: State<'_, SessionWorker>,
) -> Result<(), String> {
    worker.reply_confirm(confirm_id, approved)
}

#[tauri::command]
pub async fn subscribe_overlay(
    on_delta: Channel<OverlayDelta>,
    overlay: State<'_, Arc<TauriOverlayRenderer>>,
) -> Result<(), String> {
    overlay.set_channel(on_delta);
    Ok(())
}

#[tauri::command]
pub async fn clear_overlay_drawings(worker: State<'_, SessionWorker>) -> Result<(), String> {
    worker.clear_overlay()
}

#[tauri::command]
pub async fn get_settings(worker: State<'_, SessionWorker>) -> Result<GuiSettings, String> {
    worker.get_settings()
}

#[tauri::command]
pub async fn update_settings(
    settings: GuiSettings,
    worker: State<'_, SessionWorker>,
) -> Result<GuiSettings, String> {
    worker.update_settings(settings)
}

#[tauri::command]
pub async fn complete_onboarding(worker: State<'_, SessionWorker>) -> Result<GuiSettings, String> {
    worker.complete_onboarding()
}

#[tauri::command]
pub async fn open_settings(app: AppHandle, tab: Option<String>) -> Result<(), String> {
    windows::open_settings(&app, tab.as_deref())
}

#[tauri::command]
pub async fn open_onboarding(app: AppHandle) -> Result<(), String> {
    windows::open_onboarding(&app)
}

#[tauri::command]
pub async fn list_api_keys() -> Result<Vec<ApiKeyStatus>, String> {
    Ok(settings::list_api_key_statuses())
}

#[tauri::command]
pub async fn save_api_key(env_var: String, value: String) -> Result<Vec<ApiKeyStatus>, String> {
    settings::save_api_key(&env_var, &value)?;
    Ok(settings::list_api_key_statuses())
}

#[tauri::command]
pub async fn delete_api_key(env_var: String) -> Result<Vec<ApiKeyStatus>, String> {
    settings::delete_api_key(&env_var)?;
    Ok(settings::list_api_key_statuses())
}

#[tauri::command]
pub async fn list_running_windows() -> Result<Vec<RunningWindow>, String> {
    tauri::async_runtime::spawn_blocking(settings::list_visible_windows)
        .await
        .map_err(|e| format!("join window list: {e}"))
}

#[tauri::command]
pub async fn run_diagnostics(
    ping: bool,
    worker: State<'_, SessionWorker>,
) -> Result<String, String> {
    let cur = worker.get_settings()?;
    let stt = cur.stt.clone();
    let doctor_out = tauri::async_runtime::spawn_blocking(move || settings::run_doctor(ping, stt.as_deref()))
        .await
        .map_err(|e| format!("join doctor: {e}"))??;
    worker.export_diagnostics(doctor_out)
}

#[tauri::command]
pub async fn run_demo_check(
    on_event: Channel<SessionEvent>,
    worker: State<'_, SessionWorker>,
) -> Result<(), String> {
    let _ = worker.complete_onboarding()?;
    worker.start_task(
        TaskRequest {
            prompt: "open notes and say hello".into(),
            mode: Mode::DryRun,
            live: false,
            tts_enabled: false,
            mic_device: None,
            use_fake_backends: true,
        },
        Box::new(move |ev| {
            let _ = on_event.send(ev);
        }),
    )
}
