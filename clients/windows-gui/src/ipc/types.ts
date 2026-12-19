export type InputMode = "dry-run" | "background" | "drive" | "guide";

export interface ThemeInfo {
  dark: boolean;
  micaSupported: boolean;
  accentHex: string | null;
}

export interface SessionWorkerStatus {
  comInitializedMta: boolean;
  audioInputAvailable: boolean;
  audioDeviceName: string | null;
  brainReachable: boolean;
  hooksInstalled: boolean;
}

export interface ConsentState {
  accepted: boolean;
  recipients: string[];
  providerSpec: string;
  decider: string;
}

export interface ConfirmRequestEvent {
  type: "confirmRequest";
  confirm_id: string;
  cmd_id: string | null;
  summary: string;
  countdown_s: number;
  crop_key: string | null;
}

export type SessionEvent =
  | { type: "brainStatus"; state: string; url: string; detail: string | null }
  | { type: "labelUpdated"; label: string; detail: string | null }
  | { type: "taskUpdated"; taskId: string; state: string; title: string }
  | { type: "stepQueued"; cmdId: string; line: string }
  | { type: "stepFinished"; cmdId: string; ok: boolean; error: string | null; via: string | null }
  | ConfirmRequestEvent
  | { type: "elevationWarning"; blocked: boolean; process_name: string | null }
  | { type: "say"; text: string }
  | { type: "micLevel"; level: number; active: boolean }
  | { type: "liveState"; on: boolean; provider: string | null; error: string | null }
  | { type: "liveTranscript"; role: string; text: string; is_final: boolean }
  | { type: "speechFallbackNotice"; message: string }
  | { type: "error"; code: string; message: string }
  | { type: "sessionEnded"; reason: string };

export interface AudioDeviceEntry {
  name: string;
  isDefault: boolean;
}

export interface SpeechModelEntry {
  spec: string;
  status: "ready" | "missing";
}

export interface SpeechModelInventory {
  pythonSupported: boolean;
  runtimeAvailable: boolean;
  msvcp140Present: boolean;
  models: SpeechModelEntry[];
}

export type SpeechInstallLine =
  | { type: "progress"; value: number }
  | { type: "ready" }
  | { type: "error"; message: string };

export interface GuiSettings {
  providerSpec: string;
  decider: string;
  stt: string | null;
  pttShortcut: string;
  micDevice: string | null;
  ttsEnabled: boolean;
  liveEnabled: boolean;
  captureMode: "fullscreen" | "private";
  privateApp: string | null;
  driveConsent: boolean;
  onboarded: boolean;
}

export interface ApiKeyStatus {
  envVar: string;
  configured: boolean;
}

export interface RunningWindow {
  pid: number;
  exeName: string;
  title: string;
}

export interface StepItem {
  cmdId: string;
  line: string;
  status: "running" | "done" | "failed";
  error?: string | null;
  via?: string | null;
}

export type OverlayDelta =
  | {
      type: "companion";
      visible: boolean;
      status: string;
      x: number | null;
      y: number | null;
      monitorOrigin: [number, number];
      scale: number;
    }
  | {
      type: "inkDraw";
      shape: string;
      params: Record<string, unknown>;
      color: string | null;
      ttlMs: number | null;
      monitorOrigin: [number, number];
      scale: number;
    }
  | {
      type: "draw";
      id: string;
      shape: string;
      rect: [number, number, number, number] | null;
      points: [number, number][];
      anchor: [number, number] | null;
      step: number | null;
      text: string | null;
      color: string | null;
      keep: boolean;
      icon: string | null;
      width: number | null;
      speed: number | null;
      straight: boolean;
      monitorOrigin: [number, number];
      scale: number;
    }
  | { type: "eraseId"; id: string }
  | { type: "eraseRect"; rect: [number, number, number, number] }
  | { type: "clearAll" }
  | { type: "clearBeforeMove"; monitorOrigin: [number, number]; scale: number };

export function installBrowserLockdown(): () => void {
  const onContextMenu = (e: MouseEvent) => {
    const target = e.target as HTMLElement | null;
    if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) {
      return;
    }
    e.preventDefault();
  };

  const onKeyDown = (e: KeyboardEvent) => {
    const ctrl = e.ctrlKey || e.metaKey;
    const key = e.key.toLowerCase();
    if (
      e.key === "F5" ||
      e.key === "F12" ||
      (ctrl && (key === "r" || key === "f" || key === "p")) ||
      (ctrl && e.shiftKey && (key === "i" || key === "j" || key === "c"))
    ) {
      e.preventDefault();
    }
  };

  const onDragStart = (e: DragEvent) => {
    e.preventDefault();
  };

  window.addEventListener("contextmenu", onContextMenu);
  window.addEventListener("keydown", onKeyDown, true);
  window.addEventListener("dragstart", onDragStart);

  return () => {
    window.removeEventListener("contextmenu", onContextMenu);
    window.removeEventListener("keydown", onKeyDown, true);
    window.removeEventListener("dragstart", onDragStart);
  };
}
