import { useEffect, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  ApiKeyStatus,
  AudioDeviceEntry,
  GuiSettings,
  RunningWindow,
  SpeechInstallLine,
  SpeechModelInventory,
} from "../../ipc/types";

type TabId = "models" | "voice" | "privacy" | "safety" | "diagnostics";

const TABS: { id: TabId; label: string }[] = [
  { id: "models", label: "Models" },
  { id: "voice", label: "Voice" },
  { id: "privacy", label: "Privacy" },
  { id: "safety", label: "Safety" },
  { id: "diagnostics", label: "Diagnostics" },
];

const PROVIDER_PRESETS = [
  { spec: "fake:demo", label: "Offline Demo (fake:demo — no API key)" },
  { spec: "openrouter:openai/gpt-4o", label: "OpenRouter • GPT-4o" },
  { spec: "gemini-computer-use:gemini-3.5-flash-lite", label: "Gemini Computer Use" },
  { spec: "openai:gpt-4o", label: "OpenAI • GPT-4o" },
  { spec: "anthropic:claude-sonnet-4-20250514", label: "Anthropic • Claude Sonnet" },
];

const DECIDER_PRESETS = [
  { spec: "local", label: "Local Heuristics (offline, no key)" },
  { spec: "gemini-decision:gemini-decision-2", label: "Gemini Decisions API (gemini-decision-2)" },
  { spec: "openai:gpt-6-luna", label: "OpenAI Decisions API (gpt-6-luna)" },
  { spec: "structured:openrouter:google/gemini-2.5-flash", label: "OpenRouter Structured JSON (Gemini 2.5 Flash)" },
  { spec: "nemotron", label: "NVIDIA Nemotron (local vLLM/SGLang)" },
  { spec: "fake:demo", label: "Offline Demo Decider (fake:demo)" },
];

function formatShortcutLabel(spec: string): string {
  return spec
    .split("+")
    .filter(Boolean)
    .map((part) => {
      const lower = part.toLowerCase();
      if (lower === "ctrl" || lower === "control") return "Ctrl";
      if (lower === "shift") return "Shift";
      if (lower === "alt") return "Alt";
      if (lower === "space") return "Space";
      return part.toUpperCase();
    })
    .join(" + ");
}

function captureShortcutFromKeyEvent(e: React.KeyboardEvent): { combo?: string; cancel?: boolean; error?: string } | null {
  if (e.key === "Escape" && !e.ctrlKey && !e.shiftKey && !e.altKey) {
    return { cancel: true };
  }
  if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) {
    return null;
  }
  let trigger: string | null = null;
  if (e.code === "Space" || e.key === " ") {
    trigger = "space";
  } else if (/^F([1-9]|1[0-2])$/i.test(e.key)) {
    trigger = e.key.toLowerCase();
  } else if (e.key.length === 1 && /^[a-z0-9]$/i.test(e.key)) {
    trigger = e.key.toLowerCase();
  }
  if (!trigger) {
    return { error: `Unsupported key "${e.key}". Use Space, F1–F12, A–Z, or 0–9.` };
  }
  if (e.altKey && !e.ctrlKey && !e.shiftKey && trigger === "space") {
    return { error: "Alt+Space opens the Windows system menu; choose another combination." };
  }
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("ctrl");
  if (e.shiftKey) parts.push("shift");
  if (e.altKey) parts.push("alt");
  parts.push(trigger);
  return { combo: parts.join("+") };
}

function initialTab(): TabId {
  const raw = new URLSearchParams(window.location.search).get("tab");
  if (raw && TABS.some((t) => t.id === raw)) return raw as TabId;
  return "models";
}

