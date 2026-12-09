# BiBoTracking GNOME Shell extension

Lets the BiBoTracking desktop app see the focused window and take screenshots on
GNOME **Wayland** (GNOME Shell 45–51), where apps can't do that on their own.
Only the BiBoTracking app (`ctracking`) is allowed to call it.

Install:

```bash
cp -r bibo-tracker@bibotracker.com ~/.local/share/gnome-shell/extensions/
gnome-extensions enable bibo-tracker@bibotracker.com
```

Then log out and back in. Design, D-Bus interface and test notes:
[docs/15-linux-wayland-support.md](../../docs/15-linux-wayland-support.md).
