//! 24 kHz mono PCM16 LE audio capture/playback (`cpal` WASAPI), RMS VU metering,
//! OneCore/SAPI local TTS, and Live-mode barge-in / spoken-stop detection.

use std::collections::VecDeque;
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use serde::Serialize;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const TARGET_SAMPLE_RATE: u32 = 24_000;

#[derive(Debug, Clone)]
pub struct AudioProbe {
    pub input_available: bool,
    pub device_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceEntry {
    pub name: String,
    pub is_default: bool,
}

pub fn probe_default_input() -> AudioProbe {
    let host = cpal::default_host();
    match host.default_input_device() {
        Some(dev) => {
            let name = dev.description().ok().map(|d| d.name().to_string());
            AudioProbe {
                input_available: true,
                device_name: name,
            }
        }
        None => AudioProbe {
            input_available: false,
            device_name: None,
        },
    }
}

pub fn list_input_devices() -> Vec<AudioDeviceEntry> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()));
    let Ok(devs) = host.input_devices() else {
        return Vec::new();
    };
    devs.filter_map(|d| {
        let name = d.description().ok()?.name().to_string();
        let is_default = default_name.as_deref() == Some(name.as_str());
        Some(AudioDeviceEntry { name, is_default })
    })
    .collect()
}

pub fn resample_to_24khz_mono_pcm16(input: &[f32], src_rate: u32, channels: usize) -> (Vec<u8>, f32) {
    if src_rate == 0 || channels == 0 || input.len() < channels {
        return (Vec::new(), 0.0);
    }
    let src_frames = input.len() / channels;
    let inv_ch = 1.0 / channels as f32;
    let mut mono = Vec::with_capacity(src_frames);
    for frame in input.chunks_exact(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum * inv_ch);
    }

    let dst_frames = ((src_frames as u64 * TARGET_SAMPLE_RATE as u64) / src_rate as u64) as usize;
    if dst_frames == 0 {
        return (Vec::new(), 0.0);
    }

    let ratio = src_rate as f64 / TARGET_SAMPLE_RATE as f64;
    let mut pcm = Vec::with_capacity(dst_frames * 2);
    let mut sum_sq = 0.0_f64;

    for i in 0..dst_frames {
        let sample = if src_rate == TARGET_SAMPLE_RATE {
            mono[i]
        } else {
            let pos = i as f64 * ratio;
            let idx0 = (pos.floor() as usize).min(src_frames - 1);
            let idx1 = (idx0 + 1).min(src_frames - 1);
            let frac = (pos - idx0 as f64) as f32;
            mono[idx0] + (mono[idx1] - mono[idx0]) * frac
        };
        let clamped = sample.clamp(-1.0, 1.0);
        sum_sq += (clamped as f64) * (clamped as f64);
        let q = (clamped * 32767.0).round() as i16;
        pcm.extend_from_slice(&q.to_le_bytes());
    }

    let rms = (sum_sq / dst_frames as f64).sqrt().clamp(0.0, 1.0) as f32;
    (pcm, rms)
}

pub fn resample_24khz_pcm16_to_device(pcm16: &[u8], dst_rate: u32, dst_channels: usize) -> Vec<f32> {
    if dst_rate == 0 || dst_channels == 0 || pcm16.len() < 2 {
        return Vec::new();
    }
    let src_frames = pcm16.len() / 2;
    let mut mono = Vec::with_capacity(src_frames);
    for pair in pcm16.chunks_exact(2) {
        let s = i16::from_le_bytes([pair[0], pair[1]]);
        mono.push((s as f32) / 32768.0);
    }

    let dst_frames = ((src_frames as u64 * dst_rate as u64) / TARGET_SAMPLE_RATE as u64) as usize;
    if dst_frames == 0 {
        return Vec::new();
    }

    let ratio = TARGET_SAMPLE_RATE as f64 / dst_rate as f64;
    let mut out = Vec::with_capacity(dst_frames * dst_channels);
    for i in 0..dst_frames {
        let sample = if dst_rate == TARGET_SAMPLE_RATE {
            mono[i]
        } else {
            let pos = (i as f64 * ratio).min((src_frames - 1) as f64);
            let idx0 = (pos.floor() as usize).min(src_frames - 1);
            let idx1 = (idx0 + 1).min(src_frames - 1);
            let frac = (pos - idx0 as f64) as f32;
            mono[idx0] + (mono[idx1] - mono[idx0]) * frac
        };
        for _ in 0..dst_channels {
            out.push(sample);
        }
    }
    out
}

