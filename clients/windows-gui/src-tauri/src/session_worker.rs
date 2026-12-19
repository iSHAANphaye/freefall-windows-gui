//! Dedicated MTA session worker thread, consent gate, persistent input
//! monitor, Safety Gate deferred confirmations, UIPI checks, secure-field
//! password skipping, Companion/x-draw overlay dispatch, and brain supervision.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use freefall_client_core::fakes;
use freefall_client_core::lines::DrawShape;
use freefall_client_core::privacy::CaptureScope;
use freefall_client_core::protocol::{BrainEvent, DEFAULT_BRAIN_URL, Mode};
use freefall_client_core::runner::FAKE_TARGET;
use freefall_client_core::safety::ConfirmPolicy;
use freefall_client_core::session::{Client, ClientConfig, ResolvedDraw};
use freefall_client_core::transport::{self, WsTransport};
use freefall_windows::brain::{self, StartedBrain};
use freefall_windows::secrets;
use freefall_windows::win::elevation;
use freefall_windows::win::jpeg::Jpeg;
use freefall_windows::win::monitor::Monitor;
use freefall_windows::win::secure_field::SecureFieldProbe;
use serde::{Deserialize, Serialize};

use crate::audio::{self, AudioCapture, AudioPlayback, LocalTts};
use crate::overlay_trait::{OverlayDelta, OverlayRenderer};
use crate::protocol::CropStore;
use crate::settings::{self, GuiSettings};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkerStatus {
    pub com_initialized_mta: bool,
    pub audio_input_available: bool,
    pub audio_device_name: Option<String>,
    pub brain_reachable: bool,
    pub hooks_installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsentState {
    pub accepted: bool,
    pub recipients: Vec<String>,
    pub provider_spec: String,
    pub decider: String,
}

impl Default for ConsentState {
    fn default() -> Self {
        Self {
            accepted: false,
            recipients: Vec::new(),
            provider_spec: "fake:demo".into(),
            decider: "local".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SessionEvent {
    #[serde(rename_all = "camelCase")]
    BrainStatus {
        state: String,
        url: String,
        detail: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    LabelUpdated {
        label: String,
        detail: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    TaskUpdated {
        task_id: String,
        state: String,
        title: String,
    },
    #[serde(rename_all = "camelCase")]
    StepQueued { cmd_id: String, line: String },
    #[serde(rename_all = "camelCase")]
    StepFinished {
        cmd_id: String,
        ok: bool,
        error: Option<String>,
        via: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    ConfirmRequest {
        confirm_id: String,
        cmd_id: Option<String>,
        summary: String,
        countdown_s: f64,
        crop_key: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    ElevationWarning {
        blocked: bool,
        process_name: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Say { text: String },
    #[serde(rename_all = "camelCase")]
    MicLevel { level: f32, active: bool },
    #[serde(rename_all = "camelCase")]
    LiveState {
        on: bool,
        provider: Option<String>,
        error: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    LiveTranscript {
        role: String,
        text: String,
        is_final: bool,
    },
    #[serde(rename_all = "camelCase")]
    SpeechFallbackNotice { message: String },
    #[serde(rename_all = "camelCase")]
    Error { code: String, message: String },
    #[serde(rename_all = "camelCase")]
    SessionEnded { reason: String },
}

pub type EventSink = Box<dyn FnMut(SessionEvent) + Send>;

#[derive(Debug, Clone)]
pub struct TaskRequest {
    pub prompt: String,
    pub mode: Mode,
    pub live: bool,
    pub tts_enabled: bool,
    pub mic_device: Option<String>,
    pub use_fake_backends: bool,
}

enum WorkerMsg {
    Ping(Sender<Result<SessionWorkerStatus, String>>),
    GetConsent(Sender<ConsentState>),
    AcceptConsent {
        recipients: Vec<String>,
        reply: Sender<Result<ConsentState, String>>,
    },
    GetSettings(Sender<GuiSettings>),
    UpdateSettings {
        settings: GuiSettings,
        reply: Sender<Result<GuiSettings, String>>,
    },
    CompleteOnboarding(Sender<Result<GuiSettings, String>>),
    ExportDiagnostics {
        doctor_output: String,
        reply: Sender<String>,
    },
    StartTask {
        request: TaskRequest,
        sink: EventSink,
        reply: Sender<Result<(), String>>,
    },
    SetMicActive(bool),
    SetPttListener(Box<dyn FnMut(bool) + Send>),
    ReplyConfirm {
        confirm_id: String,
        approved: bool,
    },
    ClearOverlay,
    StopTask,
    Shutdown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PersistedState {
    accepted: bool,
    recipients: Vec<String>,
    settings: GuiSettings,
}

fn state_file_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("Freefall").join("gui-state.json"))
}

fn load_state(custom_path: Option<&PathBuf>) -> PersistedState {
    let path = custom_path.cloned().or_else(state_file_path);
    let Some(path) = path else {
        return PersistedState::default();
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return PersistedState::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save_state(state: &PersistedState, custom_path: Option<&PathBuf>) -> Result<(), String> {
    let path = custom_path.cloned().or_else(state_file_path);
    let Some(path) = path else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create state dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(state).map_err(|e| format!("serialize state: {e}"))?;
    std::fs::write(&path, json).map_err(|e| format!("write state: {e}"))
}

pub struct SessionWorker {
    tx: Sender<WorkerMsg>,
    handle: Option<JoinHandle<()>>,
}

struct WorkerRuntime {
    consent: ConsentState,
    settings: GuiSettings,
    state_path: Option<PathBuf>,
    brain_url: String,
    started_brain: Option<StartedBrain>,
    owner_token: Option<String>,
    monitor: Option<Arc<Monitor>>,
    crops: CropStore,
    jpeg_tool: Option<Jpeg>,
    secure_probe: Option<SecureFieldProbe>,
    overlay: Arc<dyn OverlayRenderer>,
    active_secrets: Vec<String>,
    recent_events: VecDeque<String>,
    draw_seq: u64,
    gui_mic_active: bool,
    last_hw_ptt: bool,
    ptt_listener: Option<Box<dyn FnMut(bool) + Send>>,
}

impl WorkerRuntime {
    fn new(
        state_path: Option<PathBuf>,
        crops: CropStore,
        overlay: Arc<dyn OverlayRenderer>,
        install_hooks: bool,
    ) -> Self {
        let persisted = load_state(state_path.as_ref());
        let consent = ConsentState {
            accepted: persisted.accepted,
            recipients: persisted.recipients,
            provider_spec: persisted.settings.provider_spec.clone(),
            decider: persisted.settings.decider.clone(),
        };
        let monitor = if install_hooks {
            Monitor::start().ok().map(Arc::new)
        } else {
            None
        };
        if let Some(mon) = &monitor
            && let Ok(chord) = settings::validate_ptt_shortcut(&persisted.settings.ptt_shortcut)
        {
            mon.set_ptt_chord(chord);
        }
        let jpeg_tool = Jpeg::new().ok();
        let secure_probe = SecureFieldProbe::new().ok();
        let active_secrets: Vec<String> = settings::load_api_keys().into_values().collect();
        Self {
            consent,
            settings: persisted.settings,
            state_path,
            brain_url: DEFAULT_BRAIN_URL.into(),
            started_brain: None,
            owner_token: None,
            monitor,
            crops,
            jpeg_tool,
            secure_probe,
            overlay,
            active_secrets,
            recent_events: VecDeque::with_capacity(50),
            draw_seq: 0,
            gui_mic_active: false,
            last_hw_ptt: false,
            ptt_listener: None,
        }
    }

    fn persist(&self) -> Result<(), String> {
        let persisted = PersistedState {
            accepted: self.consent.accepted,
            recipients: self.consent.recipients.clone(),
            settings: self.settings.clone(),
        };
        save_state(&persisted, self.state_path.as_ref())
    }

    fn record_log(&mut self, entry: impl Into<String>) {
        let redacted = self.redact(&entry.into());
        if self.recent_events.len() >= 50 {
            self.recent_events.pop_front();
        }
        self.recent_events.push_back(redacted);
    }

    fn apply_settings(&mut self, next: GuiSettings) -> Result<GuiSettings, String> {
        let chord = settings::validate_ptt_shortcut(&next.ptt_shortcut)?;
        if let Some(mon) = &self.monitor {
            mon.set_ptt_chord(chord);
        }
        let restart_brain = next.provider_spec != self.settings.provider_spec
            || next.decider != self.settings.decider
            || next.stt != self.settings.stt;
        self.settings = next;
        self.consent.provider_spec = self.settings.provider_spec.clone();
        self.consent.decider = self.settings.decider.clone();
        if restart_brain {
            self.started_brain = None;
            self.owner_token = None;
        }
        self.persist()?;
        Ok(self.settings.clone())
    }

    fn poll_hw_ptt_edge(&mut self) {
        let active = self.monitor.as_ref().map(|m| m.ptt_active()).unwrap_or(false);
        if active != self.last_hw_ptt {
            self.last_hw_ptt = active;
            if let Some(cb) = &mut self.ptt_listener {
                cb(active);
            }
        }
    }

    fn redact(&self, text: &str) -> String {
        secrets::redact(text, &self.active_secrets)
    }

    fn probe_current_brain(&self) -> bool {
        let Ok(addr) = transport::loopback_addr(&self.brain_url) else {
            return false;
        };
        brain::probe(addr)
    }

    fn ensure_brain(&mut self, sink: &mut EventSink) -> Result<(String, Option<String>), String> {
        let addr = transport::loopback_addr(&self.brain_url)?;
        if let Some(b) = &mut self.started_brain {
            if b.exited().is_none() && brain::probe(addr) {
                return Ok((self.brain_url.clone(), self.owner_token.clone()));
            }
            self.started_brain = None;
            self.owner_token = None;
        }

        sink(SessionEvent::BrainStatus {
            state: "starting".into(),
            url: self.brain_url.clone(),
            detail: Some(format!("Starting local brain ({})...", self.settings.provider_spec)),
        });

        let exe = std::env::current_exe().unwrap_or_default();
        let keys = settings::load_api_keys();
        self.active_secrets = keys.values().cloned().collect();
        self.record_log(format!(
            "ensure_brain provider={} decider={} stt={:?}",
            self.settings.provider_spec, self.settings.decider, self.settings.stt
        ));
        let ensured = brain::ensure_gui(
            &self.brain_url,
            &exe,
            &self.settings.provider_spec,
            &self.settings.decider,
            self.settings.stt.as_deref(),
            &keys,
            brain::START_WAIT,
        )?;
        self.brain_url = ensured.url.clone();
        self.owner_token = ensured.owner_token.clone();
        if let Some(started) = ensured.started {
            self.started_brain = Some(started);
        }

        sink(SessionEvent::BrainStatus {
            state: "ready".into(),
            url: self.brain_url.clone(),
            detail: None,
        });

        Ok((self.brain_url.clone(), self.owner_token.clone()))
    }

    fn stage_confirm_crop(&self, client: &Client<WsTransport>, cmd_id: Option<&str>, confirm_id: &str) -> Option<String> {
        let target_info = cmd_id.and_then(|id| client.safety_target_for_cmd(id));
        let raw_jpeg = match target_info {
            Some((_, Some(seq))) => client.frame_jpeg(seq).or_else(|| client.latest_frame_jpeg().map(|(_, b)| b)),
            _ => client.latest_frame_jpeg().map(|(_, b)| b),
        }?;
        let key = cmd_id.unwrap_or(confirm_id).to_string();
        let bytes = match (target_info, &self.jpeg_tool) {
            (Some((target, _)), Some(tool)) => tool
                .crop_around(raw_jpeg, target.x, target.y, 360, 220)
                .unwrap_or_else(|_| raw_jpeg.to_vec()),
            _ => raw_jpeg.to_vec(),
        };
        self.crops.insert(key.clone(), bytes);
        Some(key)
    }

    fn emit_resolved_draw(&mut self, d: ResolvedDraw) {
        let (monitor_origin, scale) = self.overlay.monitor_geometry();
        match d.spec.shape {
            DrawShape::Clear => self.overlay.emit_delta(OverlayDelta::ClearAll),
            DrawShape::Erase => {
                if let Some(id) = d.spec.id {
                    self.overlay.emit_delta(OverlayDelta::EraseId { id });
                } else if let Some(rect) = d.rect {
                    self.overlay.emit_delta(OverlayDelta::EraseRect { rect });
                }
            }
            _ => {
                self.draw_seq += 1;
                let id = d.spec.id.unwrap_or_else(|| format!("draw_{}", self.draw_seq));
                self.overlay.emit_delta(OverlayDelta::Draw {
                    id,
                    shape: d.spec.shape.as_str().to_string(),
                    rect: d.rect,
                    points: d.points,
                    anchor: d.anchor,
                    step: d.spec.step,
                    text: d.spec.text,
                    color: d.spec.color,
                    keep: d.spec.keep,
                    icon: d.spec.icon,
                    width: d.spec.width,
                    speed: d.spec.speed,
                    straight: d.spec.straight,
                    monitor_origin,
                    scale,
                });
            }
        }
    }

    fn run_task(&mut self, request: TaskRequest, mut sink: EventSink, rx: &Receiver<WorkerMsg>) {
        let TaskRequest {
            prompt,
            mode,
            live,
            tts_enabled,
            mic_device,
            use_fake_backends,
        } = request;

        if !self.consent.accepted {
            sink(SessionEvent::Error {
                code: "consent_required".into(),
                message: "First-frame consent must be accepted before starting a session.".into(),
            });
            sink(SessionEvent::SessionEnded {
                reason: "consent_required".into(),
            });
            return;
        }

        let ptt_down_at_start = self.gui_mic_active
            || self.monitor.as_ref().map(|m| m.ptt_active()).unwrap_or(false);
        if prompt.trim().is_empty() && !live && !ptt_down_at_start {
            sink(SessionEvent::Error {
                code: "empty_prompt".into(),
                message: "Enter a request before running.".into(),
            });
            sink(SessionEvent::SessionEnded {
                reason: "empty_prompt".into(),
            });
            return;
        }

        let (url, owner_token) = match self.ensure_brain(&mut sink) {
            Ok(v) => v,
            Err(e) => {
                let msg = self.redact(&e);
                sink(SessionEvent::BrainStatus {
                    state: "error".into(),
                    url: self.brain_url.clone(),
                    detail: Some(msg.clone()),
                });
                sink(SessionEvent::Error {
                    code: "brain_start_failed".into(),
                    message: msg.clone(),
                });
                sink(SessionEvent::SessionEnded { reason: msg });
                return;
            }
        };

        let transport = match WsTransport::connect(&url, Duration::from_secs(5)) {
            Ok(t) => t,
            Err(e) => {
                let msg = self.redact(&e);
                sink(SessionEvent::Error {
                    code: "connect_failed".into(),
                    message: msg.clone(),
                });
                sink(SessionEvent::SessionEnded { reason: msg });
                return;
            }
        };

        let effective_mic = mic_device.or_else(|| self.settings.mic_device.clone());
        let (scope, backends) = if self.settings.capture_mode == "private" {
            let Some(app_name) = self
                .settings
                .private_app
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
            else {
                let msg = "Select a target app for Private mode in Settings -> Privacy.".to_string();
                sink(SessionEvent::Error {
                    code: "private_target_missing".into(),
                    message: msg.clone(),
                });
                sink(SessionEvent::SessionEnded { reason: msg });
                return;
            };
            if use_fake_backends {
                (
                    CaptureScope::Private {
                        name: app_name,
                        display: 1,
                        binding: FAKE_TARGET,
                    },
                    fakes::backends(Some(FAKE_TARGET)).0,
                )
            } else {
                let target = match freefall_windows::win::find_target(&app_name) {
                    Ok(t) => t,
                    Err(e) => {
                        let msg = self.redact(&e);
                        self.record_log(format!("private target error: {msg}"));
                        sink(SessionEvent::Error {
                            code: "private_target_not_found".into(),
                            message: msg.clone(),
                        });
                        sink(SessionEvent::SessionEnded { reason: msg });
                        return;
                    }
                };
                match freefall_windows::win::backends(Some(target), mode == Mode::Background) {
                    Ok(b) => (
                        CaptureScope::Private {
                            name: app_name,
                            display: 0,
                            binding: target,
                        },
                        b,
                    ),
                    Err(e) => {
                        let msg = self.redact(&e);
                        sink(SessionEvent::Error {
                            code: "backends_failed".into(),
                            message: msg.clone(),
                        });
                        sink(SessionEvent::SessionEnded { reason: msg });
                        return;
                    }
                }
            }
        } else {
            let b = if use_fake_backends {
                fakes::backends(None).0
            } else {
                match freefall_windows::win::backends(None, mode == Mode::Background) {
                    Ok(b) => b,
                    Err(e) => {
                        let msg = self.redact(&e);
                        sink(SessionEvent::Error {
                            code: "backends_failed".into(),
                            message: msg.clone(),
                        });
                        sink(SessionEvent::SessionEnded { reason: msg });
                        return;
                    }
                }
            };
            (
                CaptureScope::FullScreen {
                    display: if use_fake_backends { 1 } else { 0 },
                },
                b,
            )
        };

        self.record_log(format!("start_task mode={} live={live}", mode.as_str()));
        let cfg = ClientConfig {
            client_name: "freefall-windows/0.3".into(),
            mode,
            scope,
            drive_consent: self.settings.drive_consent,
            confirm: ConfirmPolicy::Defer,
            platform: Some("windows".into()),
            owner_token,
            enable_draw: true,
            enable_live: live,
        };

        let mut client = Client::new(cfg, transport, backends);
        if let Some(mon) = &self.monitor {
            mon.reset_session();
            let mon_ref = Arc::clone(mon);
            client.set_user_monitor(Box::new(move || mon_ref.drain()));
        }

        if let Err(e) = client.start(Duration::from_secs(10)) {
            let msg = self.redact(&e);
            sink(SessionEvent::Error {
                code: "session_start_failed".into(),
                message: msg.clone(),
            });
            sink(SessionEvent::SessionEnded { reason: msg });
            return;
        }
        if let Err(e) = client.capture_once() {
            let msg = self.redact(&e);
            sink(SessionEvent::Error {
                code: "capture_failed".into(),
                message: msg.clone(),
            });
            sink(SessionEvent::SessionEnded { reason: msg });
            return;
        }
        if live {
            let live_spec = if self.settings.provider_spec.starts_with("fake:") {
                "fake:demo"
            } else if self.settings.provider_spec.starts_with("openai") {
                "openai-realtime:gpt-realtime-2.1"
            } else {
                "gemini-live:gemini-live-1"
            };
            if let Err(e) = client.send_live_start(Some(live_spec), true) {
                let msg = self.redact(&e);
                sink(SessionEvent::Error {
                    code: "live_start_failed".into(),
                    message: msg.clone(),
                });
                sink(SessionEvent::SessionEnded { reason: msg });
                return;
            }
        }
        if !prompt.trim().is_empty()
            && let Err(e) = client.send_text(&prompt)
        {
            let msg = self.redact(&e);
            sink(SessionEvent::Error {
                code: "send_failed".into(),
                message: msg.clone(),
            });
            sink(SessionEvent::SessionEnded { reason: msg });
            return;
        }

        struct VoiceSession {
            capture: Option<AudioCapture>,
            audio_rx: Option<Receiver<(Vec<u8>, f32)>>,
            playback: Option<AudioPlayback>,
            tts: LocalTts,
        }
        impl VoiceSession {
            fn interrupt_output(&mut self) {
                if let Some(pb) = &self.playback {
                    pb.interrupt();
                }
                self.tts.stop();
            }
        }
        impl Drop for VoiceSession {
            fn drop(&mut self) {
                self.capture = None;
                self.interrupt_output();
            }
        }

        let mut voice = VoiceSession {
            capture: None,
            audio_rx: None,
            playback: if live && !use_fake_backends {
                AudioPlayback::open().ok()
            } else {
                None
            },
            tts: LocalTts::default(),
        };
        let mut mic_streaming = false;

        let (origin, scale) = self.overlay.monitor_geometry();
        self.overlay.emit_delta(OverlayDelta::Companion {
            visible: true,
            status: "Thinking".into(),
            x: None,
            y: None,
            monitor_origin: origin,
            scale,
        });

        let mut seen_results = 0usize;
        let mut last_frame = Instant::now();
        let mut last_elev_check = Instant::now() - Duration::from_secs(1);
        let mut last_uipi_blocked = false;
        let deadline = Instant::now() + Duration::from_secs(if live { 600 } else { 120 });

        loop {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    WorkerMsg::StopTask => {
                        self.gui_mic_active = false;
                        voice.interrupt_output();
                        if live {
                            let _ = client.send_live_stop();
                        }
                        let _ = client.stop_session();
                    }
                    WorkerMsg::SetMicActive(active) => {
                        self.gui_mic_active = active;
                    }
                    WorkerMsg::SetPttListener(cb) => {
                        self.ptt_listener = Some(cb);
                    }
                    WorkerMsg::ClearOverlay => {
                        if self.overlay.has_visible_drawings() {
                            self.overlay.emit_delta(OverlayDelta::ClearAll);
                            let _ = client.send_draw_event("cleared", None, "user");
                        }
                    }
                    WorkerMsg::ReplyConfirm { confirm_id, approved } => {
                        if let Err(e) = client.reply_confirm(&confirm_id, approved) {
                            sink(SessionEvent::Error {
                                code: "confirm_reply_failed".into(),
                                message: self.redact(&e),
                            });
                        }
                    }
                    WorkerMsg::Ping(reply) => {
                        let probe = audio::probe_default_input();
                        let _ = reply.send(Ok(SessionWorkerStatus {
                            com_initialized_mta: true,
                            audio_input_available: probe.input_available,
                            audio_device_name: probe.device_name,
                            brain_reachable: true,
                            hooks_installed: self.monitor.is_some(),
                        }));
                    }
                    WorkerMsg::GetConsent(reply) => {
                        let _ = reply.send(self.consent.clone());
                    }
                    WorkerMsg::AcceptConsent { recipients, reply } => {
                        self.consent.accepted = true;
                        self.consent.recipients = recipients;
                        let _ = reply.send(self.persist().map(|()| self.consent.clone()));
                    }
                    WorkerMsg::GetSettings(reply) => {
                        let _ = reply.send(self.settings.clone());
                    }
                    WorkerMsg::UpdateSettings { settings, reply } => {
                        let _ = reply.send(self.apply_settings(settings));
                    }
                    WorkerMsg::CompleteOnboarding(reply) => {
                        self.consent.accepted = true;
                        if self.consent.recipients.is_empty() {
                            self.consent.recipients = vec![self.settings.provider_spec.clone()];
                        }
                        self.settings.onboarded = true;
                        let _ = reply.send(self.persist().map(|()| self.settings.clone()));
                    }
                    WorkerMsg::ExportDiagnostics { doctor_output, reply } => {
                        let recent: Vec<String> = self.recent_events.iter().cloned().collect();
                        let _ = reply.send(settings::format_redacted_diagnostics(
                            &self.settings,
                            &doctor_output,
                            &recent,
                            &self.active_secrets,
                        ));
                    }
                    WorkerMsg::StartTask { reply, .. } => {
                        let _ = reply.send(Err("A task is already running.".into()));
                    }
                    WorkerMsg::Shutdown => {
                        self.gui_mic_active = false;
                        voice.interrupt_output();
                        let _ = client.stop_session();
                        sink(SessionEvent::SessionEnded {
                            reason: "shutdown".into(),
                        });
                        return;
                    }
                }
            }

            if client.stopped() {
                self.gui_mic_active = false;
                if mic_streaming {
                    voice.capture = None;
                    voice.audio_rx = None;
                    let _ = client.send_audio_end();
                    sink(SessionEvent::MicLevel {
                        level: 0.0,
                        active: false,
                    });
                }
                let (origin, scale) = self.overlay.monitor_geometry();
                self.overlay.emit_delta(OverlayDelta::Companion {
                    visible: false,
                    status: "Idle".into(),
                    x: None,
                    y: None,
                    monitor_origin: origin,
                    scale,
                });
                sink(SessionEvent::SessionEnded {
                    reason: "stopped".into(),
                });
                return;
            }
            if Instant::now() >= deadline {
                self.gui_mic_active = false;
                let _ = client.stop_session();
                sink(SessionEvent::Error {
                    code: "timeout".into(),
                    message: "Task timed out.".into(),
                });
                sink(SessionEvent::SessionEnded {
                    reason: "timeout".into(),
                });
                return;
            }

            self.poll_hw_ptt_edge();
            let want_mic = !use_fake_backends && (self.gui_mic_active || self.last_hw_ptt || live);
            if want_mic && !mic_streaming {
                voice.interrupt_output();
                let (tx_a, rx_a) = mpsc::channel::<(Vec<u8>, f32)>();
                match AudioCapture::start(effective_mic.as_deref(), move |pcm, rms| {
                    let _ = tx_a.send((pcm, rms));
                }) {
                    Ok(cap) => {
                        voice.capture = Some(cap);
                        voice.audio_rx = Some(rx_a);
                        mic_streaming = true;
                        sink(SessionEvent::MicLevel {
                            level: 0.0,
                            active: true,
                        });
                    }
                    Err(e) => {
                        self.gui_mic_active = false;
                        sink(SessionEvent::Error {
                            code: "audio_capture_failed".into(),
                            message: self.redact(&e),
                        });
                    }
                }
            } else if !want_mic && mic_streaming {
                voice.capture = None;
                voice.audio_rx = None;
                mic_streaming = false;
                let _ = client.send_audio_end();
                sink(SessionEvent::MicLevel {
                    level: 0.0,
                    active: false,
                });
            }

            if let Some(rx_a) = &voice.audio_rx {
                let mut latest_rms: Option<f32> = None;
                let mut speech_detected = false;
                while let Ok((pcm, rms)) = rx_a.try_recv() {
                    latest_rms = Some(rms);
                    if rms > 0.06 {
                        speech_detected = true;
                    }
                    let _ = client.send_audio_chunk(&pcm);
                }
                if speech_detected {
                    let speaking_out = voice.tts.is_speaking()
                        || voice.playback.as_ref().map(|p| p.is_playing()).unwrap_or(false);
                    if speaking_out {
                        voice.interrupt_output();
                    }
                }
                if let Some(level) = latest_rms {
                    sink(SessionEvent::MicLevel {
                        level,
                        active: mic_streaming,
                    });
                }
            }

            if !use_fake_backends {
                let sec_rect = self.secure_probe.as_ref().and_then(|p| p.focused_password_rect());
                client.set_secure_field_rect(sec_rect);

                if last_elev_check.elapsed() >= Duration::from_millis(500) {
                    let elev = elevation::check_foreground_elevation();
                    let blocked = elev.uipi_blocked();
                    if blocked != last_uipi_blocked {
                        last_uipi_blocked = blocked;
                        sink(SessionEvent::ElevationWarning {
                            blocked,
                            process_name: elev.foreground_process,
                        });
                    }
                    last_elev_check = Instant::now();
                }
            }

            if let Err(e) = client.poll_user() {
                sink(SessionEvent::Error {
                    code: "user_monitor_failed".into(),
                    message: self.redact(&e),
                });
            }
            if client.stopped() {
                sink(SessionEvent::SessionEnded {
                    reason: "stopped".into(),
                });
                return;
            }

            match client.pump(Duration::from_millis(40)) {
                Ok(Some(event)) => match event {
                    BrainEvent::Label(l) => {
                        let (origin, scale) = self.overlay.monitor_geometry();
                        self.overlay.emit_delta(OverlayDelta::Companion {
                            visible: !matches!(l.label.as_str(), "Listening" | "Idle" | "Paused"),
                            status: l.label.clone(),
                            x: None,
                            y: None,
                            monitor_origin: origin,
                            scale,
                        });
                        sink(SessionEvent::LabelUpdated {
                            label: l.label,
                            detail: l.detail,
                        });
                    }
                    BrainEvent::SafetyStarted(s) => {
                        if let Some(t) = s.target {
                            let (origin, scale) = self.overlay.monitor_geometry();
                            self.overlay.emit_delta(OverlayDelta::Companion {
                                visible: true,
                                status: "Working".into(),
                                x: Some(t.x),
                                y: Some(t.y),
                                monitor_origin: origin,
                                scale,
                            });
                        }
                    }
                    BrainEvent::SafetyFinished(s) if s.withdrawn == Some(true) => {
                        let (origin, scale) = self.overlay.monitor_geometry();
                        self.overlay.emit_delta(OverlayDelta::Companion {
                            visible: true,
                            status: "Thinking".into(),
                            x: None,
                            y: None,
                            monitor_origin: origin,
                            scale,
                        });
                    }
                    BrainEvent::InkDraw(d) => {
                        let (origin, scale) = self.overlay.monitor_geometry();
                        self.overlay.emit_delta(OverlayDelta::InkDraw {
                            shape: d.shape,
                            params: d.params,
                            color: d.color,
                            ttl_ms: d.ttl_ms,
                            monitor_origin: origin,
                            scale,
                        });
                    }
                    BrainEvent::Commands(batch) => {
                        for cmd in batch.cmds {
                            sink(SessionEvent::StepQueued {
                                cmd_id: cmd.cmd_id,
                                line: cmd.line,
                            });
                        }
                    }
                    BrainEvent::Say(s) => {
                        if tts_enabled && !live {
                            voice.tts.speak(&s.text);
                        }
                        sink(SessionEvent::Say { text: s.text });
                    }
                    BrainEvent::LiveState(s) => {
                        let redacted_err = s.error.as_deref().map(|e| self.redact(e));
                        sink(SessionEvent::LiveState {
                            on: s.on,
                            provider: s.provider,
                            error: redacted_err.clone(),
                        });
                        if live && !s.on && let Some(err) = redacted_err {
                            sink(SessionEvent::Error {
                                code: "live_error".into(),
                                message: err,
                            });
                            let _ = client.stop_session();
                        }
                    }
                    BrainEvent::LiveTranscript(t) => {
                        let is_final = t.is_final.unwrap_or(false);
                        let stop_spoken = t.role == "user" && is_final && audio::is_spoken_stop(&t.text);
                        sink(SessionEvent::LiveTranscript {
                            role: t.role,
                            text: t.text,
                            is_final,
                        });
                        if stop_spoken {
                            voice.interrupt_output();
                            if live {
                                let _ = client.send_live_stop();
                            }
                            let _ = client.stop_session();
                        }
                    }
                    BrainEvent::LiveActivity(a) => {
                        if a.interrupted == Some(true) || (a.who == "user" && a.active) {
                            voice.interrupt_output();
                        }
                    }
                    BrainEvent::Error(e) => {
                        let fatal = matches!(e.code.as_str(), "missing_key" | "dry_run_only");
                        let msg = self.redact(&e.message);
                        if e.speech_fallback == Some(true) {
                            sink(SessionEvent::SpeechFallbackNotice {
                                message: format!(
                                    "Speech-to-text unavailable on the current brain ({msg}). Install an on-device speech model in Settings -> Voice."
                                ),
                            });
                        }
                        sink(SessionEvent::Error {
                            code: e.code,
                            message: msg.clone(),
                        });
                        if fatal {
                            sink(SessionEvent::SessionEnded { reason: msg });
                            return;
                        }
                    }
                    BrainEvent::TaskUpdated(t) => {
                        let state = t.state.clone();
                        sink(SessionEvent::TaskUpdated {
                            task_id: t.task_id.to_string(),
                            state: state.clone(),
                            title: t.title,
                        });
                        if matches!(state.as_str(), "done" | "stopped") {
                            for pcm in client.take_voice_out() {
                if let Some(pb) = &voice.playback {
                    pb.push_24khz_pcm16(&pcm);
                }
            }

            for draw in client.take_pending_draws() {
                                self.emit_resolved_draw(draw);
                            }
                            flush_results(&client, &mut seen_results, &self.active_secrets, &mut sink);
                            let (origin, scale) = self.overlay.monitor_geometry();
                            self.overlay.emit_delta(OverlayDelta::Companion {
                                visible: false,
                                status: "Idle".into(),
                                x: None,
                                y: None,
                                monitor_origin: origin,
                                scale,
                            });
                            sink(SessionEvent::SessionEnded { reason: state });
                            return;
                        }
                    }
                    _ => {}
                },
                Ok(None) => {}
                Err(e) => {
                    let msg = self.redact(&e);
                    sink(SessionEvent::Error {
                        code: "session_error".into(),
                        message: msg.clone(),
                    });
                    sink(SessionEvent::SessionEnded { reason: msg });
                    return;
                }
            }

            for pcm in client.take_voice_out() {
                if let Some(pb) = &voice.playback {
                    pb.push_24khz_pcm16(&pcm);
                }
            }

            for draw in client.take_pending_draws() {
                self.emit_resolved_draw(draw);
            }

            for req in client.take_pending_confirms() {
                let crop_key = self.stage_confirm_crop(&client, req.cmd_id.as_deref(), &req.confirm_id);
                sink(SessionEvent::ConfirmRequest {
                    confirm_id: req.confirm_id,
                    cmd_id: req.cmd_id,
                    summary: self.redact(&req.summary),
                    countdown_s: req.countdown_s,
                    crop_key,
                });
            }

            flush_results(&client, &mut seen_results, &self.active_secrets, &mut sink);

            if last_frame.elapsed() >= Duration::from_secs(1) {
                if let Err(e) = client.capture_once() {
                    sink(SessionEvent::Error {
                        code: "capture_failed".into(),
                        message: self.redact(&e),
                    });
                }
                last_frame = Instant::now();
            }
        }
    }
}

fn flush_results(
    client: &Client<WsTransport>,
    seen: &mut usize,
    active_secrets: &[String],
    sink: &mut EventSink,
) {
    while *seen < client.results.len() {
        let r = &client.results[*seen];
        let via = r
            .observed
            .as_ref()
            .and_then(|v| v.get("via"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        sink(SessionEvent::StepFinished {
            cmd_id: r.cmd_id.clone(),
            ok: r.ok,
            error: r.error.as_deref().map(|e| secrets::redact(e, active_secrets)),
            via,
        });
        *seen += 1;
    }
}

impl SessionWorker {
    pub fn spawn(crops: CropStore, overlay: Arc<dyn OverlayRenderer>) -> Result<Self, String> {
        Self::spawn_with_options(None, crops, overlay, true)
    }

    pub fn spawn_with_options(
        state_path: Option<PathBuf>,
        crops: CropStore,
        overlay: Arc<dyn OverlayRenderer>,
        install_hooks: bool,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();

        let handle = std::thread::Builder::new()
            .name("freefall-session-worker".into())
            .spawn(move || {
                let init_res = freefall_windows::win::init();
                let ok = init_res.is_ok();
                let _ = init_tx.send(init_res);
                if !ok {
                    return;
                }

                let mut rt = WorkerRuntime::new(state_path, crops, overlay, install_hooks);
                loop {
                    match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(msg) => match msg {
                            WorkerMsg::Ping(reply) => {
                                let probe = audio::probe_default_input();
                                let _ = reply.send(Ok(SessionWorkerStatus {
                                    com_initialized_mta: true,
                                    audio_input_available: probe.input_available,
                                    audio_device_name: probe.device_name,
                                    brain_reachable: rt.probe_current_brain(),
                                    hooks_installed: rt.monitor.is_some(),
                                }));
                            }
                            WorkerMsg::GetConsent(reply) => {
                                let _ = reply.send(rt.consent.clone());
                            }
                            WorkerMsg::AcceptConsent { recipients, reply } => {
                                rt.consent.accepted = true;
                                rt.consent.recipients = recipients;
                                let res = rt.persist().map(|()| rt.consent.clone());
                                let _ = reply.send(res);
                            }
                            WorkerMsg::GetSettings(reply) => {
                                let _ = reply.send(rt.settings.clone());
                            }
                            WorkerMsg::UpdateSettings { settings, reply } => {
                                let _ = reply.send(rt.apply_settings(settings));
                            }
                            WorkerMsg::CompleteOnboarding(reply) => {
                                rt.consent.accepted = true;
                                if rt.consent.recipients.is_empty() {
                                    rt.consent.recipients = vec![rt.settings.provider_spec.clone()];
                                }
                                rt.settings.onboarded = true;
                                let _ = reply.send(rt.persist().map(|()| rt.settings.clone()));
                            }
                            WorkerMsg::ExportDiagnostics { doctor_output, reply } => {
                                let recent: Vec<String> = rt.recent_events.iter().cloned().collect();
                                let _ = reply.send(settings::format_redacted_diagnostics(
                                    &rt.settings,
                                    &doctor_output,
                                    &recent,
                                    &rt.active_secrets,
                                ));
                            }
                            WorkerMsg::StartTask { request, sink, reply } => {
                                if !rt.consent.accepted {
                                    let _ = reply.send(Err(
                                        "First-frame consent must be accepted before starting a session.".into(),
                                    ));
                                    continue;
                                }
                                let _ = reply.send(Ok(()));
                                rt.run_task(request, sink, &rx);
                            }
                            WorkerMsg::SetMicActive(active) => {
                                rt.gui_mic_active = active;
                            }
                            WorkerMsg::SetPttListener(cb) => {
                                rt.ptt_listener = Some(cb);
                            }
                            WorkerMsg::ClearOverlay => {
                                if rt.overlay.has_visible_drawings() {
                                    rt.overlay.emit_delta(OverlayDelta::ClearAll);
                                }
                            }
                            WorkerMsg::ReplyConfirm { .. } | WorkerMsg::StopTask => {}
                            WorkerMsg::Shutdown => break,
                        },
                        Err(RecvTimeoutError::Timeout) => {
                            rt.poll_hw_ptt_edge();
                            // Single-Esc when idle: clear active overlay drawings only when visible.
                            if let Some(mon) = &rt.monitor
                                && mon.take_escape_presses() > 0
                                && rt.overlay.has_visible_drawings()
                            {
                                rt.overlay.emit_delta(OverlayDelta::ClearAll);
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|e| format!("failed to spawn session worker: {e}"))?;

        init_rx
            .recv()
            .map_err(|_| "session worker exited before COM initialization".to_string())??;

        Ok(Self {
            tx,
            handle: Some(handle),
        })
    }

    pub fn ping(&self) -> Result<SessionWorkerStatus, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(WorkerMsg::Ping(reply_tx))
            .map_err(|_| "session worker is not running".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "session worker closed before replying".to_string())?
    }

    pub fn get_consent(&self) -> Result<ConsentState, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(WorkerMsg::GetConsent(reply_tx))
            .map_err(|_| "session worker is not running".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "session worker closed before replying".to_string())
    }

    pub fn get_settings(&self) -> Result<GuiSettings, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(WorkerMsg::GetSettings(reply_tx))
            .map_err(|_| "session worker is not running".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "session worker closed before replying".to_string())
    }

    pub fn update_settings(&self, settings: GuiSettings) -> Result<GuiSettings, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(WorkerMsg::UpdateSettings {
                settings,
                reply: reply_tx,
            })
            .map_err(|_| "session worker is not running".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "session worker closed before replying".to_string())?
    }

    pub fn complete_onboarding(&self) -> Result<GuiSettings, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(WorkerMsg::CompleteOnboarding(reply_tx))
            .map_err(|_| "session worker is not running".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "session worker closed before replying".to_string())?
    }

    pub fn export_diagnostics(&self, doctor_output: String) -> Result<String, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(WorkerMsg::ExportDiagnostics {
                doctor_output,
                reply: reply_tx,
            })
            .map_err(|_| "session worker is not running".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "session worker closed before replying".to_string())
    }

    pub fn accept_consent(&self, recipients: Vec<String>) -> Result<ConsentState, String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(WorkerMsg::AcceptConsent {
                recipients,
                reply: reply_tx,
            })
            .map_err(|_| "session worker is not running".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "session worker closed before replying".to_string())?
    }

    pub fn start_task(&self, request: TaskRequest, sink: EventSink) -> Result<(), String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(WorkerMsg::StartTask {
                request,
                sink,
                reply: reply_tx,
            })
            .map_err(|_| "session worker is not running".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "session worker closed before replying".to_string())?
    }

    pub fn set_mic_active(&self, active: bool) -> Result<(), String> {
        self.tx
            .send(WorkerMsg::SetMicActive(active))
            .map_err(|_| "session worker is not running".to_string())
    }

    pub fn set_ptt_listener(&self, cb: Box<dyn FnMut(bool) + Send>) -> Result<(), String> {
        self.tx
            .send(WorkerMsg::SetPttListener(cb))
            .map_err(|_| "session worker is not running".to_string())
    }

    pub fn reply_confirm(&self, confirm_id: String, approved: bool) -> Result<(), String> {
        self.tx
            .send(WorkerMsg::ReplyConfirm { confirm_id, approved })
            .map_err(|_| "session worker is not running".to_string())
    }

    pub fn clear_overlay(&self) -> Result<(), String> {
        self.tx
            .send(WorkerMsg::ClearOverlay)
            .map_err(|_| "session worker is not running".to_string())
    }

    pub fn stop_task(&self) -> Result<(), String> {
        self.tx
            .send(WorkerMsg::StopTask)
            .map_err(|_| "session worker is not running".to_string())
    }
}

impl Drop for SessionWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(WorkerMsg::Shutdown);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay_tauri::TauriOverlayRenderer;
    use std::sync::Mutex;

    #[test]
    fn mta_worker_initializes_and_runs_fake_demo_task_after_consent() {
        let tmp = std::env::temp_dir().join(format!("freefall-gui-state-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&tmp);

        let overlay = TauriOverlayRenderer::new();
        let worker = SessionWorker::spawn_with_options(Some(tmp.clone()), CropStore::default(), overlay, false)
            .expect("MTA worker should initialize");
        let status = worker.ping().expect("ping should succeed");
        assert!(status.com_initialized_mta);

        let blocked = worker.start_task(
            TaskRequest {
                prompt: "demo".into(),
                mode: Mode::DryRun,
                live: false,
                tts_enabled: false,
                mic_device: None,
                use_fake_backends: true,
            },
            Box::new(|_| {}),
        );
        assert!(blocked.is_err());

        let accepted = worker
            .accept_consent(vec!["fake:demo (on this computer)".into()])
            .expect("accept consent");
        assert!(accepted.accepted);

        let exe = std::env::current_exe().unwrap_or_default();
        if freefall_windows::brain::dev_or_bundled_python(&exe).is_some() {
            let events: Arc<Mutex<Vec<SessionEvent>>> = Arc::new(Mutex::new(Vec::new()));
            let events_tx = events.clone();
            worker
                .start_task(
                    TaskRequest {
                        prompt: "open notes and say hello".into(),
                        mode: Mode::DryRun,
                        live: false,
                        tts_enabled: false,
                        mic_device: None,
                        use_fake_backends: true,
                    },
                    Box::new(move |ev| {
                        events_tx.lock().unwrap().push(ev);
                    }),
                )
                .expect("task should start");

            let deadline = Instant::now() + Duration::from_secs(30);
            let done = loop {
                {
                    let guard = events.lock().unwrap();
                    if guard.iter().any(|e| matches!(e, SessionEvent::SessionEnded { .. })) {
                        break true;
                    }
                }
                if Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            assert!(done, "fake:demo task did not end within 30s");
            let guard = events.lock().unwrap();
            assert!(
                guard
                    .iter()
                    .any(|e| matches!(e, SessionEvent::TaskUpdated { state, .. } if state == "done")),
                "expected done TaskUpdated, got {guard:?}"
            );
        }

        drop(worker);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn settings_update_persists_validates_ptt_and_redacts_diagnostics() {
        let tmp = std::env::temp_dir().join(format!("freefall-gui-settings-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&tmp);

        let overlay = TauriOverlayRenderer::new();
        let worker = SessionWorker::spawn_with_options(Some(tmp.clone()), CropStore::default(), overlay, false)
            .expect("MTA worker should initialize");

        let mut s = worker.get_settings().expect("get_settings");
        s.ptt_shortcut = "alt+space".into();
        assert!(worker.update_settings(s.clone()).is_err(), "alt+space must be rejected");

        s.ptt_shortcut = "ctrl+shift+f12".into();
        s.drive_consent = true;
        s.capture_mode = "private".into();
        s.private_app = Some("notepad.exe".into());
        let saved = worker.update_settings(s).expect("valid settings update");
        assert!(saved.drive_consent);
        assert_eq!(saved.capture_mode, "private");
        assert_eq!(saved.private_app.as_deref(), Some("notepad.exe"));

        let onboarded = worker.complete_onboarding().expect("complete onboarding");
        assert!(onboarded.onboarded);
        assert!(worker.get_consent().expect("consent").accepted);

        let report = worker
            .export_diagnostics("doctor ok sk-proj-secret1234567890".into())
            .expect("export diagnostics");
        assert!(!report.contains("secret1234567890"));
        assert!(report.contains("notepad.exe"));

        drop(worker);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn schema_serialization_matches_ts_ipc_contract() {
        let ev = SessionEvent::MicLevel {
            level: 0.25,
            active: true,
        };
        let v = serde_json::to_value(&ev).expect("serialize SessionEvent");
        assert_eq!(v["type"], "micLevel");
        assert_eq!(v["active"], true);

        let fallback = SessionEvent::SpeechFallbackNotice {
            message: "install local model".into(),
        };
        let fv = serde_json::to_value(&fallback).expect("serialize fallback");
        assert_eq!(fv["type"], "speechFallbackNotice");

        let delta = OverlayDelta::Draw {
            id: "d1".into(),
            shape: "box".into(),
            rect: Some([10.0, 20.0, 100.0, 40.0]),
            points: vec![],
            anchor: None,
            step: Some(1),
            text: Some("Here".into()),
            color: Some("#ff0000".into()),
            keep: false,
            icon: None,
            width: None,
            speed: None,
            straight: false,
            monitor_origin: [0.0, 0.0],
            scale: 1.5,
        };
        let dv = serde_json::to_value(&delta).expect("serialize OverlayDelta");
        assert_eq!(dv["type"], "draw");
        assert_eq!(dv["monitorOrigin"][0], 0.0);
        assert_eq!(dv["scale"], 1.5);
    }
}
