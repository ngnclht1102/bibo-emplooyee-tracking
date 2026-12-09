//! Linux platform backend (X11 and GNOME Wayland).
//!
//! Selected by `#[cfg(target_os = "linux")]` in `platform/mod.rs`.
//!
//! On X11 the cross-platform paths work as-is (`active-win-pos-rs`, `xcap`).
//! On Wayland an ordinary client can't see the focused window or capture the
//! screen, so on GNOME we talk to the companion Shell extension
//! (`apps/gnome-extension/bibo-tracker@bibotracker.com`), which runs inside
//! GNOME Shell and serves `com.bibotracker.Tracker1` on the session bus. The
//! extension only answers callers whose executable is `ctracking`.
//!
//! Idle time comes from Mutter's `org.gnome.Mutter.IdleMonitor` (GNOME, both
//! X11 and Wayland). Keystroke *counts* come from evdev (`/dev/input/event*`),
//! which needs the user to be in the `input` group; only key-down events are
//! counted and the key code is never read into any stored value.

use super::{ActiveWindowInfo, CapabilityRow, Permission, PermissionState};
use crate::settings::Settings;
use std::sync::OnceLock;
use xcap::image::RgbaImage;

const HELPER_BUS: &str = "com.bibotracker.Tracker1";
const HELPER_PATH: &str = "/com/bibotracker/Tracker1";
const HELPER_IFACE: &str = "com.bibotracker.Tracker1";
const HELPER_MIN_VERSION: u32 = 1;

/// UUID of the companion GNOME Shell extension (shown to the user in Setup).
pub const GNOME_EXTENSION_UUID: &str = "bibo-tracker@bibotracker.com";

// ---------- session detection ----------

/// True when this process runs in a Wayland session. `XDG_SESSION_TYPE` is set
/// by the login manager; `WAYLAND_DISPLAY` covers sessions started without it.
pub fn is_wayland() -> bool {
    match std::env::var("XDG_SESSION_TYPE") {
        Ok(t) if t.eq_ignore_ascii_case("wayland") => true,
        Ok(t) if t.eq_ignore_ascii_case("x11") => false,
        _ => std::env::var_os("WAYLAND_DISPLAY").is_some(),
    }
}

// ---------- D-Bus helpers ----------

fn session_bus() -> Option<&'static zbus::blocking::Connection> {
    static BUS: OnceLock<Option<zbus::blocking::Connection>> = OnceLock::new();
    BUS.get_or_init(|| zbus::blocking::Connection::session().ok())
        .as_ref()
}

fn helper_call<B>(method: &str) -> Option<B>
where
    B: serde::de::DeserializeOwned + zbus::zvariant::Type,
{
    let bus = session_bus()?;
    let reply = bus
        .call_method(Some(HELPER_BUS), HELPER_PATH, Some(HELPER_IFACE), method, &())
        .ok()?;
    reply.body().deserialize::<B>().ok()
}

/// The GNOME Shell extension is installed, enabled and new enough.
pub fn helper_available() -> bool {
    helper_call::<u32>("Version").is_some_and(|v| v >= HELPER_MIN_VERSION)
}

// ---------- active window ----------

/// The focused window. Wayland → GNOME extension; X11 → `active-win-pos-rs`.
pub fn active_window() -> Option<ActiveWindowInfo> {
    if is_wayland() {
        let (app_name, title, pid, wm_class): (String, String, u32, String) =
            helper_call("GetActiveWindow")?;
        let app_name = if app_name.is_empty() { wm_class } else { app_name };
        if app_name.is_empty() {
            return None;
        }
        let title = title.trim();
        return Some(ActiveWindowInfo {
            app_name,
            title: (!title.is_empty()).then(|| title.to_string()),
            pid: pid as i64,
        });
    }
    super::active_window_x()
}

// ---------- screenshots ----------

fn helper_png(method: &str) -> Result<RgbaImage, String> {
    let bytes: Vec<u8> = helper_call(method)
        .ok_or_else(|| format!("GNOME extension call {method} failed"))?;
    xcap::image::load_from_memory_with_format(&bytes, xcap::image::ImageFormat::Png)
        .map(|i| i.to_rgba8())
        .map_err(|e| format!("decode {method} PNG: {e}"))
}

/// One image per monitor on X11. On Wayland GNOME returns the whole desktop
/// (all monitors stitched) as a single image.
pub fn capture_screens() -> Result<Vec<RgbaImage>, String> {
    if is_wayland() {
        return helper_png("CaptureScreen").map(|i| vec![i]);
    }
    super::capture_screens_xcap()
}

/// The focused window's pixels, or `None` so the caller falls back to full screen.
pub fn capture_active_window(active: &ActiveWindowInfo) -> Option<RgbaImage> {
    if is_wayland() {
        return helper_png("CaptureWindow").ok();
    }
    super::capture_active_window_xcap(active)
}

// ---------- idle ----------

