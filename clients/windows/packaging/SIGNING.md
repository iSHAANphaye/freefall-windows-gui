# Freefall Windows Code Signing & Defender Release Runbook

## 1. Static CRT & WebView2 Pre-Checks

Every release MSI binary (`freefall-windows.exe` and `freefall-gui.exe`) MUST be compiled with `-C target-feature=+crt-static` and verified via:

```powershell
python scripts/ci/check_msi.py imports bin\freefall-windows.exe
python scripts/ci/check_msi.py imports bin\freefall-gui.exe
```

Both executables must report zero `VCRUNTIME140*.dll` or `MSVCP140*.dll` dependencies so the desktop app launches cleanly on fresh Windows 10/11 installations.

Optional local speech transcription (`onnxruntime` via `freefall speech-model install`) requires the Microsoft Visual C++ Redistributable (x64, `MSVCP140.dll`). When absent, **Settings -> Voice** flags the missing runtime DLL cleanly without crashing the app.

## 2. Authenticode Signing (EV / Azure Trusted Signing)

Before public distribution, sign all first-party executables (`bin\freefall-windows.exe`, `bin\freefall-gui.exe`) and the MSI (`Freefall-<version>-x64.msi`) with an Authenticode certificate + RFC 3161 timestamp server:

```powershell
signtool.exe sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 `
  /v out\stage\bin\freefall-windows.exe out\stage\bin\freefall-gui.exe

# Rebuild MSI so the signed binaries are embedded, then sign the MSI:
signtool.exe sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 `
  /d "Freefall" /v out\Freefall-<version>-x64.msi
```

Notice that `WH_KEYBOARD_LL` / `WH_MOUSE_LL` (`hooks` thread), `SendInput` (`Drive` mode), and child-process supervision inside unsigned Rust binaries can trigger Windows Smart App Control or Defender heuristics until signed and established with reputation.

## 3. Microsoft Security Intelligence False-Positive Submission

If Defender / SmartScreen flags a newly published signed release:

1. Generate the exact SHA-256 hash (`Get-FileHash Freefall-<version>-x64.msi -Algorithm SHA256`).
2. Submit the signed MSI (or `freefall-gui.exe`) as a **Software Developer** at <https://www.microsoft.com/wdsi/filesubmission>.
3. Reference the Authenticode publisher subject and note that `WH_KEYBOARD_LL` / `WH_MOUSE_LL` and UI Automation are strictly user-consented desktop accessibility/automation paths with an emergency hardware `Esc x 2` abort hook.
