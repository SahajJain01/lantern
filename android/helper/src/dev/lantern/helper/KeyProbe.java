package dev.lantern.helper;

import android.os.SystemClock;
import android.view.InputEvent;
import android.view.KeyEvent;

import com.genymobile.scrcpy.wrappers.InputManager;
import com.genymobile.scrcpy.wrappers.ServiceManager;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * Field probe for Ctrl shortcuts (HANDOFF field finding 3): types a marker word and then
 * Ctrl+Backspace in one encoding per variant into the focused field of a Lantern display, so the
 * readout of that field tells which encoding the app (Windows App's remote session) honours. A
 * variant whose Ctrl+Backspace works deletes its marker {@code v<k>}. Run by tools/key_probe.py:
 * <pre>CLASSPATH=&lt;helper jar&gt; app_process / dev.lantern.helper.KeyProbe display=&lt;N&gt; [variants=0,1,2 | end]</pre>
 * Needs the shell uid; never runs on its own. Every event must be bound to the display (fail
 * closed: exit 2 before any unbound event is injected). Logs no keycodes.
 */
final class KeyProbe {
    /** Variant names, by number: today's encoding, scan codes, scan codes with deviceId 0. */
    static final String[] NAMES = {"lantern-now", "scan", "scan-dev0"};

    /** META_CTRL_ON | META_CTRL_LEFT_ON. */
    static final int META_CTRL = 0x3000;
    /** Pause between variants. */
    static final long PAUSE_MS = 300;

    // android.view.KeyEvent.KEYCODE_*
    private static final int KEYCODE_0 = 7;
    private static final int KEYCODE_D = 32;
    private static final int KEYCODE_E = 33;
    private static final int KEYCODE_N = 42;
    private static final int KEYCODE_V = 50;
    private static final int KEYCODE_SPACE = 62;
    private static final int KEYCODE_DEL = 67;
    private static final int KEYCODE_CTRL_LEFT = 113;
    /** KeyCharacterMap.VIRTUAL_KEYBOARD. */
    private static final int VIRTUAL_KEYBOARD = -1;

    /** One key event to inject. */
    static final class Key {
        final int action;
        final int keycode;
        final int meta;
        final int deviceId;
        final int scanCode;

        Key(int action, int keycode, int meta, int deviceId, int scanCode) {
            this.action = action;
            this.keycode = keycode;
            this.meta = meta;
            this.deviceId = deviceId;
            this.scanCode = scanCode;
        }
    }

    private KeyProbe() {
    }

    /**
     * Variant {@code variant}'s events: the marker {@code " v<variant>"} in today's encoding, then
     * Ctrl+Backspace in the variant's encoding.
     */
    static List<Key> plan(int variant) {
        if (variant < 0 || variant >= NAMES.length) {
            throw new IllegalArgumentException("variant " + variant);
        }
        List<Key> keys = new ArrayList<>();
        typed(keys, KEYCODE_SPACE, KEYCODE_V, KEYCODE_0 + variant);
        boolean scan = variant >= 1;
        int device = variant == 2 ? 0 : VIRTUAL_KEYBOARD;
        int ctrlScan = scan ? Input.Policy.scanCode(KEYCODE_CTRL_LEFT) : 0;
        int delScan = scan ? Input.Policy.scanCode(KEYCODE_DEL) : 0;
        int down = Input.Policy.keyAction(Proto.KEY_DOWN);
        int up = Input.Policy.keyAction(Proto.KEY_UP);
        keys.add(new Key(down, KEYCODE_CTRL_LEFT, META_CTRL, device, ctrlScan));
        keys.add(new Key(down, KEYCODE_DEL, META_CTRL, device, delScan));
        keys.add(new Key(up, KEYCODE_DEL, META_CTRL, device, delScan));
        keys.add(new Key(up, KEYCODE_CTRL_LEFT, 0, device, ctrlScan));
        return Collections.unmodifiableList(keys);
    }

    /** The end marker {@code " end"} in today's encoding. */
    static List<Key> end() {
        List<Key> keys = new ArrayList<>();
        typed(keys, KEYCODE_SPACE, KEYCODE_E, KEYCODE_N, KEYCODE_D);
        return Collections.unmodifiableList(keys);
    }

    /** Each keycode down and up, meta 0, VIRTUAL_KEYBOARD, scan 0 (what Lantern sends today). */
    private static void typed(List<Key> keys, int... keycodes) {
        for (int k : keycodes) {
            keys.add(new Key(Input.Policy.keyAction(Proto.KEY_DOWN), k, 0, VIRTUAL_KEYBOARD, 0));
            keys.add(new Key(Input.Policy.keyAction(Proto.KEY_UP), k, 0, VIRTUAL_KEYBOARD, 0));
        }
    }

    /**
     * {@code display=<N>} with N >= 1 (a Lantern display), or null if absent, malformed or 0: the
     * probe never types on the phone's own screen.
     */
    static Integer display(String[] args) {
        String v = value(args, "display=");
        if (v == null || v.isEmpty() || v.length() > 9 || !v.chars().allMatch(Character::isDigit)) {
            return null;
        }
        int n = Integer.parseInt(v);
        return n >= 1 ? n : null;
    }

    /**
     * The Ctrl up to send if injection stopped after the first {@code sent} keys of {@code keys}
     * with a Ctrl down still pressed (the plan's own Ctrl up, meta 0), else null.
     */
    static Key release(List<Key> keys, int sent) {
        int down = Input.Policy.keyAction(Proto.KEY_DOWN);
        Key held = null;
        for (int i = 0; i < sent && i < keys.size(); i++) {
            Key k = keys.get(i);
            if (k.keycode == KEYCODE_CTRL_LEFT) {
                held = k.action == down ? k : null;
            }
        }
        return held == null ? null
            : new Key(Input.Policy.keyAction(Proto.KEY_UP), held.keycode, 0, held.deviceId, held.scanCode);
    }

    /** {@code variants=<k>,<k>...} (each a known variant), default all; null if malformed. */
    static List<Integer> variants(String[] args) {
        String v = value(args, "variants=");
        List<Integer> out = new ArrayList<>();
        if (v == null) {
            for (int k = 0; k < NAMES.length; k++) {
                out.add(k);
            }
            return out;
        }
        for (String part : v.split(",", -1)) {
            if (part.length() != 1 || part.charAt(0) < '0' || part.charAt(0) >= '0' + NAMES.length) {
                return null;
            }
            out.add(part.charAt(0) - '0');
        }
        return out;
    }

    /** The bare argument {@code end}: type only the end marker. */
    static boolean endOnly(String[] args) {
        for (String a : args) {
            if (a.equals("end")) {
                return true;
            }
        }
        return false;
    }

    private static String value(String[] args, String prefix) {
        for (String a : args) {
            if (a.startsWith(prefix)) {
                return a.substring(prefix.length());
            }
        }
        return null;
    }

    public static void main(String[] args) {
        Integer display = display(args);
        List<Integer> variants = variants(args);
        if (display == null || variants == null) {
            System.out.println("probe: usage: KeyProbe display=<N> [variants=0,1,2 | end]"
                + " (N >= 1: a Lantern display, never the phone's own display 0)");
            System.exit(2);
            return;
        }
        System.exit(Device.run(display, endOnly(args) ? null : variants));
    }

    /**
     * The Android side, in its own class so host tests can load {@link KeyProbe} without
     * android.jar.
     */
    private static final class Device {
        private Device() {
        }

        /** Types the variants (or, if null, the end marker) on {@code display}; the exit status. */
        static int run(int display, List<Integer> variants) {
            Droid.prepare();
            InputManager im = ServiceManager.getInputManager();
            try {
                if (variants == null) {
                    send(im, display, end());
                } else {
                    for (int v : variants) {
                        send(im, display, plan(v));
                        System.out.println("probe: variant " + v + " " + NAMES[v] + " sent");
                        System.out.flush();
                        SystemClock.sleep(PAUSE_MS);
                    }
                }
            } catch (Unbound e) {
                System.out.println("probe: not bound to display " + display);
                return 2;
            } catch (IllegalStateException e) {
                System.out.println("probe: inject failed on display " + display);
                return 1;
            }
            System.out.println("probe: done");
            return 0;
        }

        /**
         * Injects {@code keys} bound to {@code display}. If one fails with a Ctrl down still
         * pressed, sends a best-effort Ctrl up (bound too, or not at all) so the display's app
         * isn't left with Ctrl held.
         */
        private static void send(InputManager im, int display, List<Key> keys) {
            int sent = 0;
            boolean ok = false;
            try {
                for (Key k : keys) {
                    inject(im, display, k);
                    sent++;
                }
                ok = true;
            } finally {
                Key up = ok ? null : release(keys, sent);
                if (up != null) {
                    try {
                        inject(im, display, up);
                    } catch (RuntimeException ignored) {
                        // Best effort: the original failure is what gets reported.
                    }
                }
            }
        }

        private static void inject(InputManager im, int display, Key k) {
            long now = SystemClock.uptimeMillis();
            KeyEvent ev = new KeyEvent(now, now, k.action, k.keycode, 0, k.meta, k.deviceId, k.scanCode, 0,
                Input.Policy.SOURCE_KEYBOARD);
            boolean set = InputManager.setDisplayId(ev, display);
            try {
                Input.Policy.requireBound(set, displayIdOf(ev), display, "key");
            } catch (IllegalStateException e) {
                throw new Unbound();
            }
            if (!im.injectInputEvent(ev, InputManager.INJECT_INPUT_EVENT_MODE_WAIT_FOR_FINISH)) {
                throw new IllegalStateException("inject failed");
            }
        }

        /** The event's display id ({@code InputEvent.getDisplayId()}, hidden), null if unreadable. */
        private static Integer displayIdOf(InputEvent ev) {
            try {
                return (Integer) InputEvent.class.getMethod("getDisplayId").invoke(ev);
            } catch (ReflectiveOperationException | ClassCastException e) {
                return null;
            }
        }
    }

    /** An event could not be bound to the display; nothing of it was injected. */
    private static final class Unbound extends RuntimeException {
        Unbound() {
            super(null, null, false, false);
        }
    }
}