export function Settings() {
  const [tab, setTab] = useState<TabId>(initialTab);
  const [settings, setSettings] = useState<GuiSettings | null>(null);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [keys, setKeys] = useState<ApiKeyStatus[]>([]);
  const [draftKeys, setDraftKeys] = useState<Record<string, string>>({});

  const [devices, setDevices] = useState<AudioDeviceEntry[]>([]);
  const [speechInv, setSpeechInv] = useState<SpeechModelInventory | null>(null);
  const [installingModel, setInstallingModel] = useState<string | null>(null);
  const [installPct, setInstallPct] = useState<number>(0);

  const [windows, setWindows] = useState<RunningWindow[]>([]);
  const [doctorReport, setDoctorReport] = useState<string>("");
  const [doctorBusy, setDoctorBusy] = useState(false);
  const [recordingPtt, setRecordingPtt] = useState(false);

  const refreshSpeechModels = () => {
    invoke<SpeechModelInventory>("get_speech_models")
      .then(setSpeechInv)
      .catch((e) => setError(String(e)));
  };

  const refreshWindows = () => {
    invoke<RunningWindow[]>("list_running_windows")
      .then(setWindows)
      .catch((e) => setError(String(e)));
  };

  useEffect(() => {
    invoke<GuiSettings>("get_settings").then(setSettings).catch((e) => setError(String(e)));
    invoke<ApiKeyStatus[]>("list_api_keys").then(setKeys).catch(() => {});
    invoke<AudioDeviceEntry[]>("list_audio_devices").then(setDevices).catch(() => {});
    refreshSpeechModels();
    refreshWindows();

    const unlisten = listen<string>("freefall://settings-tab", (ev) => {
      if (TABS.some((t) => t.id === ev.payload)) {
        setTab(ev.payload as TabId);
      }
    });
    return () => {
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }, []);

  const saveSettings = async (next: GuiSettings) => {
    setSaving(true);
    setError(null);
    setNotice(null);
    try {
      const updated = await invoke<GuiSettings>("update_settings", { settings: next });
      setSettings(updated);
      setNotice("Settings saved.");
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const handleSaveKey = async (envVar: string) => {
    const val = (draftKeys[envVar] ?? "").trim();
    if (!val) return;
    setError(null);
    try {
      const updated = await invoke<ApiKeyStatus[]>("save_api_key", { envVar, value: val });
      setKeys(updated);
      setDraftKeys((prev) => ({ ...prev, [envVar]: "" }));
      setNotice(`Saved ${envVar} in Windows Credential Manager.`);
    } catch (e) {
      setError(String(e));
    }
  };

  const handleDeleteKey = async (envVar: string) => {
    setError(null);
    try {
      const updated = await invoke<ApiKeyStatus[]>("delete_api_key", { envVar });
      setKeys(updated);
      setNotice(`Removed ${envVar}.`);
    } catch (e) {
      setError(String(e));
    }
  };

  const handleInstallSpeech = async (model: string) => {
    setInstallingModel(model);
    setInstallPct(0);
    setError(null);
    const ch = new Channel<SpeechInstallLine>();
    ch.onmessage = (line) => {
      if (line.type === "progress") {
        setInstallPct(Math.round(line.value * 100));
      } else if (line.type === "ready") {
        setInstallPct(100);
      } else if (line.type === "error") {
        setError(line.message);
      }
    };
    try {
      await invoke("install_speech_model", { model, onProgress: ch });
      refreshSpeechModels();
    } catch (e) {
      setError(String(e));
    } finally {
      setInstallingModel(null);
    }
  };

  const handleDoctor = async (ping: boolean) => {
    setDoctorBusy(true);
    setError(null);
    try {
      const report = await invoke<string>("run_diagnostics", { ping });
      setDoctorReport(report);
    } catch (e) {
      setError(String(e));
    } finally {
      setDoctorBusy(false);
    }
  };

  if (!settings) {
    return (
      <div className="flex h-full items-center justify-center bg-[var(--ff-surface)] text-[13px] text-[var(--ff-ink-2)]">
        Loading settings...
      </div>
    );
  }

  return (
    <div className="flex h-full w-full flex-col bg-[var(--ff-surface)] text-[13px] text-[var(--ff-ink)]">
      <nav
        aria-label="Settings tabs"
        className="flex gap-1 border-b border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-4 pt-3 pb-2"
      >
        {TABS.map((t) => (
          <button
            key={t.id}
            type="button"
            onClick={() => setTab(t.id)}
            className={`rounded-md px-3 py-1.5 text-[12px] font-medium transition-colors ${
              tab === t.id
                ? "bg-[var(--ff-surface)] text-[var(--ff-ink)] shadow-xs ring-1 ring-[var(--ff-hairline)]"
                : "text-[var(--ff-ink-2)] hover:text-[var(--ff-ink)]"
            }`}
          >
            {t.label}
          </button>
        ))}
      </nav>

      <main className="min-h-0 flex-1 space-y-4 overflow-y-auto p-5">
        {error && (
          <div
            role="alert"
            className="rounded-lg border border-[var(--ff-cutaway)]/40 bg-[var(--ff-cutaway)]/10 px-3 py-2 text-[12px]"
          >
            {error}
          </div>
        )}
        {notice && (
          <div
            role="status"
            className="rounded-lg border border-[var(--ff-canopy)]/40 bg-[var(--ff-canopy)]/10 px-3 py-2 text-[12px]"
          >
            {notice}
          </div>
        )}

        {tab === "models" && (
          <div className="space-y-4">
            <section className="space-y-2 rounded-lg border border-[var(--ff-hairline)] p-3.5">
              <label className="block text-[12px] font-semibold">Planner Provider</label>
              <select
                value={PROVIDER_PRESETS.some((p) => p.spec === settings.providerSpec) ? settings.providerSpec : "__custom__"}
                onChange={(e) => {
                  if (e.target.value !== "__custom__") {
                    setSettings({ ...settings, providerSpec: e.target.value });
                  }
                }}
                className="w-full rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2.5 py-1.5 text-[12px]"
              >
                {PROVIDER_PRESETS.map((p) => (
                  <option key={p.spec} value={p.spec}>
                    {p.label}
                  </option>
                ))}
                <option value="__custom__">Custom provider spec...</option>
              </select>
              <input
                type="text"
                value={settings.providerSpec}
                onChange={(e) => setSettings({ ...settings, providerSpec: e.target.value })}
                placeholder="provider:model"
                className="w-full rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2.5 py-1.5 font-mono text-[12px]"
              />
              <button
                type="button"
                disabled={saving}
                onClick={() => void saveSettings(settings)}
                className="rounded-md px-3 py-1.5 text-[12px] font-medium text-white disabled:opacity-50"
                style={{ backgroundColor: "var(--ff-accent)" }}
              >
                Save Provider Settings
              </button>
            </section>

            <section className="space-y-2.5 rounded-lg border border-[var(--ff-hairline)] p-3.5">
              <div className="text-[12px] font-semibold">API Keys (Windows Credential Manager)</div>
              <p className="text-[11px] text-[var(--ff-ink-2)]">
                Keys are stored under <code>Freefall/*</code> and only injected into the Freefall brain you start.
              </p>
              <div className="space-y-2">
                {keys.map((k) => (
                  <div key={k.envVar} className="flex items-center gap-2">
                    <span className="w-40 shrink-0 font-mono text-[11px]">{k.envVar}</span>
                    <input
                      type="password"
                      value={draftKeys[k.envVar] ?? ""}
                      onChange={(e) => setDraftKeys((prev) => ({ ...prev, [k.envVar]: e.target.value }))}
                      placeholder={k.configured ? "Stored in Credential Manager (enter to replace)" : "Paste key..."}
                      className="min-w-0 flex-1 rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2 py-1 text-[12px]"
                    />
                    <button
                      type="button"
                      disabled={!(draftKeys[k.envVar] ?? "").trim()}
                      onClick={() => void handleSaveKey(k.envVar)}
                      className="rounded-md bg-[var(--ff-surface-sunken)] px-2.5 py-1 text-[11px] font-medium ring-1 ring-[var(--ff-hairline)] disabled:opacity-40"
                    >
                      Save
                    </button>
                    {k.configured && (
                      <button
                        type="button"
                        onClick={() => void handleDeleteKey(k.envVar)}
                        className="rounded-md px-2 py-1 text-[11px] text-[var(--ff-cutaway)] hover:bg-[var(--ff-cutaway)]/10"
                      >
                        Remove
                      </button>
                    )}
                  </div>
                ))}
              </div>
            </section>
          </div>
        )}

        {tab === "voice" && (
          <div className="space-y-4">
            <section className="space-y-2.5 rounded-lg border border-[var(--ff-hairline)] p-3.5">
              <div className="text-[12px] font-semibold">Audio & Push-to-Talk</div>
              <div className="grid grid-cols-2 gap-3">
                <div className="space-y-1 text-[11px]">
                  <span className="block text-[var(--ff-ink-2)]">Push-to-Talk Shortcut</span>
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      onClick={() => {
                        setError(null);
                        setRecordingPtt((v) => !v);
                      }}
                      onBlur={() => setRecordingPtt(false)}
                      onKeyDown={(e) => {
                        if (!recordingPtt) return;
                        e.preventDefault();
                        e.stopPropagation();
                        const res = captureShortcutFromKeyEvent(e);
                        if (!res) return;
                        if (res.cancel) {
                          setRecordingPtt(false);
                          return;
                        }
                        if (res.error) {
                          setError(res.error);
                          return;
                        }
                        if (res.combo) {
                          setError(null);
                          setSettings({ ...settings, pttShortcut: res.combo });
                          setRecordingPtt(false);
                        }
                      }}
                      className={`min-w-0 flex-1 truncate rounded-md border px-2.5 py-1.5 text-left font-mono text-[12px] transition-colors ${
                        recordingPtt
                          ? "border-[var(--ff-accent)] bg-[var(--ff-accent)]/15 text-[var(--ff-ink)]"
                          : "border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] text-[var(--ff-ink)] hover:border-[var(--ff-accent)]"
                      }`}
                      title="Click then press your desired key combination"
                    >
                      {recordingPtt ? "Press keys... (Esc cancels)" : formatShortcutLabel(settings.pttShortcut)}
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        setRecordingPtt(false);
                        setError(null);
                        setSettings({ ...settings, pttShortcut: "ctrl+shift+space" });
                      }}
                      className="shrink-0 rounded-md bg-[var(--ff-surface-sunken)] px-2 py-1.5 text-[11px] ring-1 ring-[var(--ff-hairline)] hover:text-[var(--ff-ink)]"
                      title="Reset to Ctrl + Shift + Space"
                    >
                      Reset
                    </button>
                  </div>
                </div>
                <label className="space-y-1 text-[11px]">
                  <span className="text-[var(--ff-ink-2)]">Input Microphone</span>
                  <select
                    value={settings.micDevice ?? ""}
                    onChange={(e) => setSettings({ ...settings, micDevice: e.target.value || null })}
                    className="w-full rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2.5 py-1.5 text-[12px]"
                  >
                    <option value="">System Default</option>
                    {devices.map((d) => (
                      <option key={d.name} value={d.name}>
                        {d.name} {d.isDefault ? "(Default)" : ""}
                      </option>
                    ))}
                  </select>
                </label>
              </div>
              <label className="space-y-1 text-[11px]">
                <span className="text-[var(--ff-ink-2)]">Speech-to-Text Spec (optional, e.g. local:parakeet:v3)</span>
                <input
                  type="text"
                  value={settings.stt ?? ""}
                  onChange={(e) => setSettings({ ...settings, stt: e.target.value.trim() || null })}
                  placeholder="Default (brain chooses or local model)"
                  className="w-full rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2.5 py-1.5 font-mono text-[12px]"
                />
              </label>
              <div className="flex gap-4 pt-1 text-[12px]">
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={settings.ttsEnabled}
                    onChange={(e) => setSettings({ ...settings, ttsEnabled: e.target.checked })}
                  />
                  <span>Speak responses locally</span>
                </label>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={settings.liveEnabled}
                    onChange={(e) => setSettings({ ...settings, liveEnabled: e.target.checked })}
                  />
                  <span>Default to Live duplex voice</span>
                </label>
              </div>
              <button
                type="button"
                disabled={saving}
                onClick={() => void saveSettings(settings)}
                className="rounded-md px-3 py-1.5 text-[12px] font-medium text-white disabled:opacity-50"
                style={{ backgroundColor: "var(--ff-accent)" }}
              >
                Save Voice Settings
              </button>
            </section>

            <section className="space-y-2.5 rounded-lg border border-[var(--ff-hairline)] p-3.5">
              <div className="flex items-center justify-between">
                <span className="text-[12px] font-semibold">On-Device Speech Models (local-stt)</span>
                <button
                  type="button"
                  onClick={refreshSpeechModels}
                  className="text-[11px] text-[var(--ff-accent)] hover:underline"
                >
                  Refresh
                </button>
              </div>
              {speechInv && !speechInv.msvcp140Present && (
                <div className="rounded-md border border-[var(--ff-hold)]/50 bg-[var(--ff-hold)]/10 p-2.5 text-[11px]">
                  <code>MSVCP140.dll</code> was not found in System32. On-device ONNX speech models require the Microsoft Visual C++ Redistributable (x64).
                </div>
              )}
              {speechInv && !speechInv.runtimeAvailable && (
                <div className="rounded-md border border-[var(--ff-hold)]/40 bg-[var(--ff-hold)]/10 p-2.5 text-[11px]">
                  The <code>local-stt</code> Python packages (<code>onnxruntime</code>, <code>onnx-asr</code>) are missing in the active Python environment. Re-install with <code>[local-stt]</code> or use the Windows MSI bundle.
                </div>
              )}
              <div className="space-y-2">
                {(speechInv?.models ?? []).map((m) => (
                  <div
                    key={m.spec}
                    className="flex items-center justify-between rounded-md bg-[var(--ff-surface-sunken)] px-3 py-2 text-[12px]"
                  >
                    <div>
                      <span className="font-mono font-medium">{m.spec}</span>
                      <span className="ml-2 text-[11px] text-[var(--ff-ink-2)]">{m.status}</span>
                    </div>
                    <div className="flex items-center gap-2">
                      {installingModel === m.spec ? (
                        <>
                          <span className="text-[11px]">{installPct}%</span>
                          <button
                            type="button"
                            onClick={() => void invoke("cancel_speech_model_install")}
                            className="rounded px-2 py-1 text-[11px] text-[var(--ff-cutaway)]"
                          >
                            Cancel
                          </button>
                        </>
                      ) : m.status === "ready" ? (
                        <button
                          type="button"
                          onClick={() =>
                            void invoke("remove_speech_model", { model: m.spec })
                              .then(refreshSpeechModels)
                              .catch((e) => setError(String(e)))
                          }
                          className="rounded px-2 py-1 text-[11px] text-[var(--ff-cutaway)] hover:bg-[var(--ff-cutaway)]/10"
                        >
                          Remove
                        </button>
                      ) : (
                        <button
                          type="button"
                          disabled={installingModel !== null || !speechInv?.pythonSupported || !speechInv?.runtimeAvailable}
                          onClick={() => void handleInstallSpeech(m.spec)}
                          className="rounded bg-[var(--ff-surface)] px-2.5 py-1 text-[11px] font-medium ring-1 ring-[var(--ff-hairline)] disabled:opacity-40"
                        >
                          Install
                        </button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </section>
          </div>
        )}

        {tab === "privacy" && (
          <div className="space-y-4">
            <section className="space-y-3 rounded-lg border border-[var(--ff-hairline)] p-3.5">
              <div className="text-[12px] font-semibold">Screen Sharing Scope</div>
              <div className="flex gap-3">
                <label className="flex items-center gap-2 text-[12px]">
                  <input
                    type="radio"
                    name="captureMode"
                    checked={settings.captureMode === "fullscreen"}
                    onChange={() => setSettings({ ...settings, captureMode: "fullscreen" })}
                  />
                  <span>Full Active Monitor</span>
                </label>
                <label className="flex items-center gap-2 text-[12px]">
                  <input
                    type="radio"
                    name="captureMode"
                    checked={settings.captureMode === "private"}
                    onChange={() => setSettings({ ...settings, captureMode: "private" })}
                  />
                  <span>Private Mode (Single App Windows Only)</span>
                </label>
              </div>
              {settings.captureMode === "private" && (
                <div className="space-y-2 pt-1">
                  <div className="flex items-center justify-between text-[11px]">
                    <span className="text-[var(--ff-ink-2)]">Target Application Executable</span>
                    <button
                      type="button"
                      onClick={refreshWindows}
                      className="text-[var(--ff-accent)] hover:underline"
                    >
                      Refresh Running Windows
                    </button>
                  </div>
                  <select
                    value={settings.privateApp ?? ""}
                    onChange={(e) => setSettings({ ...settings, privateApp: e.target.value || null })}
                    className="w-full rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2.5 py-1.5 text-[12px]"
                  >
                    <option value="">Choose a running app...</option>
                    {windows.map((w) => (
                      <option key={`${w.pid}-${w.exeName}`} value={w.exeName}>
                        {w.exeName} — {w.title}
                      </option>
                    ))}
                  </select>
                  <input
                    type="text"
                    value={settings.privateApp ?? ""}
                    onChange={(e) => setSettings({ ...settings, privateApp: e.target.value.trim() || null })}
                    placeholder="e.g. notepad.exe"
                    className="w-full rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2.5 py-1.5 font-mono text-[12px]"
                  />
                </div>
              )}
              <button
                type="button"
                disabled={saving}
                onClick={() => void saveSettings(settings)}
                className="rounded-md px-3 py-1.5 text-[12px] font-medium text-white disabled:opacity-50"
                style={{ backgroundColor: "var(--ff-accent)" }}
              >
                Save Privacy Settings
              </button>
            </section>
          </div>
        )}

        {tab === "safety" && (
          <div className="space-y-4">
            <section className="space-y-3 rounded-lg border border-[var(--ff-hairline)] p-3.5">
              <div className="text-[12px] font-semibold">Safety & Execution Permissions</div>
              <label className="flex items-start gap-2.5 text-[12px]">
                <input
                  type="checkbox"
                  checked={settings.driveConsent}
                  onChange={(e) => setSettings({ ...settings, driveConsent: e.target.checked })}
                  className="mt-0.5"
                />
                <span>
                  <span className="font-medium">Allow Drive mode (real mouse & keyboard input)</span>
                  <span className="block text-[11px] text-[var(--ff-ink-2)]">
                    Required before Drive mode can post real HID input. Press Esc twice at any time to stop immediately. Note: Windows UIPI blocks standard hooks when an Administrator window is focused.
                  </span>
                </span>
              </label>
              <div className="space-y-2 text-[11px]">
                <label className="block space-y-1">
                  <span className="text-[var(--ff-ink-2)]">Safety Gate Decider</span>
                  <select
                    value={DECIDER_PRESETS.some((d) => d.spec === settings.decider) ? settings.decider : "__custom__"}
                    onChange={(e) => {
                      if (e.target.value !== "__custom__") {
                        setSettings({ ...settings, decider: e.target.value });
                      } else if (DECIDER_PRESETS.some((d) => d.spec === settings.decider)) {
                        setSettings({ ...settings, decider: "" });
                      }
                    }}
                    className="w-full rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2.5 py-1.5 text-[12px]"
                  >
                    {DECIDER_PRESETS.map((d) => (
                      <option key={d.spec} value={d.spec}>
                        {d.label}
                      </option>
                    ))}
                    <option value="__custom__">Custom decider spec...</option>
                  </select>
                </label>
                {!DECIDER_PRESETS.some((d) => d.spec === settings.decider) && (
                  <input
                    type="text"
                    value={settings.decider}
                    onChange={(e) => setSettings({ ...settings, decider: e.target.value })}
                    placeholder="e.g. structured:openrouter:anthropic/claude-sonnet-4"
                    className="w-full rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2.5 py-1.5 font-mono text-[12px]"
                  />
                )}
              </div>
              <button
                type="button"
                disabled={saving}
                onClick={() => void saveSettings(settings)}
                className="rounded-md px-3 py-1.5 text-[12px] font-medium text-white disabled:opacity-50"
                style={{ backgroundColor: "var(--ff-accent)" }}
              >
                Save Safety Settings
              </button>
            </section>
          </div>
        )}

        {tab === "diagnostics" && (
          <div className="space-y-3">
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                disabled={doctorBusy}
                onClick={() => void handleDoctor(false)}
                className="rounded-md px-3 py-1.5 text-[12px] font-medium text-white disabled:opacity-50"
                style={{ backgroundColor: "var(--ff-accent)" }}
              >
                {doctorBusy ? "Running..." : "Run Doctor"}
              </button>
              <button
                type="button"
                disabled={doctorBusy}
                onClick={() => void handleDoctor(true)}
                className="rounded-md bg-[var(--ff-surface-sunken)] px-3 py-1.5 text-[12px] font-medium ring-1 ring-[var(--ff-hairline)] disabled:opacity-50"
              >
                Run Doctor + Ping Providers
              </button>
              <button
                type="button"
                disabled={!doctorReport}
                onClick={() => {
                  navigator.clipboard.writeText(doctorReport).catch(() => {});
                  setNotice("Copied redacted diagnostic report.");
                }}
                className="rounded-md bg-[var(--ff-surface-sunken)] px-3 py-1.5 text-[12px] font-medium ring-1 ring-[var(--ff-hairline)] disabled:opacity-40"
              >
                Copy Redacted Report
              </button>
              <button
                type="button"
                onClick={() => void invoke("open_onboarding")}
                className="ml-auto text-[12px] text-[var(--ff-accent)] hover:underline"
              >
                Re-run Setup Wizard
              </button>
            </div>
            <pre
              data-selectable="true"
              className="max-h-72 overflow-auto rounded-lg border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] p-3 font-mono text-[11px] whitespace-pre-wrap"
            >
              {doctorReport || "Click \"Run Doctor\" to run offline checks and inspect redacted logs."}
            </pre>
          </div>
        )}
      </main>
    </div>
  );
}
