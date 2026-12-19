import { useEffect, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { SessionEvent, SessionWorkerStatus } from "../../ipc/types";

export function Onboarding() {
  const [step, setStep] = useState<1 | 2 | 3>(1);
  const [worker, setWorker] = useState<SessionWorkerStatus | null>(null);
  const [demoLog, setDemoLog] = useState<string[]>([]);
  const [demoRunning, setDemoRunning] = useState(false);
  const [demoDone, setDemoDone] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<SessionWorkerStatus>("ping_session_worker").then(setWorker).catch(() => {});
  }, []);

  const runDemo = async () => {
    setDemoRunning(true);
    setDemoLog([]);
    setError(null);
    const ch = new Channel<SessionEvent>();
    ch.onmessage = (ev) => {
      if (ev.type === "brainStatus") {
        setDemoLog((p) => [...p, `Brain: ${ev.state}`]);
      } else if (ev.type === "stepQueued") {
        setDemoLog((p) => [...p, `Planned: ${ev.line}`]);
      } else if (ev.type === "say") {
        setDemoLog((p) => [...p, `Freefall: ${ev.text}`]);
      } else if (ev.type === "error") {
        setError(ev.message);
      } else if (ev.type === "sessionEnded") {
        setDemoRunning(false);
        if (ev.reason === "done") setDemoDone(true);
      }
    };
    try {
      await invoke("run_demo_check", { onEvent: ch });
    } catch (e) {
      setDemoRunning(false);
      setError(String(e));
    }
  };

  const finishSetup = async () => {
    try {
      await invoke("complete_onboarding");
      await getCurrentWebviewWindow().close();
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="flex h-full w-full flex-col justify-between bg-[var(--ff-surface)] p-6 text-[13px] text-[var(--ff-ink)]">
      <div className="space-y-4">
        <div className="flex items-center justify-between">
          <h1 className="text-[16px] font-semibold">Welcome to Freefall for Windows</h1>
          <span className="text-[11px] text-[var(--ff-ink-2)]">Step {step} of 3</span>
        </div>

        {step === 1 && (
          <div className="space-y-3 rounded-lg border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] p-4 text-[12px]">
            <p className="font-semibold">Privacy & Safety Guarantee</p>
            <ul className="list-disc space-y-1.5 pl-4 text-[var(--ff-ink-2)]">
              <li>Freefall waits for your explicit click before capturing the first screenshot.</li>
              <li>Windows displays an amber/yellow capture border while screen sharing is active.</li>
              <li>Your keys live only in Windows Credential Manager (never shared unless you pick a provider).</li>
              <li>Press <strong>Esc twice</strong> at any time to stop everything immediately.</li>
            </ul>
          </div>
        )}

        {step === 2 && (
          <div className="space-y-3 rounded-lg border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] p-4 text-[12px]">
            <p className="font-semibold">Microphone & Controls Check</p>
            <p className="text-[var(--ff-ink-2)]">
              Detected microphone:{" "}
              <strong>
                {worker?.audioInputAvailable
                  ? worker.audioDeviceName ?? "Default Windows Input"
                  : "None detected (typing works normally)"}
              </strong>
            </p>
            <p className="text-[var(--ff-ink-2)]">
              Global keyboard hooks:{" "}
              <strong>{worker?.hooksInstalled ? "Active (Ctrl+Shift+Space to talk, Escx2 to stop)" : "Unavailable"}</strong>
            </p>
          </div>
        )}

        {step === 3 && (
          <div className="space-y-3 rounded-lg border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] p-4 text-[12px]">
            <p className="font-semibold">See It Work First (Keyless Offline Demo)</p>
            <p className="text-[var(--ff-ink-2)]">
              Test the local brain and companion overlay offline with <code>fake:demo</code>, or configure your own OpenRouter/Gemini/OpenAI/Anthropic key in Settings later.
            </p>
            <div className="flex gap-2">
              <button
                type="button"
                disabled={demoRunning}
                onClick={() => void runDemo()}
                className="rounded-md px-3 py-1.5 text-[12px] font-medium text-white disabled:opacity-50"
                style={{ backgroundColor: "var(--ff-accent)" }}
              >
                {demoRunning ? "Running Demo..." : demoDone ? "Run Demo Again" : "Run Offline Demo"}
              </button>
              <button
                type="button"
                onClick={() => void invoke("open_settings", { tab: "models" })}
                className="rounded-md bg-[var(--ff-surface)] px-3 py-1.5 text-[12px] font-medium ring-1 ring-[var(--ff-hairline)]"
              >
                Configure API Keys
              </button>
            </div>
            {demoLog.length > 0 && (
              <div className="max-h-32 overflow-y-auto rounded bg-[var(--ff-surface)] p-2 font-mono text-[11px]">
                {demoLog.map((line, idx) => (
                  <div key={idx}>{line}</div>
                ))}
              </div>
            )}
          </div>
        )}

        {error && (
          <div className="rounded-lg border border-[var(--ff-cutaway)]/40 bg-[var(--ff-cutaway)]/10 px-3 py-2 text-[12px]">
            {error}
          </div>
        )}
      </div>

      <footer className="flex items-center justify-between border-t border-[var(--ff-hairline)] pt-4">
        <button
          type="button"
          disabled={step === 1}
          onClick={() => setStep((s) => (s === 3 ? 2 : 1))}
          className="rounded-md px-3 py-1.5 text-[12px] text-[var(--ff-ink-2)] disabled:opacity-40"
        >
          Back
        </button>
        {step < 3 ? (
          <button
            type="button"
            onClick={() => setStep((s) => (s === 1 ? 2 : 3))}
            className="rounded-md px-4 py-1.5 text-[12px] font-medium text-white"
            style={{ backgroundColor: "var(--ff-accent)" }}
          >
            Continue
          </button>
        ) : (
          <button
            type="button"
            onClick={() => void finishSetup()}
            className="rounded-md px-4 py-1.5 text-[12px] font-medium text-white"
            style={{ backgroundColor: "var(--ff-canopy)" }}
          >
            Finish Setup
          </button>
        )}
      </footer>
    </div>
  );
}