pub fn is_spoken_stop(transcript: &str) -> bool {
    transcript
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| matches!(word.to_ascii_lowercase().as_str(), "stop" | "cancel" | "abort" | "quit"))
}

pub struct AudioCapture {
    _stream: Stream,
}

impl AudioCapture {
    pub fn start(
        preferred_device: Option<&str>,
        mut on_chunk: impl FnMut(Vec<u8>, f32) + Send + 'static,
    ) -> Result<Self, String> {
        let host = cpal::default_host();
        let dev = preferred_device
            .and_then(|wanted| {
                host.input_devices().ok()?.find(|d| {
                    d.description()
                        .ok()
                        .map(|desc| desc.name() == wanted)
                        .unwrap_or(false)
                })
            })
            .or_else(|| host.default_input_device())
            .ok_or_else(|| "no audio input device available".to_string())?;

        let supported = dev
            .default_input_config()
            .map_err(|e| format!("default input config: {e}"))?;
        let sample_format = supported.sample_format();
        let cfg: StreamConfig = supported.into();
        let src_rate = cfg.sample_rate;
        let channels = cfg.channels as usize;

        let stream = match sample_format {
            SampleFormat::F32 => dev.build_input_stream(
                cfg,
                move |data: &[f32], _| {
                    let (pcm, rms) = resample_to_24khz_mono_pcm16(data, src_rate, channels);
                    if !pcm.is_empty() {
                        on_chunk(pcm, rms);
                    }
                },
                |_| {},
                None,
            ),
            SampleFormat::I16 => dev.build_input_stream(
                cfg,
                move |data: &[i16], _| {
                    let floats: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                    let (pcm, rms) = resample_to_24khz_mono_pcm16(&floats, src_rate, channels);
                    if !pcm.is_empty() {
                        on_chunk(pcm, rms);
                    }
                },
                |_| {},
                None,
            ),
            SampleFormat::U16 => dev.build_input_stream(
                cfg,
                move |data: &[u16], _| {
                    let floats: Vec<f32> = data.iter().map(|&s| (s as f32 - 32768.0) / 32768.0).collect();
                    let (pcm, rms) = resample_to_24khz_mono_pcm16(&floats, src_rate, channels);
                    if !pcm.is_empty() {
                        on_chunk(pcm, rms);
                    }
                },
                |_| {},
                None,
            ),
            other => return Err(format!("unsupported input sample format: {other:?}")),
        }
        .map_err(|e| format!("build input stream: {e}"))?;

        stream.play().map_err(|e| format!("play input stream: {e}"))?;
        Ok(Self { _stream: stream })
    }
}

pub struct AudioPlayback {
    _stream: Stream,
    queue: Arc<Mutex<VecDeque<f32>>>,
    dst_rate: u32,
    dst_channels: usize,
}

