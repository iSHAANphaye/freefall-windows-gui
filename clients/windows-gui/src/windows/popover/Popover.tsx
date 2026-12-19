import { useEffect, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  ConfirmRequestEvent,
  ConsentState,
  GuiSettings,
  InputMode,
  SessionEvent,
  SessionWorkerStatus,
  StepItem,
  ThemeInfo,
} from "../../ipc/types";
import { ConsentModal } from "./ConsentModal";
import { SafetyGateCard } from "./SafetyGateCard";

const MODES: { id: InputMode; label: string }[] = [
  { id: "dry-run", label: "Dry-run" },
  { id: "background", label: "Background" },
  { id: "guide", label: "Guide" },
  { id: "drive", label: "Drive" },
];

export function Popover() {
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const [prompt, setPrompt] = useState("");
  const [mode, setMode] = useState<InputMode>("dry-run");
  const [theme, setTheme] = useState<ThemeInfo>({
    dark: window.matchMedia("(prefers-color-scheme: dark)").matches,
    micaSupported: false,
    accentHex: null,
  });
  const [worker, setWorker] = useState<SessionWorkerStatus | null>(null);
  const [consent, setConsent] = useState<ConsentState | null>(null);
  const [consentBusy, setConsentBusy] = useState(false);

  const [running, setRunning] = useState(false);
  const [statusLabel, setStatusLabel] = useState("Ready");
  const [taskTitle, setTaskTitle] = useState<string | null>(null);
  const [steps, setSteps] = useState<StepItem[]>([]);
  const [pendingConfirm, setPendingConfirm] = useState<ConfirmRequestEvent | null>(null);
  const [uipiWarning, setUipiWarning] = useState<string | null>(null);
  const [sayText, setSayText] = useState<string | null>(null);
  const [liveMode, setLiveMode] = useState(false);
  const [ttsEnabled, setTtsEnabled] = useState(false);
  const [settings, setSettings] = useState<GuiSettings | null>(null);
  const [micActive, setMicActive] = useState(false);
  const [micLevel, setMicLevel] = useState(0);
  const [liveTranscript, setLiveTranscript] = useState<{ role: string; text: string } | null>(null);
  const [speechNotice, setSpeechNotice] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  useEffect(() => {
    let active = true;

    invoke<ThemeInfo>("get_theme_info")
      .then((info) => {
        if (!active) return;
        setTheme(info);
        if (info.accentHex) {
          document.documentElement.style.setProperty("--ff-accent", info.accentHex);
        }
      })
      .catch(() => {});

    invoke<SessionWorkerStatus>("ping_session_worker")
      .then((st) => {
        if (active) setWorker(st);
      })
      .catch(() => {});

    const syncPreferences = () => {
      invoke<ConsentState>("get_consent_state")
        .then((c) => {
          if (active) setConsent(c);
        })
        .catch(() => {});

      invoke<GuiSettings>("get_settings")
        .then((s) => {
          if (!active) return;
          setSettings(s);
          if (!running) {
            setLiveMode(s.liveEnabled);
            setTtsEnabled(s.ttsEnabled);
          }
        })
        .catch(() => {});
    };

    syncPreferences();

    requestAnimationFrame(() => {
      invoke("popover_ready").catch(() => {});
    });

    const unlistenFocus = listen("freefall://focus-input", () => {
      syncPreferences();
      requestAnimationFrame(() => inputRef.current?.focus());
    });
    const onWinFocus = () => syncPreferences();
    window.addEventListener("focus", onWinFocus);

    const pttChannel = new Channel<boolean>();
    pttChannel.onmessage = (pressed) => {
      setMicActive(pressed);
      if (pressed && consent?.accepted && !running) {
        void handleRun({ liveOverride: liveMode, allowEmptyVoice: true });
      }
    };
    invoke("subscribe_ptt", { onPtt: pttChannel }).catch(() => {});

    return () => {
      active = false;
      window.removeEventListener("focus", onWinFocus);
      unlistenFocus.then((fn) => fn()).catch(() => {});
    };
  }, [consent?.accepted, liveMode, running]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !running) {
        invoke("hide_popover").catch(() => {});
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [running]);

  const handleAcceptConsent = async () => {
    setConsentBusy(true);
    setErrorMsg(null);
    try {
      const provider = consent?.providerSpec ?? "fake:demo";
      const updated = await invoke<ConsentState>("accept_consent", {
        recipients: [provider],
      });
      setConsent(updated);
      requestAnimationFrame(() => inputRef.current?.focus());
    } catch (e) {
      setErrorMsg(String(e));
    } finally {
      setConsentBusy(false);
    }
  };

  const handleConfirmDecision = (confirmId: string, approved: boolean) => {
    setPendingConfirm(null);
    invoke("reply_confirm", { confirmId, approved }).catch(() => {});
  };

  const handleRun = async (opts?: { liveOverride?: boolean; allowEmptyVoice?: boolean }) => {
    const useLive = opts?.liveOverride ?? liveMode;
    const text = prompt.trim();
    if ((!text && !useLive && !opts?.allowEmptyVoice) || running || !consent?.accepted) return;

    setRunning(true);
    setStatusLabel(useLive ? "Connecting Live" : "Connecting");
    setTaskTitle(null);
    setSteps([]);
    setPendingConfirm(null);
    setUipiWarning(null);
    setSayText(null);
    setLiveTranscript(null);
    setSpeechNotice(null);
    setErrorMsg(null);

    const channel = new Channel<SessionEvent>();
    channel.onmessage = (ev) => {
      switch (ev.type) {
        case "brainStatus":
          if (ev.state === "starting") setStatusLabel("Starting brain");
          else if (ev.state === "ready") setStatusLabel("Connected");
          else if (ev.state === "error") setStatusLabel("Error");
          break;
        case "labelUpdated":
          setStatusLabel(ev.label);
          break;
        case "taskUpdated":
          setTaskTitle(ev.title);
          if (ev.state === "done") setStatusLabel("Done");
          else if (ev.state === "stopped") setStatusLabel("Stopped");
          break;
        case "stepQueued":
          setSteps((prev) => [...prev, { cmdId: ev.cmdId, line: ev.line, status: "running" }]);
          break;
        case "stepFinished":
          setSteps((prev) =>
            prev.map((s) =>
              s.cmdId === ev.cmdId
                ? { ...s, status: ev.ok ? "done" : "failed", error: ev.error, via: ev.via }
                : s
            )
          );
          break;
        case "confirmRequest":
          setPendingConfirm(ev);
          break;
        case "elevationWarning":
          setUipiWarning(
            ev.blocked
              ? `Elevated window active (${ev.process_name ?? "Administrator"}): Windows blocks input and Esc hooks while it has focus.`
              : null
          );
          break;
        case "say":
          setSayText(ev.text);
          break;
        case "micLevel":
          setMicActive(ev.active);
          setMicLevel(ev.level);
          break;
        case "liveState":
          if (ev.on) {
            setLiveMode(true);
            setStatusLabel("Live");
          } else {
            setStatusLabel("Connected");
            if (ev.error) setErrorMsg(ev.error);
          }
          break;
        case "liveTranscript":
          setLiveTranscript({ role: ev.role, text: ev.text });
          break;
        case "speechFallbackNotice":
          setSpeechNotice(ev.message);
          break;
        case "error":
          setErrorMsg(ev.message);
          break;
        case "sessionEnded":
          setRunning(false);
          setMicActive(false);
          setMicLevel(0);
          setPendingConfirm(null);
          setUipiWarning(null);
          if (ev.reason === "done") setStatusLabel("Done");
          else if (ev.reason === "stopped") setStatusLabel("Stopped");
          else setStatusLabel("Ready");
          break;
      }
    };

    try {
      await invoke("start_task", {
        prompt: text,
        mode,
        live: useLive,
        ttsEnabled,
        onEvent: channel,
      });
    } catch (e) {
      setRunning(false);
      setStatusLabel("Error");
      setErrorMsg(String(e));
    }
  };

  const toggleHoldToTalk = async (down: boolean) => {
    if (!consent?.accepted) return;
    setMicActive(down);
    await invoke("set_mic_active", { active: down }).catch(() => {});
    if (down && !running) {
      void handleRun({ allowEmptyVoice: true });
    }
  };

  const handleStop = () => {
    invoke("stop_task").catch(() => {});
  };

  const dotColor = running
    ? "var(--ff-hold)"
    : errorMsg
      ? "var(--ff-cutaway)"
      : worker?.comInitializedMta
        ? "var(--ff-canopy)"
        : "var(--ff-hold)";

  return (
    <div
      className="ff-popover-surface flex h-full w-full flex-col rounded-xl text-[13px] shadow-2xl"
      data-mica={theme.micaSupported ? "true" : "false"}
    >
      <header className="flex items-center justify-between px-3.5 pt-3 pb-2.5">
        <div className="flex items-center gap-2">
          <span
            className="inline-flex h-4 w-4 items-center justify-center rounded-full"
            style={{ backgroundColor: "var(--ff-accent)" }}
            aria-hidden="true"
          >
            <span className="h-1.5 w-1.5 rounded-full bg-white" />
          </span>
          <span className="font-semibold tracking-tight text-[var(--ff-ink)]">Freefall</span>
        </div>
        <div className="flex items-center gap-2 text-[11px] font-medium text-[var(--ff-ink-2)]">
          {settings?.captureMode === "private" && settings.privateApp && (
            <span className="rounded bg-[var(--ff-surface-sunken)] px-1.5 py-0.5 text-[10px]">
              {settings.privateApp}
            </span>
          )}
          <span className="h-2 w-2 rounded-full" style={{ backgroundColor: dotColor }} />
          <span>{statusLabel}</span>
          <button
            type="button"
            onClick={() => void invoke("open_settings")}
            className="rounded px-1.5 py-0.5 text-[11px] hover:bg-[var(--ff-surface-sunken)] hover:text-[var(--ff-ink)]"
            title="Open Settings"
          >
            Settings
          </button>
        </div>
      </header>

      <main className="flex min-h-0 flex-1 flex-col gap-2.5 px-3.5 pb-3">
        {consent && !consent.accepted ? (
          <ConsentModal
            providerSpec={consent.providerSpec}
            decider={consent.decider}
            busy={consentBusy}
            onAccept={handleAcceptConsent}
          />
        ) : (
          <>
            <div className="rounded-lg border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] p-2.5 focus-within:border-[var(--ff-accent)]">
              <textarea
                ref={inputRef}
                value={prompt}
                onChange={(e) => setPrompt(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey) {
                    e.preventDefault();
                    handleRun();
                  }
                }}
                placeholder="Ask Freefall to do something..."
                rows={3}
                disabled={running}
                className="w-full resize-none bg-transparent text-[13px] text-[var(--ff-ink)] placeholder:text-[var(--ff-ink-3)] focus:outline-none disabled:opacity-60"
              />
              <div className="mt-1.5 flex items-center justify-between gap-2 text-[11px] text-[var(--ff-ink-3)]">
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    onMouseDown={() => void toggleHoldToTalk(true)}
                    onMouseUp={() => void toggleHoldToTalk(false)}
                    onMouseLeave={() => micActive && void toggleHoldToTalk(false)}
                    disabled={!worker?.audioInputAvailable}
                    className={`rounded px-2 py-0.5 text-[11px] font-medium transition-colors ${
                      micActive
                        ? "bg-[var(--ff-cutaway)] text-white"
                        : "bg-[var(--ff-surface)] text-[var(--ff-ink-2)] hover:text-[var(--ff-ink)]"
                    } disabled:opacity-40`}
                    title="Hold to talk or press Ctrl+Shift+Space"
                  >
                    {micActive ? "Listening" : "Talk"}
                  </button>
                  <button
                    type="button"
                    disabled={!consent?.accepted || (running && !liveMode)}
                    onClick={() => {
                      if (running && liveMode) {
                        handleStop();
                      } else {
                        setLiveMode(true);
                        void handleRun({ liveOverride: true, allowEmptyVoice: true });
                      }
                    }}
                    className={`rounded px-2 py-0.5 text-[11px] font-medium transition-colors ${
                      liveMode
                        ? "bg-[var(--ff-accent)] text-white"
                        : "bg-[var(--ff-surface)] text-[var(--ff-ink-2)] hover:text-[var(--ff-ink)]"
                    } disabled:opacity-50`}
                    title={running && liveMode ? "Stop Live mode" : "Start real-time duplex voice + screen session"}
                  >
                    Live
                  </button>
                  <button
                    type="button"
                    onClick={() => setTtsEnabled((v) => !v)}
                    className={`rounded px-2 py-0.5 text-[11px] font-medium transition-colors ${
                      ttsEnabled
                        ? "bg-[var(--ff-surface)] text-[var(--ff-ink)] ring-1 ring-[var(--ff-hairline)]"
                        : "text-[var(--ff-ink-3)] hover:text-[var(--ff-ink)]"
                    }`}
                  >
                    {ttsEnabled ? "Voice On" : "Voice Off"}
                  </button>
                </div>
                {running ? (
                  <button
                    type="button"
                    onClick={handleStop}
                    className="rounded-md px-2.5 py-1 text-[11px] font-medium text-white"
                    style={{ backgroundColor: "var(--ff-cutaway)" }}
                  >
                    Stop
                  </button>
                ) : (
                  <button
                    type="button"
                    disabled={(!prompt.trim() && !liveMode) || !consent?.accepted}
                    onClick={() => void handleRun()}
                    className="rounded-md px-2.5 py-1 text-[11px] font-medium text-white transition-opacity disabled:opacity-40"
                    style={{ backgroundColor: "var(--ff-accent)" }}
                  >
                    {liveMode ? "Start Live" : "Run"}
                  </button>
                )}
              </div>
              {micActive && (
                <div className="mt-1.5 h-1 w-full overflow-hidden rounded-full bg-[var(--ff-surface)]">
                  <div
                    className="h-full transition-[width] duration-75"
                    style={{
                      width: `${Math.min(100, Math.round(micLevel * 300))}%`,
                      backgroundColor: "var(--ff-accent)",
                    }}
                  />
                </div>
              )}
            </div>

            <div
              role="radiogroup"
              aria-label="Execution mode"
              className="grid grid-cols-4 gap-1 rounded-lg bg-[var(--ff-surface-sunken)] p-1"
            >
              {MODES.map((m) => {
                const selected = mode === m.id;
                return (
                  <button
                    key={m.id}
                    type="button"
                    role="radio"
                    aria-checked={selected}
                    disabled={running}
                    onClick={() => setMode(m.id)}
                    className={`rounded-md py-1 text-[11px] font-medium transition-colors ${
                      selected
                        ? "bg-[var(--ff-surface)] text-[var(--ff-ink)] shadow-xs"
                        : "text-[var(--ff-ink-2)] hover:text-[var(--ff-ink)]"
                    } disabled:opacity-60`}
                  >
                    {m.label}
                  </button>
                );
              })}
            </div>

            {uipiWarning && (
              <div
                role="status"
                className="rounded-lg border border-[var(--ff-hold)]/50 bg-[var(--ff-hold)]/10 px-2.5 py-1.5 text-[11px] text-[var(--ff-ink)]"
              >
                {uipiWarning}
              </div>
            )}

            {pendingConfirm && (
              <SafetyGateCard
                request={pendingConfirm}
                recentSteps={steps}
                onDecision={handleConfirmDecision}
              />
            )}

            {speechNotice && (
              <div
                role="status"
                className="flex items-center justify-between gap-2 rounded-lg border border-[var(--ff-hold)]/50 bg-[var(--ff-hold)]/10 px-2.5 py-2 text-[11px] text-[var(--ff-ink)]"
              >
                <span>{speechNotice}</span>
                <button
                  type="button"
                  onClick={() => void invoke("open_settings", { tab: "voice" })}
                  className="shrink-0 font-medium text-[var(--ff-accent)] hover:underline"
                >
                  Open Voice
                </button>
              </div>
            )}

            {liveTranscript && (
              <div
                data-selectable="true"
                className="rounded-lg border border-[var(--ff-hairline)] bg-[var(--ff-surface)] px-2.5 py-1.5 text-[11px] text-[var(--ff-ink-2)]"
              >
                <span className="font-semibold text-[var(--ff-ink)]">{liveTranscript.role}: </span>
                {liveTranscript.text}
              </div>
            )}

            {errorMsg && (
              <div
                role="alert"
                data-selectable="true"
                className="rounded-lg border border-[var(--ff-cutaway)]/40 bg-[var(--ff-cutaway)]/10 px-2.5 py-2 text-[11px] text-[var(--ff-ink)]"
              >
                {errorMsg}
              </div>
            )}

            {sayText && (
              <div
                data-selectable="true"
                className="rounded-lg border border-[var(--ff-hairline)] bg-[var(--ff-surface)] px-2.5 py-2 text-[12px] text-[var(--ff-ink)]"
              >
                {sayText}
              </div>
            )}

            <section className="flex min-h-0 flex-1 flex-col overflow-y-auto rounded-lg border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] p-2.5">
              {taskTitle && (
                <div className="mb-1.5 truncate text-[11px] font-semibold text-[var(--ff-ink-2)]">
                  {taskTitle}
                </div>
              )}
              {steps.length === 0 ? (
                <div className="flex flex-1 items-center justify-center text-center text-[11px] text-[var(--ff-ink-3)]">
                  {running
                    ? "Waiting for planner steps..."
                    : `Ready (${consent?.providerSpec ?? "fake:demo"} • ${consent?.decider ?? "local"})`}
                </div>
              ) : (
                <ul className="space-y-1.5">
                  {steps.map((s) => (
                    <li
                      key={s.cmdId}
                      data-selectable="true"
                      className="flex items-start justify-between gap-2 rounded-md bg-[var(--ff-surface)] px-2 py-1.5 text-[11px]"
                    >
                      <span className="min-w-0 flex-1 break-words font-mono text-[var(--ff-ink)]">
                        {s.line}
                      </span>
                      <span className="shrink-0 text-[10px] font-medium text-[var(--ff-ink-3)]">
                        {s.status === "running"
                          ? "..."
                          : s.status === "done"
                            ? s.via ?? "ok"
                            : s.error ?? "failed"}
                      </span>
                    </li>
                  ))}
                </ul>
              )}
            </section>
          </>
        )}
      </main>

      <footer className="flex items-center justify-between border-t border-[var(--ff-hairline)] px-3.5 py-2 text-[11px] text-[var(--ff-ink-2)]">
        <span>v0.3.0 • {consent?.providerSpec ?? "fake:demo"}</span>
        <button
          type="button"
          onClick={() => invoke("hide_popover").catch(() => {})}
          className="rounded px-2 py-0.5 hover:bg-[var(--ff-surface-sunken)] hover:text-[var(--ff-ink)]"
        >
          Hide (Esc)
        </button>
      </footer>
    </div>
  );
}
