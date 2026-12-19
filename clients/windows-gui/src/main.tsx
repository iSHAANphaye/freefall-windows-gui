import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import "./theme/tokens.css";
import { installBrowserLockdown } from "./ipc/types";
import { Popover } from "./windows/popover/Popover";
import { Overlay } from "./windows/overlay/Overlay";
import { Settings } from "./windows/settings/Settings";
import { Onboarding } from "./windows/onboarding/Onboarding";

installBrowserLockdown();

function resolveWindow(): string {
  const param = new URLSearchParams(window.location.search).get("window");
  if (param) return param;
  try {
    return getCurrentWebviewWindow().label;
  } catch {
    return "popover";
  }
}

const target = resolveWindow();

function renderWindow() {
  switch (target) {
    case "overlay":
      return <Overlay />;
    case "settings":
      return <Settings />;
    case "onboarding":
      return <Onboarding />;
    default:
      return <Popover />;
  }
}

createRoot(document.getElementById("root")!).render(<StrictMode>{renderWindow()}</StrictMode>);