/// Milliseconds since last input from Mutter's IdleMonitor (GNOME on X11 and
/// Wayland). Other desktops don't expose it; report 0 (never idle) rather than
/// stopping tracking.
pub fn idle_seconds() -> f64 {
    let Some(bus) = session_bus() else { return 0.0 };
    bus.call_method(
        Some("org.gnome.Mutter.IdleMonitor"),
        "/org/gnome/Mutter/IdleMonitor/Core",
        Some("org.gnome.Mutter.IdleMonitor"),
        "GetIdletime",
        &(),
    )
    .ok()
    .and_then(|r| r.body().deserialize::<u64>().ok())
    .map_or(0.0, |ms| ms as f64 / 1000.0)
}

// ---------- keyboard (evdev, counts only) ----------

/// `/dev/input/eventN` nodes that look like keyboards (they report KEY_A).
fn keyboard_devices() -> Vec<std::path::PathBuf> {
    const KEY_A: usize = 30;
    let Ok(entries) = std::fs::read_dir("/sys/class/input") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("event") {
            continue;
        }
        // capabilities/key is space-separated hex u64 words, most significant first.
        let Ok(caps) = std::fs::read_to_string(e.path().join("device/capabilities/key")) else {
            continue;
        };
        let words: Vec<u64> = caps
            .split_whitespace()
            .rev()
            .filter_map(|w| u64::from_str_radix(w, 16).ok())
            .collect();
        let has_key_a = words.get(KEY_A / 64).is_some_and(|w| w & (1 << (KEY_A % 64)) != 0);
        if has_key_a {
            out.push(std::path::Path::new("/dev/input").join(&*name));
        }
    }
    out
}

fn readable_keyboards() -> Vec<std::fs::File> {
    keyboard_devices()
        .into_iter()
        .filter_map(|p| std::fs::File::open(p).ok())
        .collect()
}

/// Read key-down events from every keyboard and bump `KEY_PRESS_COUNT`. Blocks
/// while any device is open; returns `false` at once if none can be opened
/// (user not in the `input` group), so the caller idles and retries.
pub fn run_keyboard_tap() -> bool {
    use std::io::Read;
    use std::sync::atomic::Ordering;

    // struct input_event on 64-bit: timeval (16) + type u16 + code u16 + value i32.
    const EVENT_SIZE: usize = 24;
    const EV_KEY: u16 = 1;

    let devices = readable_keyboards();
    if devices.is_empty() {
        return false;
    }
    let handles: Vec<_> = devices
        .into_iter()
        .map(|mut dev| {
            std::thread::spawn(move || {
                let mut buf = [0u8; EVENT_SIZE * 64];
                loop {
                    let n = match dev.read(&mut buf) {
                        Ok(0) | Err(_) => return, // device unplugged / revoked
                        Ok(n) => n,
                    };
                    for ev in buf[..n].chunks_exact(EVENT_SIZE) {
                        let ty = u16::from_ne_bytes([ev[16], ev[17]]);
                        let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
                        // value 1 = press (0 release, 2 autorepeat). Code bytes are never read.
                        if ty == EV_KEY && value == 1 {
                            super::KEY_PRESS_COUNT.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            })
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
    true
}

// ---------- permissions ----------

pub fn permission_status(p: Permission) -> PermissionState {
    let granted = match p {
        Permission::InputMonitoring => !readable_keyboards().is_empty(),
        Permission::ScreenRecording | Permission::Accessibility => {
            !is_wayland() || helper_available()
        }
    };
    if granted {
        PermissionState::Granted
    } else {
        PermissionState::Denied
    }
}

/// Setup rows. Nothing can be requested in-app on Linux: the extension and the
/// `input` group are one-time steps the user does, described in each row.
pub fn capability_rows(s: &Settings) -> Vec<CapabilityRow> {
    let row = |key: &str, label: &str, description: String, p: Permission, enabled: bool| {
        CapabilityRow {
            key: key.to_string(),
            label: label.to_string(),
            description,
            state: if enabled {
                permission_status(p)
            } else {
                PermissionState::Denied
            },
            required: false,
            can_request: false,
            can_open_settings: false,
        }
    };

    let screen_desc = if is_wayland() {
        format!(
            "Wayland: install and enable the GNOME Shell extension \"{GNOME_EXTENSION_UUID}\" \
             so the app can see the active window and take screenshots, then log out and back in."
        )
    } else {
        "Captures periodic screenshots of your screen(s).".to_string()
    };

    vec![
        row(
            "screenshots",
            "Active window & screenshots",
            screen_desc,
            Permission::ScreenRecording,
            s.capture_screenshots,
        ),
        row(
            "keystrokes",
            "Keystroke counts",
            "Counts key presses (never which keys). Needs read access to the keyboard: \
             run `sudo usermod -aG input $USER`, then log out and back in."
                .to_string(),
            Permission::InputMonitoring,
            s.count_keystrokes,
        ),
    ]
}

/// No Settings pane to deep-link on Linux.
pub fn open_settings(_p: Permission) {}

pub fn request_screen_recording() -> bool {
    permission_status(Permission::ScreenRecording) == PermissionState::Granted
}

pub fn request_input_monitoring() -> bool {
    permission_status(Permission::InputMonitoring) == PermissionState::Granted
}

pub fn request_accessibility() -> bool {
    permission_status(Permission::Accessibility) == PermissionState::Granted
}
