//! GUI preferences, Windows Credential Manager API key management, Private Mode
//! window discovery, manual `freefall doctor` execution, and redacted diagnostics.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use freefall_windows::brain;
use freefall_windows::hooks::PttChord;
use freefall_windows::secrets;
use freefall_windows::win::probe;
use freefall_windows::winlist;
use serde::{Deserialize, Serialize};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const KNOWN_KEY_ENVS: [&str; 6] = [
    "GEMINI_API_KEY",
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "OPENROUTER_API_KEY",
    "DEEPSEEK_API_KEY",
    "GOOGLE_API_KEY",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct GuiSettings {
    pub provider_spec: String,
    pub decider: String,
    pub stt: Option<String>,
    pub ptt_shortcut: String,
    pub mic_device: Option<String>,
    pub tts_enabled: bool,
    pub live_enabled: bool,
    pub capture_mode: String,
    pub private_app: Option<String>,
    pub drive_consent: bool,
    pub onboarded: bool,
}

impl Default for GuiSettings {
    fn default() -> Self {
        Self {
            provider_spec: "fake:demo".into(),
            decider: "local".into(),
            stt: None,
            ptt_shortcut: "ctrl+shift+space".into(),
            mic_device: None,
            tts_enabled: false,
            live_enabled: false,
            capture_mode: "fullscreen".into(),
            private_app: None,
            drive_consent: false,
            onboarded: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyStatus {
    pub env_var: String,
    pub configured: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunningWindow {
    pub pid: u32,
    pub exe_name: String,
    pub title: String,
}

pub fn validate_ptt_shortcut(shortcut: &str) -> Result<PttChord, String> {
    PttChord::parse(shortcut)
}

pub fn format_redacted_diagnostics(
    settings: &GuiSettings,
    doctor_output: &str,
    recent_events: &[String],
    secrets: &[String],
) -> String {
    let settings_json = serde_json::to_string_pretty(settings).unwrap_or_else(|_| "{}".into());
    let mut out = String::new();
    out.push_str("=== Freefall Windows Diagnostics ===\n\n");
    out.push_str("Settings:\n");
    out.push_str(&settings_json);
    out.push_str("\n\nDoctor:\n");
    if doctor_output.trim().is_empty() {
        out.push_str("(not run)");
    } else {
        out.push_str(doctor_output.trim());
    }
    out.push_str("\n\nRecent Session Events:\n");
    if recent_events.is_empty() {
        out.push_str("(none)");
    } else {
        for line in recent_events {
            out.push_str("- ");
            out.push_str(line);
            out.push('\n');
        }
    }
    secrets::redact(&out, secrets)
}

pub fn list_api_key_statuses() -> Vec<ApiKeyStatus> {
    KNOWN_KEY_ENVS
        .iter()
        .map(|env_var| ApiKeyStatus {
            env_var: (*env_var).to_string(),
            configured: secrets::read_secret(env_var).map(|v| v.is_some()).unwrap_or(false),
        })
        .collect()
}

pub fn load_api_keys() -> BTreeMap<String, String> {
    let mut keys = BTreeMap::new();
    for env_var in KNOWN_KEY_ENVS {
        if let Ok(Some(val)) = secrets::read_secret(env_var)
            && !val.trim().is_empty()
        {
            keys.insert(env_var.to_string(), val);
        }
    }
    keys
}

pub fn save_api_key(env_var: &str, value: &str) -> Result<(), String> {
    if !KNOWN_KEY_ENVS.contains(&env_var) {
        return Err(format!("unsupported API key variable: {env_var}"));
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("API key value cannot be empty".into());
    }
    secrets::save_secret(env_var, trimmed)
}

pub fn delete_api_key(env_var: &str) -> Result<(), String> {
    if !KNOWN_KEY_ENVS.contains(&env_var) {
        return Err(format!("unsupported API key variable: {env_var}"));
    }
    secrets::delete_secret(env_var)
}

pub fn list_visible_windows() -> Vec<RunningWindow> {
    let my_pid = std::process::id();
    let raw = probe::raw_windows();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for w in raw {
        if !w.visible || w.cloaked || w.pid == 0 || w.pid == my_pid {
            continue;
        }
        if winlist::is_shell_window(&w.class) {
            continue;
        }
        let target_pid = w
            .hosted
            .iter()
            .find(|(cls, _, _)| cls == winlist::CORE_WINDOW_CLASS)
            .map(|(_, pid, _)| *pid)
            .unwrap_or(w.pid);
        let Some(img) = probe::image_path(target_pid) else {
            continue;
        };
        let Some(exe_name) = Path::new(&img).file_name().and_then(|s| s.to_str()).map(str::to_string) else {
            continue;
        };
        if exe_name.eq_ignore_ascii_case("ApplicationFrameHost.exe")
            || exe_name.eq_ignore_ascii_case("freefall-gui.exe")
        {
            continue;
        }
        let title = probe::title(w.hwnd);
        if title.trim().is_empty() {
            continue;
        }
        let key = (target_pid, exe_name.to_ascii_lowercase());
        if seen.insert(key) {
            out.push(RunningWindow {
                pid: target_pid,
                exe_name,
                title,
            });
        }
    }
    out
}

pub fn run_doctor(ping: bool, stt: Option<&str>) -> Result<String, String> {
    let exe = std::env::current_exe().unwrap_or_default();
    let py = brain::dev_or_bundled_python(&exe)
        .ok_or_else(|| "no bundled or configured Freefall Python interpreter found".to_string())?;
    let keys = load_api_keys();
    let secret_vals: Vec<String> = keys.values().cloned().collect();
    let (removed, set_env) = brain::gui_child_env(std::env::vars().map(|(k, _)| k), &keys, None);

    let mut cmd = Command::new(py);
    cmd.args(["-I", "-B", "-u", "-m", "freefall.cli", "doctor"]);
    if ping {
        cmd.arg("--ping");
    }
    if let Some(s) = stt.filter(|v| !v.trim().is_empty()) {
        cmd.args(["--stt", s]);
    }
    for k in removed {
        cmd.env_remove(k);
    }
    for (k, v) in set_env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().map_err(|e| format!("run doctor: {e}"))?;
    let mut combined = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !stderr.trim().is_empty() {
        combined.push('\n');
        combined.push_str(stderr.trim());
    }
    Ok(secrets::redact(combined.trim(), &secret_vals))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_defaults() {
        let json = r#"{"providerSpec":"openrouter:openai/gpt-4o","captureMode":"private"}"#;
        let parsed: GuiSettings = serde_json::from_str(json).expect("deserialize");
        assert_eq!(parsed.provider_spec, "openrouter:openai/gpt-4o");
        assert_eq!(parsed.capture_mode, "private");
        assert_eq!(parsed.decider, "local");
        assert_eq!(parsed.ptt_shortcut, "ctrl+shift+space");
        assert!(!parsed.drive_consent);
        assert!(!parsed.onboarded);
    }

    #[test]
    fn validate_ptt_shortcut_rejects_alt_space_and_accepts_ctrl_shift_space() {
        assert!(validate_ptt_shortcut("ctrl+shift+space").is_ok());
        assert!(validate_ptt_shortcut("alt+space").is_err());
    }

    #[test]
    fn diagnostics_redacts_api_keys_and_bearer_tokens() {
        let settings = GuiSettings::default();
        let secret = "sk-or-v1-secret1234567890abcdef".to_string();
        let report = format_redacted_diagnostics(
            &settings,
            &format!("key={secret} Bearer tok_abcdef12345"),
            &["started session with sk-proj-9988776655443322".into()],
            &[secret],
        );
        assert!(!report.contains("secret1234567890abcdef"));
        assert!(!report.contains("tok_abcdef12345"));
        assert!(!report.contains("9988776655443322"));
        assert!(report.contains("providerSpec"));
    }
}
