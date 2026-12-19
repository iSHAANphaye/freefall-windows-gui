interface ConsentModalProps {
  providerSpec: string;
  decider: string;
  busy: boolean;
  onAccept: () => void;
}

export function ConsentModal({ providerSpec, decider, busy, onAccept }: ConsentModalProps) {
  const isLocal = providerSpec.startsWith("fake:") || providerSpec.startsWith("ollama:");

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="consent-title"
      className="flex flex-1 flex-col justify-between rounded-lg border border-[var(--ff-hairline)] bg-[var(--ff-surface-sunken)] p-3.5"
    >
      <div className="space-y-2.5">
        <div className="flex items-center gap-2">
          <span
            className="inline-flex h-5 w-5 items-center justify-center rounded-md text-[11px] font-bold text-white"
            style={{ backgroundColor: "var(--ff-accent)" }}
          >
            !
          </span>
          <h2 id="consent-title" className="text-[13px] font-semibold text-[var(--ff-ink)]">
            Before Freefall captures your screen
          </h2>
        </div>

        <p className="text-[12px] leading-relaxed text-[var(--ff-ink-2)]">
          Freefall shares your screen and active task prompt with the local brain (
          <code className="rounded bg-black/10 px-1 py-0.5 text-[11px]">ws://127.0.0.1:8765</code>) while a task runs.
        </p>

        <div className="space-y-1.5 rounded-md border border-[var(--ff-hairline)] bg-[var(--ff-surface)] p-2.5 text-[11px]">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[var(--ff-ink-3)]">Planner model</span>
            <span className="font-medium text-[var(--ff-ink)]">
              {providerSpec} {isLocal ? "(on this computer)" : ""}
            </span>
          </div>
          <div className="flex items-center justify-between gap-2">
            <span className="text-[var(--ff-ink-3)]">Safety checker</span>
            <span className="font-medium text-[var(--ff-ink)]">{decider}</span>
          </div>
        </div>

        <ul className="space-y-1 text-[11px] text-[var(--ff-ink-2)]">
          <li>• Windows shows a yellow capture border while sharing is active.</li>
          <li>• Press <kbd className="rounded border border-[var(--ff-hairline)] px-1 py-0.5 text-[10px]">Esc</kbd> twice at any time to stop immediately.</li>
          <li>• Zero screen frames or audio leave until you accept.</li>
        </ul>
      </div>

      <button
        type="button"
        disabled={busy}
        onClick={onAccept}
        className="mt-3 w-full rounded-lg py-2 text-[12px] font-semibold text-white transition-opacity hover:opacity-95 disabled:opacity-50"
        style={{ backgroundColor: "var(--ff-accent)" }}
      >
        {busy ? "Saving consent..." : "I understand, continue"}
      </button>
    </div>
  );
}
