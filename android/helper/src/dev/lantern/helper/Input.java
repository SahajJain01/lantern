package dev.lantern.helper;

import android.os.SystemClock;
import android.view.InputEvent;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;

import com.genymobile.scrcpy.wrappers.InputManager;
import com.genymobile.scrcpy.wrappers.ServiceManager;

import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;

/**
 * Injects host input into a window's display and focuses its task. Pointer {@code x}/{@code y} are
 * normalized (0..1) and scaled to the display's pixels. Mouse (pointer id 0, or any button held) is
 * {@code SOURCE_MOUSE} with action buttons; touch (id >= 1, no buttons) is {@code SOURCE_TOUCHSCREEN};
 * keys are {@code SOURCE_KEYBOARD}. Every event carries the target display id and is injected
 * asynchronously (mode 0). Single pointer per display (no multi-touch yet). Not thread-safe: the
 * Router calls it from its control thread only.
 */
final class Input implements Injector {
    /** Pure mapping (no Android classes): host tests call this. */
    static final class Policy {
        // android.view.InputDevice.SOURCE_*
        static final int SOURCE_KEYBOARD = 0x101;
        static final int SOURCE_TOUCHSCREEN = 0x1002;
        static final int SOURCE_MOUSE = 0x2002;
        // android.view.MotionEvent.TOOL_TYPE_*
        static final int TOOL_TYPE_FINGER = 1;
        static final int TOOL_TYPE_MOUSE = 3;
        // android.view.MotionEvent.ACTION_*
        static final int ACTION_DOWN = 0;
        static final int ACTION_UP = 1;
        static final int ACTION_MOVE = 2;
        static final int ACTION_CANCEL = 3;
        static final int ACTION_HOVER_MOVE = 7;
        static final int ACTION_SCROLL = 8;
        static final int ACTION_BUTTON_PRESS = 11;
        static final int ACTION_BUTTON_RELEASE = 12;

        private Policy() {
        }

        /** Normalized coordinate to display pixels, kept on the display. */
        static float scale(float n, int size) {
            float v = n * size;
            return Math.max(0f, Math.min(size - 1, v));
        }

        static boolean isTouch(Proto.Pointer p) {
            return p.id != 0 && p.buttons == 0;
        }

        static int source(Proto.Pointer p) {
            return isTouch(p) ? SOURCE_TOUCHSCREEN : SOURCE_MOUSE;
        }

        static int toolType(Proto.Pointer p) {
            return isTouch(p) ? TOOL_TYPE_FINGER : TOOL_TYPE_MOUSE;
        }

        /** Proto.POINTER_* to MotionEvent.ACTION_*. */
        static int motionAction(int a) {
            switch (a) {
                case Proto.POINTER_DOWN:
                    return ACTION_DOWN;
                case Proto.POINTER_UP:
                    return ACTION_UP;
                case Proto.POINTER_MOVE:
                    return ACTION_MOVE;
                case Proto.POINTER_HOVER_MOVE:
                    return ACTION_HOVER_MOVE;
                case Proto.POINTER_CANCEL:
                    return ACTION_CANCEL;
                default:
                    throw new IllegalArgumentException("pointer action " + a);
            }
        }

        /** The one button that changed between two button states (lowest if several), or 0. */
        static int actionButton(int prev, int cur) {
            return Integer.lowestOneBit(prev ^ cur);
        }

        /**
         * The unlock swipe on a {@code w}x{@code h} display: {x0, y0, x1, y1} from (w/2, 0.81h)
         * up to (w/2, 0.22h).
         */
        static float[] swipeUp(int w, int h) {
            return new float[] {w / 2f, 0.81f * h, w / 2f, 0.22f * h};
        }

        /**
         * An unlock event may be injected only if {@code setDisplayId} succeeded ({@code set}) and
         * the event reads back {@code display} ({@code readBack}, null if the read failed). An
         * unbound event goes to the top-focused display, usually a Lantern window, so the PIN
         * would be typed into an app. Throws {@link IllegalStateException} (no keycode in it).
         */
        static void requireBound(boolean set, Integer readBack, int display, String what) {
            if (!set || readBack == null || readBack != display) {
                throw new IllegalStateException("unlock: " + what + " not bound to display " + display);
            }
        }

