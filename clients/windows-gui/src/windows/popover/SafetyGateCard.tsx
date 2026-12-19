import { useEffect, useState } from "react";
import type { ConfirmRequestEvent, StepItem } from "../../ipc/types";

interface SafetyGateCardProps {
  request: ConfirmRequestEvent;
  recentSteps: StepItem[];
  onDecision: (confirmId: string, approved: boolean) => void;
}

export function SafetyGateCard({ request, recentSteps, onDecision }: SafetyGateCardProps) {
  const [stepsOpen, setStepsOpen] = useState(false);
  const [secondsLeft, setSecondsLeft] = useState(() => Math.max(1, Math.round(request.countdown_s)));

  useEffect(() => {
    setSecondsLeft(Math.max(1, Math.round(request.countdown_s)));
    const timer = window.setInterval(() => {
      setSecondsLeft((prev) => (prev > 0 ? prev - 1 : 0));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [request.confirm_id, request.countdown_s]);

  const lastThree = recentSteps.slice(-3);

  return (
    <section
      role="alertdialog"
      aria-labelledby="safety-gate-title"
      className="flex flex-col gap-2 rounded-lg border border-[var(--ff-hold)]/60 bg-[var(--ff-surface)] p-3 shadow-sm"
    >
      <div className="flex items-center justify-between gap-2">
        <span id="safety-gate-title" className="text-[12px] font-semibold text-[var(--ff-ink)]">
          Confirm action
        </span>
        <span className="rounded bg-[var(--ff-hold)]/15 px-1.5 py-0.5 text-[10px] font-semibold text-[var(--ff-hold)]">
          {secondsLeft}s
        </span>
      </div>

      <p data-selectable="true" className="text-[12px] leading-snug text-[var(--ff-ink)]">
        {request.summary}
      </p>

      {lastThree.length > 0 && (
        <div className="rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-2 py-1.5">
          <button
            type="button"
            onClick={() => setStepsOpen((v) => !v)}
            className="flex w-full items-center justify-between text-[10px] font-medium text-[var(--ff-ink-2)]"
          >
            <span>Recent steps ({lastThree.length})</span>
            <span>{stepsOpen ? "Hide" : "Show"}</span>
          </button>
          {stepsOpen && (
            <ul className="mt-1 space-y-1 border-t border-[var(--ff-hairline)] pt-1 text-[10px] font-mono text-[var(--ff-ink-2)]">
              {lastThree.map((s) => (
                <li key={s.cmdId} className="truncate">
                  {s.line}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}

      {request.crop_key && (
        <div className="overflow-hidden rounded-md border border-[var(--ff-hairline)] bg-black/20">
          <img
            src={`http://freefall-img.localhost/crop/${encodeURIComponent(request.crop_key)}`}
            alt="Target preview"
            draggable={false}
            className="max-h-32 w-full object-contain"
          />
        </div>
      )}

      <div className="mt-1 flex items-center justify-end gap-2">
        <button
          type="button"
          autoFocus
          onClick={() => onDecision(request.confirm_id, false)}
          className="rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] px-3 py-1.5 text-[11px] font-semibold text-[var(--ff-ink)] hover:opacity-90"
        >
          Cancel
        </button>
        <button
          type="button"
          onClick={() => onDecision(request.confirm_id, true)}
          className="rounded-md px-3 py-1.5 text-[11px] font-semibold text-white hover:opacity-95"
          style={{ backgroundColor: "var(--ff-accent)" }}
        >
          Approve
        </button>
      </div>
    </section>
  );
}
