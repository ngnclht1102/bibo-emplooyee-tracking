// BiBoTracking Wayland helper (GNOME Shell 45+).
//
// On Wayland an ordinary app cannot see which window is focused or capture the
// screen. GNOME Shell can, so this extension exposes a tiny D-Bus service on the
// session bus that the BiBoTracking desktop app (binary name `ctracking`) calls:
//
//   GetActiveWindow()  -> (app_name, title, pid, wm_class)
//   CaptureScreen()    -> PNG bytes of the whole desktop (all monitors)
//   CaptureWindow()    -> PNG bytes of the focused window
//   Version()          -> interface version
//
// Images are returned as bytes rather than written to a caller-chosen path, so
// the service can't be abused to write files. Every call is checked: only a
// process whose executable is named `ctracking` may use it, so other apps on
// the session bus can't take silent screenshots through this extension.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Shell from 'gi://Shell';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const BUS_NAME = 'com.bibotracker.Tracker1';
const OBJECT_PATH = '/com/bibotracker/Tracker1';
const INTERFACE_VERSION = 1;

// Executable basenames allowed to call the service.
const ALLOWED_EXECUTABLES = ['ctracking'];

const IFACE_XML = `
<node>
  <interface name="com.bibotracker.Tracker1">
    <method name="Version">
      <arg type="u" direction="out" name="version"/>
    </method>
    <method name="GetActiveWindow">
      <arg type="s" direction="out" name="app_name"/>
      <arg type="s" direction="out" name="title"/>
      <arg type="u" direction="out" name="pid"/>
      <arg type="s" direction="out" name="wm_class"/>
    </method>
    <method name="CaptureScreen">
      <arg type="ay" direction="out" name="png"/>
    </method>
    <method name="CaptureWindow">
      <arg type="ay" direction="out" name="png"/>
    </method>
  </interface>
</node>`;

Gio._promisify(Shell.Screenshot.prototype, 'screenshot', 'screenshot_finish');
Gio._promisify(Shell.Screenshot.prototype, 'screenshot_window', 'screenshot_window_finish');
Gio._promisify(Gio.DBusConnection.prototype, 'call', 'call_finish');

const ACCESS_DENIED = 'org.freedesktop.DBus.Error.AccessDenied';
const FAILED = 'org.freedesktop.DBus.Error.Failed';

class TrackerService {
    constructor() {
        this._impl = Gio.DBusExportedObject.wrapJSObject(IFACE_XML, this);
    }

    export() {
        this._impl.export(Gio.DBus.session, OBJECT_PATH);
    }

    unexport() {
        this._impl.unexport();
    }

    // ---- caller check ----

    async _callerAllowed(invocation) {
        try {
            const reply = await Gio.DBus.session.call(
                'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
                'GetConnectionUnixProcessID',
                new GLib.Variant('(s)', [invocation.get_sender()]),
                new GLib.VariantType('(u)'),
                Gio.DBusCallFlags.NONE, -1, null);
            const [pid] = reply.deepUnpack();
            const exe = GLib.file_read_link(`/proc/${pid}/exe`);
            // A replaced binary shows up as "<path> (deleted)".
            const base = GLib.path_get_basename(exe.replace(/ \(deleted\)$/, ''));
            return ALLOWED_EXECUTABLES.includes(base);
        } catch (e) {
            return false;
        }
    }

    async _guard(invocation, fn) {
        if (!await this._callerAllowed(invocation)) {
            invocation.return_dbus_error(ACCESS_DENIED,
                'Only the BiBoTracking app may use this service');
            return;
        }
        try {
            invocation.return_value(await fn());
        } catch (e) {
            invocation.return_dbus_error(FAILED, String(e?.message ?? e));
        }
    }

    // ---- methods ----

    VersionAsync(_params, invocation) {
        // Version is harmless; the app uses it to detect the extension.
        invocation.return_value(new GLib.Variant('(u)', [INTERFACE_VERSION]));
    }

    GetActiveWindowAsync(_params, invocation) {
        this._guard(invocation, async () => {
            const win = global.display.get_focus_window();
            if (!win)
                return new GLib.Variant('(ssus)', ['', '', 0, '']);
            const app = Shell.WindowTracker.get_default().get_window_app(win);
            const appName = app?.get_name() ?? win.get_wm_class() ?? '';
            return new GLib.Variant('(ssus)', [
                appName,
                win.get_title() ?? '',
                Math.max(0, win.get_pid()),
                win.get_wm_class() ?? '',
            ]);
        });
    }

    CaptureScreenAsync(_params, invocation) {
        this._guard(invocation, async () => {
            const stream = Gio.MemoryOutputStream.new_resizable();
            await new Shell.Screenshot().screenshot(false, stream);
            return this._pngVariant(stream);
        });
    }

    CaptureWindowAsync(_params, invocation) {
        this._guard(invocation, async () => {
            if (!global.display.get_focus_window())
                throw new Error('no focused window');
            const stream = Gio.MemoryOutputStream.new_resizable();
            await new Shell.Screenshot().screenshot_window(false, false, stream);
            return this._pngVariant(stream);
        });
    }

    _pngVariant(stream) {
        stream.close(null);
        const bytes = stream.steal_as_bytes();
        return new GLib.Variant('(ay)', [bytes.toArray()]);
    }
}

export default class BiboTrackerExtension extends Extension {
    enable() {
        this._service = new TrackerService();
        this._service.export();
        this._ownerId = Gio.bus_own_name_on_connection(
            Gio.DBus.session, BUS_NAME, Gio.BusNameOwnerFlags.NONE, null, null);
    }

    disable() {
        if (this._ownerId) {
            Gio.bus_unown_name(this._ownerId);
            this._ownerId = 0;
        }
        this._service?.unexport();
        this._service = null;
    }
}