        /** Proto.KEY_* to KeyEvent.ACTION_* (DOWN 0, UP 1). */
        static int keyAction(int a) {
            switch (a) {
                case Proto.KEY_DOWN:
                    return 0;
                case Proto.KEY_UP:
                    return 1;
                default:
                    throw new IllegalArgumentException("key action " + a);
            }
        }

        /**
         * The Linux evdev code ({@code KEY_*} in linux/input-event-codes.h) of Android keycode
         * {@code keycode}, for every keycode host/lantern/src/window/keymap.rs sends; 0 for any
         * other. Matches Android's Generic.kl ({@code KEYCODE_X} to {@code KEY_X}).
         */
        static int scanCode(int keycode) {
            if (keycode >= 29 && keycode <= 54) { // KEYCODE_A..KEYCODE_Z
                return LETTER_SCAN[keycode - 29];
            }
            if (keycode == 7) { // KEYCODE_0
                return 11; // KEY_0
            }
            if (keycode >= 8 && keycode <= 16) { // KEYCODE_1..KEYCODE_9
                return keycode - 6; // KEY_1 2 .. KEY_9 10
            }
            if (keycode >= 131 && keycode <= 140) { // KEYCODE_F1..KEYCODE_F10
                return keycode - 72; // KEY_F1 59 .. KEY_F10 68
            }
            if (keycode >= 144 && keycode <= 153) { // KEYCODE_NUMPAD_0..KEYCODE_NUMPAD_9
                return NUMPAD_SCAN[keycode - 144];
            }
            switch (keycode) {
                case 4: return 158; // BACK -> KEY_BACK
                case 19: return 103; // DPAD_UP -> KEY_UP
                case 20: return 108; // DPAD_DOWN -> KEY_DOWN
                case 21: return 105; // DPAD_LEFT -> KEY_LEFT
                case 22: return 106; // DPAD_RIGHT -> KEY_RIGHT
                case 24: return 115; // VOLUME_UP -> KEY_VOLUMEUP
                case 25: return 114; // VOLUME_DOWN -> KEY_VOLUMEDOWN
                case 55: return 51; // COMMA
                case 56: return 52; // PERIOD -> KEY_DOT
                case 57: return 56; // ALT_LEFT -> KEY_LEFTALT
                case 58: return 100; // ALT_RIGHT -> KEY_RIGHTALT
                case 59: return 42; // SHIFT_LEFT -> KEY_LEFTSHIFT
                case 60: return 54; // SHIFT_RIGHT -> KEY_RIGHTSHIFT
                case 61: return 15; // TAB
                case 62: return 57; // SPACE
                case 66: return 28; // ENTER
                case 67: return 14; // DEL -> KEY_BACKSPACE
                case 68: return 41; // GRAVE
                case 69: return 12; // MINUS
                case 70: return 13; // EQUALS -> KEY_EQUAL
                case 71: return 26; // LEFT_BRACKET -> KEY_LEFTBRACE
                case 72: return 27; // RIGHT_BRACKET -> KEY_RIGHTBRACE
                case 73: return 43; // BACKSLASH
                case 74: return 39; // SEMICOLON
                case 75: return 40; // APOSTROPHE
                case 76: return 53; // SLASH
                case 82: return 139; // MENU -> KEY_MENU
                case 85: return 164; // MEDIA_PLAY_PAUSE -> KEY_PLAYPAUSE
                case 86: return 166; // MEDIA_STOP -> KEY_STOPCD
                case 87: return 163; // MEDIA_NEXT -> KEY_NEXTSONG
                case 88: return 165; // MEDIA_PREVIOUS -> KEY_PREVIOUSSONG
                case 92: return 104; // PAGE_UP -> KEY_PAGEUP
                case 93: return 109; // PAGE_DOWN -> KEY_PAGEDOWN
                case 111: return 1; // ESCAPE -> KEY_ESC
                case 112: return 111; // FORWARD_DEL -> KEY_DELETE
                case 113: return 29; // CTRL_LEFT -> KEY_LEFTCTRL
                case 114: return 97; // CTRL_RIGHT -> KEY_RIGHTCTRL
                case 115: return 58; // CAPS_LOCK -> KEY_CAPSLOCK
                case 116: return 70; // SCROLL_LOCK -> KEY_SCROLLLOCK
                case 117: return 125; // META_LEFT -> KEY_LEFTMETA
                case 118: return 126; // META_RIGHT -> KEY_RIGHTMETA
                case 120: return 99; // SYSRQ (PrintScreen) -> KEY_SYSRQ
                case 121: return 119; // BREAK (Pause) -> KEY_PAUSE
                case 122: return 102; // MOVE_HOME -> KEY_HOME
                case 123: return 107; // MOVE_END -> KEY_END
                case 124: return 110; // INSERT
                case 141: return 87; // F11
                case 142: return 88; // F12
                case 143: return 69; // NUM_LOCK -> KEY_NUMLOCK
                case 154: return 98; // NUMPAD_DIVIDE -> KEY_KPSLASH
                case 155: return 55; // NUMPAD_MULTIPLY -> KEY_KPASTERISK
                case 156: return 74; // NUMPAD_SUBTRACT -> KEY_KPMINUS
                case 157: return 78; // NUMPAD_ADD -> KEY_KPPLUS
                case 158: return 83; // NUMPAD_DOT -> KEY_KPDOT
                case 159: return 121; // NUMPAD_COMMA -> KEY_KPCOMMA
                case 160: return 96; // NUMPAD_ENTER -> KEY_KPENTER
                case 161: return 117; // NUMPAD_EQUALS -> KEY_KPEQUAL
                case 164: return 113; // VOLUME_MUTE -> KEY_MUTE
                default: return 0;
            }
        }

