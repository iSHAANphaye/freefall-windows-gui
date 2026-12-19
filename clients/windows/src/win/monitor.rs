//! Persistent low-level user-input monitor (`WH_KEYBOARD_LL` and `WH_MOUSE_LL`).
//!
//! Uses a lock-free `std::sync::atomic` SPSC ring buffer (`SpscRing`) so the
//! Win32 hook callbacks perform zero mutex locking and zero heap allocation.
//! Supports a persistent GUI lifecycle via `reset_session()`, configurable
//! Push-to-Talk (`Ctrl+Shift+Space` default), and idle single-`Esc` tracking.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use freefall_client_core::safety::UserEvent;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_QUIT,
};

use crate::hooks::{self, PttChord, Pumped, SpscRing};

const RING_CAP: usize = 1024;
static RING: SpscRing<UserEvent, RING_CAP> = SpscRing::new();
/// Set when GetMessageW fails on the hook thread (the hooks are gone).
static LOST: AtomicBool = AtomicBool::new(false);
static CLOCK: OnceLock<Instant> = OnceLock::new();

/// Bitmask of held modifiers: 1=Ctrl, 2=Shift, 4=Alt, 8=TriggerKey.
static MOD_BITS: AtomicU8 = AtomicU8::new(0);
static PTT_CHORD: AtomicU64 = AtomicU64::new(0);
static PTT_ACTIVE: AtomicBool = AtomicBool::new(false);
static ESC_PRESSES: AtomicU64 = AtomicU64::new(0);

fn init_chord_if_unset() {
    let default = PttChord::default().pack();
    let _ = PTT_CHORD.compare_exchange(0, default, Ordering::Relaxed, Ordering::Relaxed);
}

fn now() -> f64 {
    CLOCK.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// Key or button presses and scrolls by the user (not the agent's own
/// tagged input), counted on the hook thread. Drive mode reads it between
/// typed characters to stop a long line at once (`keys::TypingWatch`).
static USER_INPUT: AtomicU64 = AtomicU64::new(0);

/// The user-input count; `u64::MAX` once the hooks are lost.
pub fn user_input_count() -> u64 {
    if LOST.load(Ordering::SeqCst) {
        return u64::MAX;
    }
    USER_INPUT.load(Ordering::SeqCst)
}

fn update_ptt_state(wparam: u32, vk: u32, extra: usize) {
    if extra as i64 == freefall_client_core::safety::EVENT_TAG {
        return;
    }
    let down = matches!(wparam, hooks::WM_KEYDOWN | hooks::WM_SYSKEYDOWN);
    let up = matches!(wparam, hooks::WM_KEYUP | hooks::WM_SYSKEYUP);
    if !down && !up {
        return;
    }
    if down && vk == hooks::VK_ESCAPE {
        ESC_PRESSES.fetch_add(1, Ordering::Relaxed);
    }

    init_chord_if_unset();
    let chord = PttChord::unpack(PTT_CHORD.load(Ordering::Relaxed));
    let bit = match vk {
        0x11 | 0xA2 | 0xA3 => 1u8, // VK_CONTROL / LCONTROL / RCONTROL
        0x10 | 0xA0 | 0xA1 => 2u8, // VK_SHIFT / LSHIFT / RSHIFT
        0x12 | 0xA4 | 0xA5 => 4u8, // VK_MENU / LMENU / RMENU
        k if k == chord.vk => 8u8,
        _ => 0u8,
    };
    if bit != 0 {
        let prev = if down {
            MOD_BITS.fetch_or(bit, Ordering::Relaxed) | bit
        } else {
            MOD_BITS.fetch_and(!bit, Ordering::Relaxed) & !bit
        };
        let want = (if chord.ctrl { 1 } else { 0 })
            | (if chord.shift { 2 } else { 0 })
            | (if chord.alt { 4 } else { 0 })
            | 8;
        let held = (prev & want) == want;
        PTT_ACTIVE.store(held, Ordering::Release);
    }
}

fn forward(e: Option<UserEvent>) {
    if let Some(e) = &e
        && hooks::counts_as_user_input(e)
    {
        USER_INPUT.fetch_add(1, Ordering::SeqCst);
    }
    if let Some(e) = e {
        let _ = RING.push(e);
    }
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lparam points to a KBDLLHOOKSTRUCT.
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        update_ptt_state(wparam.0 as u32, k.vkCode, k.dwExtraInfo);
        forward(hooks::keyboard(wparam.0 as u32, k.vkCode, k.dwExtraInfo, now()));
    }
    // SAFETY: always pass the event on; the monitor never swallows input.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lparam points to an MSLLHOOKSTRUCT.
        let m = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        forward(hooks::mouse(wparam.0 as u32, m.dwExtraInfo, now()));
    }
    // SAFETY: as above.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

