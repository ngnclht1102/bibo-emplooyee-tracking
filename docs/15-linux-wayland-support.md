# Linux support (X11 + GNOME Wayland)

Status: **implemented in `platform/linux.rs`, tested on Fedora 45 / GNOME 51 (Wayland).**

## Why Wayland needs a helper

On Wayland an ordinary client cannot read the focused window or capture the
screen — that's the point of Wayland's security model. `active-win-pos-rs` and
`xcap` only work on X11 there. The compositor (GNOME Shell) *can* do both, so we
ship a small GNOME Shell extension that runs inside the Shell and offers those two
things to the desktop app over the session D-Bus. This is the same approach
Hubstaff uses on GNOME Wayland.

```
ctracking (Tauri app)  ──session D-Bus──▶  GNOME Shell extension (bibo-tracker@bibotracker.com)
  platform/linux.rs                         com.bibotracker.Tracker1
                                              GetActiveWindow  → (app, title, pid, wm_class)
                                              CaptureScreen    → PNG bytes (all monitors)
                                              CaptureWindow    → PNG bytes (focused window)
                                              Version          → u32
```

## What each signal uses on Linux

| Signal | X11 | GNOME Wayland |
|---|---|---|
| Active app / window | `active-win-pos-rs` | extension `GetActiveWindow` |
| Screenshots (normal) | `xcap` per monitor | extension `CaptureScreen` (one image, whole desktop) |
| Screenshots (privacy, active window) | `xcap` window | extension `CaptureWindow` |
| Idle time | Mutter `org.gnome.Mutter.IdleMonitor` (GNOME); `0` elsewhere | same |
| Keystroke counts | evdev `/dev/input/event*` | same |

Session type comes from `XDG_SESSION_TYPE` (fallback: `WAYLAND_DISPLAY`).

## Security / privacy of the extension

- **Only the BiBo app may call it.** Every call resolves the caller's PID via
  `org.freedesktop.DBus.GetConnectionUnixProcessID` and checks that
  `/proc/<pid>/exe` is named `ctracking`. Anything else gets
  `org.freedesktop.DBus.Error.AccessDenied`, so other apps on the session bus
  can't use it to take silent screenshots. (`Version` is open so the app can
  detect the extension.)
- **No file paths.** Images are returned as bytes, so the service can't be used
  to write files anywhere.
- **Key counts only.** The evdev reader counts `EV_KEY` press events
  (`value == 1`); the key code is never read into any stored value. Reading
  `/dev/input` needs the user in the `input` group, which also gives that user
  read access to raw input — the Setup row says so.

## User setup (one time)

1. Install and enable the extension (from the repo, until it is on
   extensions.gnome.org):
   ```bash
   cp -r apps/gnome-extension/bibo-tracker@bibotracker.com ~/.local/share/gnome-shell/extensions/
   gnome-extensions enable bibo-tracker@bibotracker.com
   ```
   then log out and back in (Wayland Shell can't load new extensions live).
2. For keystroke counts: `sudo usermod -aG input $USER`, then log out and back in.

Until each step is done, the matching Setup row reports `denied` and that tracker
idles (it re-checks every few seconds), exactly like a missing macOS permission.

## Testing

Tested without touching the real desktop by running a nested headless shell in a
private D-Bus session:

```bash
dbus-run-session -- gnome-shell --headless --virtual-monitor 1280x720 --wayland-display=test-0
```

with an isolated `HOME`/`XDG_*`, the extension enabled via `gnome-extensions enable`,
and the app started with `WAYLAND_DISPLAY=test-0 XDG_SESSION_TYPE=wayland`.
Results on GNOME 51:

- `activity_sample` rows carried real app names and titles of Wayland windows
  (e.g. `Text Editor` / `New Document (Draft) - Text Editor`, `zenity` / its title).
- `screenshot` rows every interval, 1280×720 WebP, real desktop content (not black).
- A non-`ctracking` caller was refused with `AccessDenied` for every method but `Version`.

Not yet tested: keystroke counting with a real keyboard in the `input` group,
multi-monitor layouts, other Wayland desktops (KDE, Sway — not supported by the
extension; they'd need their own helper or the xdg-desktop-portal ScreenCast path).

## Not done here

- Packaging the extension for extensions.gnome.org and bundling it in the
  AppImage/deb (installer could drop it into `~/.local/share/gnome-shell/extensions`).
- Frontend copy: Settings/WhatsNew pick "windows" or "macos" from the user agent;
  Linux currently gets the macOS strings.