        /** android.view.KeyCharacterMap.VIRTUAL_KEYBOARD: the device id of injected keys. */
        static final int VIRTUAL_KEYBOARD = -1;

        /**
         * The {@code KeyEvent} constructor arguments for a host key, {action, keycode, repeat, meta,
         * deviceId, scanCode, flags, source}: the virtual keyboard's device id and the keycode's Linux
         * scan code ({@link #scanCode}), so apps that read the scan code (e.g. Ctrl shortcuts) see a
         * real key. Keycode, meta and repeat pass through unchanged.
         */
        static int[] keyEventArgs(Proto.Key k) {
            return new int[] {keyAction(k.action), k.keycode, k.repeat, k.meta, VIRTUAL_KEYBOARD,
                scanCode(k.keycode), 0, SOURCE_KEYBOARD};
        }

        /**
         * Whether an ordinary input event may be injected: only if {@code setDisplayId} succeeded
         * ({@code set}). An unbound event goes to the top-focused display (another window), so it
         * is dropped instead.
         */
        static boolean boundOrDrop(boolean set) {
            return set;
        }

        /** KEY_A..KEY_Z for KEYCODE_A..KEYCODE_Z (evdev follows the QWERTY layout). */
        private static final int[] LETTER_SCAN = {
            30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45,
            21, 44,
        };

        /** KEY_KP0..KEY_KP9 for KEYCODE_NUMPAD_0..KEYCODE_NUMPAD_9. */
        private static final int[] NUMPAD_SCAN = {82, 79, 80, 81, 75, 76, 77, 71, 72, 73};
    }

    private static final class State {
        long downTime;
        int buttons;
    }

    private final InputManager im = ServiceManager.getInputManager();
    private final Map<Integer, State> states = new HashMap<>();
    /** Displays whose last event could not be bound (logged once per stretch). */
    private final Set<Integer> unbound = new HashSet<>();

    /** A single-pointer MotionEvent for {@code p} at the display's pixel size (no display id set). */
    static MotionEvent toMotion(Proto.Pointer p, int w, int h, long downTime) {
        return motion(Policy.motionAction(p.action), downTime, Policy.scale(p.x, w), Policy.scale(p.y, h),
            p.pressure, p.buttons, Policy.source(p), Policy.toolType(p), 0, 0);
    }