pub struct Monitor {
    thread: u32,
}

impl Monitor {
    /// Install both hooks on a dedicated Win32 message-pump thread.
    /// For the GUI, keep one persistent `Monitor` for the app's lifetime and
    /// call [`Monitor::reset_session`] between runs.
    pub fn start() -> Result<Monitor, String> {
        init_chord_if_unset();
        RING.clear();
        LOST.store(false, Ordering::SeqCst);
        USER_INPUT.store(0, Ordering::SeqCst);
        ESC_PRESSES.store(0, Ordering::Relaxed);
        MOD_BITS.store(0, Ordering::Relaxed);
        PTT_ACTIVE.store(false, Ordering::Release);
        now();

        let (ready_tx, ready_rx) = channel::<Result<u32, String>>();
        std::thread::Builder::new()
            .name("freefall-input-monitor".into())
            .spawn(move || {
                // SAFETY: hooks are installed and removed on this thread, which
                // runs the message loop they need.
                unsafe {
                    let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
                    let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0);
                    let ms = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0);
                    let (kb, ms) = match (kb, ms) {
                        (Ok(kb), Ok(ms)) => (kb, ms),
                        (kb, ms) => {
                            if let Ok(h) = kb {
                                let _ = UnhookWindowsHookEx(h);
                            }
                            if let Ok(h) = ms {
                                let _ = UnhookWindowsHookEx(h);
                            }
                            let _ = ready_tx.send(Err("monitor: cannot install the low-level hooks".into()));
                            return;
                        }
                    };
                    let _ = ready_tx.send(Ok(GetCurrentThreadId()));
                    let mut msg = MSG::default();
                    loop {
                        match hooks::pumped(GetMessageW(&mut msg, None, 0, 0).0) {
                            Pumped::Message => {
                                let _ = TranslateMessage(&msg);
                                DispatchMessageW(&msg);
                            }
                            Pumped::Quit => break,
                            Pumped::Failed => {
                                // Never spin on -1: end the loop and stop the session.
                                LOST.store(true, Ordering::SeqCst);
                                break;
                            }
                        }
                    }
                    let _ = UnhookWindowsHookEx(kb);
                    let _ = UnhookWindowsHookEx(ms);
                }
            })
            .map_err(|e| format!("monitor: {e}"))?;
        let thread = ready_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "monitor: hook thread did not start")??;
        Ok(Monitor { thread })
    }

    /// Clears transient per-session events without tearing down the OS hooks.
    pub fn reset_session(&self) {
        RING.clear();
        ESC_PRESSES.store(0, Ordering::Relaxed);
    }

    pub fn set_ptt_chord(&self, chord: PttChord) {
        PTT_CHORD.store(chord.pack(), Ordering::Relaxed);
        PTT_ACTIVE.store(false, Ordering::Release);
    }

    pub fn ptt_active(&self) -> bool {
        PTT_ACTIVE.load(Ordering::Acquire)
    }

    /// Returns and resets how many physical `Esc` presses happened since the last check.
    pub fn take_escape_presses(&self) -> u64 {
        ESC_PRESSES.swap(0, Ordering::Relaxed)
    }

    /// Everything the user did since the last call. If the hook thread died,
    /// Esc twice can no longer be seen: report it as pressed (fail-safe).
    pub fn drain(&self) -> Vec<UserEvent> {
        let mut events = Vec::new();
        while let Some(e) = RING.pop() {
            events.push(e);
        }
        if LOST.swap(false, Ordering::SeqCst) {
            events.extend(hooks::hooks_lost(now()));
        }
        events
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        RING.clear();
        // SAFETY: ends the hook thread's message loop; it unhooks itself.
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}
