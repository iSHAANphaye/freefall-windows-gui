//! On-device speech-to-text model management (`freefall speech-model status|install|remove`)
//! and VC++ Redistributable (`MSVCP140.dll`) detection for `onnxruntime`.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use freefall_windows::brain;
use serde::Serialize;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const LOCAL_SPEECH_MODELS: [&str; 4] = [
    "parakeet:v3",
    "canary:180m-flash",
    "whisper:small",
    "whisper:turbo",
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpeechModelEntry {
    pub spec: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpeechModelInventory {
    pub python_supported: bool,
    pub runtime_available: bool,
    pub msvcp140_present: bool,
    pub models: Vec<SpeechModelEntry>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SpeechInstallLine {
    Progress { value: f64 },
    Ready,
    Error { message: String },
}

pub fn is_msvcp140_present() -> bool {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join("msvcp140.dll").is_file()
    {
        return true;
    }
    if let Some(sys_root) = std::env::var_os("SystemRoot")
        && PathBuf::from(sys_root)
            .join("System32")
            .join("msvcp140.dll")
            .is_file()
    {
        return true;
    }
    false
}

pub fn parse_speech_status(output: &str, msvcp140_present: bool) -> SpeechModelInventory {
    let mut python_supported = true;
    let mut runtime_available = true;
    let mut models = Vec::new();

    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line == "unavailable" {
            python_supported = false;
            runtime_available = false;
            continue;
        }
        if line == "needs-runtime" {
            runtime_available = false;
            continue;
        }
        if let Some((spec, status)) = line.split_once(' ') {
            let status_clean = status.trim();
            if matches!(status_clean, "ready" | "missing") {
                models.push(SpeechModelEntry {
                    spec: spec.trim().to_string(),
                    status: status_clean.to_string(),
                });
            }
        }
    }

    SpeechModelInventory {
        python_supported,
        runtime_available,
        msvcp140_present,
        models,
    }
}

pub fn parse_install_line(line: &str) -> Option<SpeechInstallLine> {
    let trimmed = line.trim();
    if trimmed == "ready" {
        return Some(SpeechInstallLine::Ready);
    }
    if let Some(rest) = trimmed.strip_prefix("progress ") {
        let value = rest.trim().parse::<f64>().ok()?;
        return Some(SpeechInstallLine::Progress { value });
    }
    if let Some(rest) = trimmed.strip_prefix("error ") {
        return Some(SpeechInstallLine::Error {
            message: rest.trim().to_string(),
        });
    }
    None
}

fn speech_python_command(args: &[&str]) -> Result<Command, String> {
    let exe = std::env::current_exe().unwrap_or_default();
    let py = brain::dev_or_bundled_python(&exe)
        .ok_or_else(|| "no bundled or configured Freefall Python interpreter found".to_string())?;
    let mut cmd = Command::new(py);
    cmd.args(["-I", "-B", "-u", "-m", "freefall.cli", "speech-model"])
        .args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    Ok(cmd)
}

pub fn run_status() -> Result<SpeechModelInventory, String> {
    let out = speech_python_command(&["status"])?
        .output()
        .map_err(|e| format!("run speech-model status: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("speech-model status failed: {}", err.trim()));
    }
    let msvcp = is_msvcp140_present();
    let mut inv = parse_speech_status(&text, msvcp);
    if inv.models.is_empty() && inv.python_supported {
        inv.models = LOCAL_SPEECH_MODELS
            .iter()
            .map(|spec| SpeechModelEntry {
                spec: (*spec).to_string(),
                status: "missing".to_string(),
            })
            .collect();
    }
    Ok(inv)
}

pub fn run_remove(model: &str) -> Result<(), String> {
    if !LOCAL_SPEECH_MODELS.contains(&model) {
        return Err(format!("unknown local speech model: {model}"));
    }
    let out = speech_python_command(&["remove", model])?
        .output()
        .map_err(|e| format!("run speech-model remove: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(msg) = line.trim().strip_prefix("error ") {
            return Err(msg.to_string());
        }
    }
    if !out.status.success() {
        return Err("failed to remove speech model".into());
    }
    Ok(())
}

pub fn run_install(
    model: &str,
    cancel: &AtomicBool,
    mut on_line: impl FnMut(SpeechInstallLine),
) -> Result<(), String> {
    if !LOCAL_SPEECH_MODELS.contains(&model) {
        return Err(format!("unknown local speech model: {model}"));
    }
    let mut child = speech_python_command(&["install", model])?
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn speech-model install: {e}"))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "missing stdout from speech-model install".to_string())?;
    let reader = BufReader::new(stdout);
    let mut last_error: Option<String> = None;

    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("speech model download cancelled".into());
        }
        let Ok(raw) = line else {
            break;
        };
        if let Some(parsed) = parse_install_line(&raw) {
            if let SpeechInstallLine::Error { ref message } = parsed {
                last_error = Some(message.clone());
            }
            on_line(parsed);
        }
    }

    let status = child.wait().map_err(|e| format!("wait install: {e}"))?;
    if !status.success() {
        return Err(last_error.unwrap_or_else(|| "speech model install failed".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_speech_model_status_lines() {
        let out = "parakeet:v3 ready\ncanary:180m-flash missing\nwhisper:small ready\nwhisper:turbo missing\n";
        let inv = parse_speech_status(out, true);
        assert!(inv.python_supported);
        assert!(inv.runtime_available);
        assert!(inv.msvcp140_present);
        assert_eq!(inv.models.len(), 4);
        assert_eq!(inv.models[0].status, "ready");
        assert_eq!(inv.models[1].status, "missing");

        let need_rt = parse_speech_status("needs-runtime\nparakeet:v3 missing\n", false);
        assert!(need_rt.python_supported);
        assert!(!need_rt.runtime_available);
        assert!(!need_rt.msvcp140_present);
    }

    #[test]
    fn parses_speech_model_install_progress_and_terminal_lines() {
        assert_eq!(
            parse_install_line("progress 0.42"),
            Some(SpeechInstallLine::Progress { value: 0.42 })
        );
        assert_eq!(parse_install_line("ready"), Some(SpeechInstallLine::Ready));
        assert_eq!(
            parse_install_line("error checksum mismatch"),
            Some(SpeechInstallLine::Error {
                message: "checksum mismatch".into()
            })
        );
    }
}