    private static MotionEvent motion(int action, long downTime, float x, float y, float pressure,
            int buttonState, int source, int tool, float hScroll, float vScroll) {
        MotionEvent.PointerProperties props = new MotionEvent.PointerProperties();
        props.id = 0;
        props.toolType = tool;
        MotionEvent.PointerCoords coords = new MotionEvent.PointerCoords();
        coords.x = x;
        coords.y = y;
        coords.pressure = pressure;
        coords.size = 1f;
        if (action == Policy.ACTION_SCROLL) {
            coords.setAxisValue(MotionEvent.AXIS_HSCROLL, hScroll);
            coords.setAxisValue(MotionEvent.AXIS_VSCROLL, vScroll);
        }
        return MotionEvent.obtain(downTime, SystemClock.uptimeMillis(), action, 1,
            new MotionEvent.PointerProperties[] {props}, new MotionEvent.PointerCoords[] {coords},
            0, buttonState, 1f, 1f, 0, 0, source, 0);
    }

    @Override
    public void inject(int displayId, int w, int h, Proto.InputEvent e) {
        State s = states.computeIfAbsent(displayId, k -> new State());
        if (e instanceof Proto.Pointer) {
            pointer(displayId, w, h, (Proto.Pointer) e, s);
        } else if (e instanceof Proto.Scroll) {
            Proto.Scroll sc = (Proto.Scroll) e;
            long now = SystemClock.uptimeMillis();
            send(displayId, motion(Policy.ACTION_SCROLL, now, Policy.scale(sc.x, w), Policy.scale(sc.y, h), 0f,
                s.buttons, Policy.SOURCE_MOUSE, Policy.TOOL_TYPE_MOUSE, sc.h, sc.v));
        } else if (e instanceof Proto.Key) {
            Proto.Key k = (Proto.Key) e;
            long now = SystemClock.uptimeMillis();
            int[] a = Policy.keyEventArgs(k);
            send(displayId, new KeyEvent(now, now, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]));
        }
    }

    private void pointer(int displayId, int w, int h, Proto.Pointer p, State s) {
        long now = SystemClock.uptimeMillis();
        float x = Policy.scale(p.x, w);
        float y = Policy.scale(p.y, h);
        int source = Policy.source(p);
        int tool = Policy.toolType(p);
        if (Policy.isTouch(p)) {
            if (p.action == Proto.POINTER_DOWN) {
                s.downTime = now;
            }
            float pressure = p.action == Proto.POINTER_UP ? 0f : (p.pressure > 0 ? p.pressure : 1f);
            send(displayId, motion(Policy.motionAction(p.action), s.downTime, x, y, pressure, 0, source, tool, 0, 0));
            return;
        }
        int prev = s.buttons;
        int changed = Policy.actionButton(prev, p.buttons);
        switch (p.action) {
            case Proto.POINTER_DOWN:
                if (prev == 0) {
                    s.downTime = now;
                    send(displayId, motion(Policy.ACTION_DOWN, s.downTime, x, y, 1f, p.buttons, source, tool, 0, 0));
                }
                if (changed != 0) {
                    MotionEvent press = motion(Policy.ACTION_BUTTON_PRESS, s.downTime, x, y, 1f, p.buttons, source,
                        tool, 0, 0);
                    InputManager.setActionButton(press, changed);
                    send(displayId, press);
                }
                break;
            case Proto.POINTER_UP:
                if (changed != 0) {
                    MotionEvent release = motion(Policy.ACTION_BUTTON_RELEASE, s.downTime, x, y, 1f, p.buttons,
                        source, tool, 0, 0);
                    InputManager.setActionButton(release, changed);
                    send(displayId, release);
                }
                if (p.buttons == 0) {
                    send(displayId, motion(Policy.ACTION_UP, s.downTime, x, y, 0f, 0, source, tool, 0, 0));
                }
                break;
            case Proto.POINTER_MOVE:
                if (prev == 0) {
                    send(displayId, motion(Policy.ACTION_HOVER_MOVE, now, x, y, 0f, 0, source, tool, 0, 0));
                } else {
                    send(displayId, motion(Policy.ACTION_MOVE, s.downTime, x, y, 1f, prev, source, tool, 0, 0));
                }
                return; // a move does not change the button state
            case Proto.POINTER_HOVER_MOVE:
                send(displayId, motion(Policy.ACTION_HOVER_MOVE, now, x, y, 0f, 0, source, tool, 0, 0));
                return;
            case Proto.POINTER_CANCEL:
                send(displayId, motion(Policy.ACTION_CANCEL, s.downTime, x, y, 0f, 0, source, tool, 0, 0));
                s.buttons = 0;
                return;
            default:
                return;
        }
        s.buttons = p.buttons;
    }

    /**
     * Injects {@code ev} on {@code displayId}, or drops it if it can't be bound to that display
     * (it would otherwise reach whichever display has focus). Never logs a keycode.
     */
    private void send(int displayId, InputEvent ev) {
        if (!Policy.boundOrDrop(InputManager.setDisplayId(ev, displayId))) {
            if (unbound.add(displayId)) {
                Droid.log("input: event not bound to display " + displayId + "; dropped");
            }
            return;
        }
        unbound.remove(displayId);
        if (!im.injectInputEvent(ev, InputManager.INJECT_INPUT_EVENT_MODE_ASYNC)) {
            Droid.log("input: inject failed display=" + displayId + " " + (ev instanceof KeyEvent ? "key" : ev));
        }
    }

    /**
     * The Unlocker's input: keys and a touch swipe injected on an explicit display (always display
     * 0 there), each event waited for until dispatched so the digits land in order. Throws
     * {@link IllegalStateException} if an injection fails. Never logs a keycode (digits are a PIN).
     */
    static final class DisplayKeys implements Unlocker.Keys {
        static final long SWIPE_MS = 200;
        static final int SWIPE_STEPS = 10;

        private final InputManager im = ServiceManager.getInputManager();

        @Override
        public void key(int display, int keycode) {
            long now = SystemClock.uptimeMillis();
            for (int action : new int[] {Policy.keyAction(Proto.KEY_DOWN), Policy.keyAction(Proto.KEY_UP)}) {
                inject(display, new KeyEvent(now, SystemClock.uptimeMillis(), action, keycode, 0, 0,
                    KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, Policy.SOURCE_KEYBOARD), "key");
            }
        }

        @Override
        public void swipeUp(int display) {
            com.genymobile.scrcpy.display.DisplayInfo info = ServiceManager.getDisplayManager().getDisplayInfo(display);
            if (info == null) {
                throw new IllegalStateException("no display info for display " + display);
            }
            float[] s = Policy.swipeUp(info.getSize().getWidth(), info.getSize().getHeight());
            long down = SystemClock.uptimeMillis();
            inject(display, touch(Policy.ACTION_DOWN, down, s[0], s[1], 1f), "swipe");
            for (int i = 1; i <= SWIPE_STEPS; i++) {
                SystemClock.sleep(SWIPE_MS / SWIPE_STEPS);
                float f = (float) i / SWIPE_STEPS;
                inject(display, touch(Policy.ACTION_MOVE, down, s[0] + (s[2] - s[0]) * f, s[1] + (s[3] - s[1]) * f, 1f),
                    "swipe");
            }
            inject(display, touch(Policy.ACTION_UP, down, s[2], s[3], 0f), "swipe");
        }

        private static MotionEvent touch(int action, long down, float x, float y, float pressure) {
            return motion(action, down, x, y, pressure, 0, Policy.SOURCE_TOUCHSCREEN, Policy.TOOL_TYPE_FINGER, 0, 0);
        }

        private void inject(int display, InputEvent ev, String what) {
            boolean set = InputManager.setDisplayId(ev, display);
            Policy.requireBound(set, displayIdOf(ev), display, what);
            if (!im.injectInputEvent(ev, InputManager.INJECT_INPUT_EVENT_MODE_WAIT_FOR_FINISH)) {
                throw new IllegalStateException("unlock: inject " + what + " failed on display " + display);
            }
        }

        /** The event's display id ({@code InputEvent.getDisplayId()}, hidden), null if unreadable. */
        private static Integer displayIdOf(InputEvent ev) {
            try {
                return (Integer) InputEvent.class.getMethod("getDisplayId").invoke(ev);
            } catch (ReflectiveOperationException | ClassCastException e) {
                Droid.log("unlock: display id read back failed: " + e.getClass().getName());
                return null;
            }
        }
    }

    /** IActivityTaskManager.setFocusedTask(taskId). */
    @Override
    public void focus(int taskId) {
        try {
            Object atm = Class.forName("android.app.ActivityTaskManager").getMethod("getService").invoke(null);
            atm.getClass().getMethod("setFocusedTask", int.class).invoke(atm, taskId);
        } catch (ReflectiveOperationException e) {
            Droid.log("focus: setFocusedTask " + taskId + " failed: " + e);
        }
    }
}