impl AudioPlayback {
    pub fn open() -> Result<Self, String> {
        let host = cpal::default_host();
        let dev = host
            .default_output_device()
            .ok_or_else(|| "no audio output device available".to_string())?;
        let supported = dev
            .default_output_config()
            .map_err(|e| format!("default output config: {e}"))?;
        let sample_format = supported.sample_format();
        let cfg: StreamConfig = supported.into();
        let dst_rate = cfg.sample_rate;
        let dst_channels = cfg.channels as usize;

        let queue = Arc::new(Mutex::new(VecDeque::<f32>::new()));
        let q_cb = Arc::clone(&queue);

        let stream = match sample_format {
            SampleFormat::F32 => dev.build_output_stream(
                cfg,
                move |out: &mut [f32], _| {
                    let mut guard = q_cb.lock().unwrap_or_else(|e| e.into_inner());
                    for slot in out.iter_mut() {
                        *slot = guard.pop_front().unwrap_or(0.0);
                    }
                },
                |_| {},
                None,
            ),
            SampleFormat::I16 => dev.build_output_stream(
                cfg,
                move |out: &mut [i16], _| {
                    let mut guard = q_cb.lock().unwrap_or_else(|e| e.into_inner());
                    for slot in out.iter_mut() {
                        let s = guard.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
                        *slot = (s * 32767.0).round() as i16;
                    }
                },
                |_| {},
                None,
            ),
            SampleFormat::U16 => dev.build_output_stream(
                cfg,
                move |out: &mut [u16], _| {
                    let mut guard = q_cb.lock().unwrap_or_else(|e| e.into_inner());
                    for slot in out.iter_mut() {
                        let s = guard.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
                        *slot = ((s * 32767.0).round() + 32768.0).clamp(0.0, 65535.0) as u16;
                    }
                },
                |_| {},
                None,
            ),
            other => return Err(format!("unsupported output sample format: {other:?}")),
        }
        .map_err(|e| format!("build output stream: {e}"))?;

        stream.play().map_err(|e| format!("play output stream: {e}"))?;
        Ok(Self {
            _stream: stream,
            queue,
            dst_rate,
            dst_channels,
        })
    }

    pub fn push_24khz_pcm16(&self, pcm16: &[u8]) {
        let samples = resample_24khz_pcm16_to_device(pcm16, self.dst_rate, self.dst_channels);
        if samples.is_empty() {
            return;
        }
        let mut guard = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        guard.extend(samples);
    }

    pub fn interrupt(&self) {
        let mut guard = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        guard.clear();
    }

    pub fn is_playing(&self) -> bool {
        let guard = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        !guard.is_empty()
    }
}

#[derive(Default)]
pub struct LocalTts {
    child: Option<Child>,
}

impl LocalTts {
    pub fn speak(&mut self, text: &str) {
        self.stop();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        #[cfg(windows)]
        {
            let script = "Add-Type -AssemblyName System.Speech; \
                $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
                $t = [Console]::In.ReadToEnd(); \
                if ($t) { $s.Speak($t) }";
            let mut cmd = Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if let Ok(mut child) = cmd.spawn() {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(trimmed.as_bytes());
                }
                self.child = Some(child);
            }
        }
    }

    pub fn is_speaking(&mut self) -> bool {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => {
                    self.child = None;
                    false
                }
                Ok(None) => true,
            }
        } else {
            false
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for LocalTts {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_48khz_stereo_to_24khz_mono_pcm16_le_and_computes_rms() {
        // 48 frames at 48 kHz stereo (96 floats) => 24 frames at 24 kHz mono (48 bytes).
        let input: Vec<f32> = (0..96).map(|_| 0.5_f32).collect();
        let (pcm, rms) = resample_to_24khz_mono_pcm16(&input, 48_000, 2);
        assert_eq!(pcm.len(), 48);
        assert!((rms - 0.5).abs() < 0.01);
        let sample0 = i16::from_le_bytes([pcm[0], pcm[1]]);
        assert!((sample0 - 16383).abs() <= 2);
    }

    #[test]
    fn resamples_24khz_pcm16_to_48khz_stereo_f32() {
        let mut pcm = Vec::new();
        for _ in 0..10 {
            pcm.extend_from_slice(&16384_i16.to_le_bytes());
        }
        let out = resample_24khz_pcm16_to_device(&pcm, 48_000, 2);
        assert_eq!(out.len(), 40);
        assert!((out[0] - 0.5).abs() < 0.01);
    }

    #[test]
    fn detects_spoken_stop_word_boundaries() {
        assert!(is_spoken_stop("stop"));
        assert!(is_spoken_stop("Freefall, stop!"));
        assert!(!is_spoken_stop("stopgap measure"));
    }
}
