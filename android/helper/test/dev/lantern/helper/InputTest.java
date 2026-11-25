package dev.lantern.helper;

/** Host-JVM tests for {@link Input.Policy}: pure mapping, no Android classes. */
public final class InputTest {
    private static Proto.Pointer ptr(int action, long id, float x, float y, int buttons) {
        return new Proto.Pointer(action, id, x, y, buttons, 1f);
    }

    static void scalesNormalizedToDisplayPixels() {
        eq(640f, Input.Policy.scale(0.5f, 1280), "x");
        eq(200f, Input.Policy.scale(0.25f, 800), "y");
        // Edges stay on the display: 1.0 maps to the last pixel, out-of-range clamps.
        eq(1279f, Input.Policy.scale(1f, 1280), "x=1");
        eq(0f, Input.Policy.scale(-0.2f, 1280), "x<0");
        eq(799f, Input.Policy.scale(3f, 800), "y>1");
    }

    static void mouseVsTouchSource() {
        // Mouse: pointer id 0 (whatever the buttons), or any id with a button held.
        Proto.Pointer click = ptr(Proto.POINTER_DOWN, 0, .5f, .5f, 1);
        Proto.Pointer release = ptr(Proto.POINTER_UP, 0, .5f, .5f, 0);
        Proto.Pointer hover = ptr(Proto.POINTER_HOVER_MOVE, 0, .5f, .5f, 0);
        Proto.Pointer stylusButton = ptr(Proto.POINTER_DOWN, 3, .5f, .5f, 2);
        // Touch: id >= 1 and no buttons.
        Proto.Pointer finger = ptr(Proto.POINTER_DOWN, 1, .5f, .5f, 0);
        Proto.Pointer finger2 = ptr(Proto.POINTER_MOVE, 7, .5f, .5f, 0);
        for (Proto.Pointer p : new Proto.Pointer[] {click, release, hover, stylusButton}) {
            eq(Input.Policy.SOURCE_MOUSE, Input.Policy.source(p), "mouse source id=" + p.id);
            eq(Input.Policy.TOOL_TYPE_MOUSE, Input.Policy.toolType(p), "mouse tool id=" + p.id);
        }
        for (Proto.Pointer p : new Proto.Pointer[] {finger, finger2}) {
            eq(Input.Policy.SOURCE_TOUCHSCREEN, Input.Policy.source(p), "touch source id=" + p.id);
            eq(Input.Policy.TOOL_TYPE_FINGER, Input.Policy.toolType(p), "touch tool id=" + p.id);
        }
        // Android constants (InputDevice / MotionEvent), pinned so a typo can't hide.
        eq(0x2002, Input.Policy.SOURCE_MOUSE, "SOURCE_MOUSE");
        eq(0x1002, Input.Policy.SOURCE_TOUCHSCREEN, "SOURCE_TOUCHSCREEN");
        eq(0x101, Input.Policy.SOURCE_KEYBOARD, "SOURCE_KEYBOARD");
    }

    static void pointerActionMapping() {
        eq(0, Input.Policy.motionAction(Proto.POINTER_DOWN), "down");
        eq(1, Input.Policy.motionAction(Proto.POINTER_UP), "up");
        eq(2, Input.Policy.motionAction(Proto.POINTER_MOVE), "move");
        eq(7, Input.Policy.motionAction(Proto.POINTER_HOVER_MOVE), "hover");
        eq(3, Input.Policy.motionAction(Proto.POINTER_CANCEL), "cancel");
    }

    static void actionButtonIsTheChangedButton() {
        eq(1, Input.Policy.actionButton(0, 1), "primary press");
        eq(1, Input.Policy.actionButton(1, 0), "primary release");
        eq(2, Input.Policy.actionButton(1, 3), "secondary press while primary held");
        eq(0, Input.Policy.actionButton(1, 1), "no change");
    }

    static void keyActionMapping() {
        eq(0, Input.Policy.keyAction(Proto.KEY_DOWN), "down");
        eq(1, Input.Policy.keyAction(Proto.KEY_UP), "up");
    }

    /** The unlock swipe: (w/2, 0.81h) up to (w/2, 0.22h) on display 0's real size. */
    static void swipeUpGeometry() {
        float[] s = Input.Policy.swipeUp(1220, 2712);
        eq(610f, s[0], "x0");
        eq(Math.round(0.81f * 2712), Math.round(s[1]), "y0");
        eq(610f, s[2], "x1");
        eq(Math.round(0.22f * 2712), Math.round(s[3]), "y1");
    }

    /**
     * An unlock event is injected only if setDisplayId succeeded and the event reads back that
     * display; otherwise it would go to the top-focused display (a Lantern window).
     */
    static void unlockEventMustBeBound() {
        Input.Policy.requireBound(true, 0, 0, "key"); // bound: no throw
        expectUnbound(() -> Input.Policy.requireBound(false, 0, 0, "key"), "setDisplayId failed");
        expectUnbound(() -> Input.Policy.requireBound(true, 12, 0, "key"), "read back another display");
        expectUnbound(() -> Input.Policy.requireBound(true, null, 0, "swipe"), "read back failed");
    }

    /** Android keycodes to Linux evdev codes ({@code KEY_*} in linux/input-event-codes.h). */
    static void scanCodesMatchLinux() {
        int[][] pairs = {
            {29, 30}, // A
            {31, 46}, // C
            {50, 47}, // V
            {54, 44}, // Z
            {67, 14}, // DEL -> KEY_BACKSPACE
            {66, 28}, // ENTER
            {61, 15}, // TAB
            {62, 57}, // SPACE
            {111, 1}, // ESCAPE
            {112, 111}, // FORWARD_DEL -> KEY_DELETE
            {113, 29}, // CTRL_LEFT -> KEY_LEFTCTRL
            {114, 97}, // CTRL_RIGHT -> KEY_RIGHTCTRL
            {59, 42}, // SHIFT_LEFT
            {57, 56}, // ALT_LEFT
            {117, 125}, // META_LEFT -> KEY_LEFTMETA
            {19, 103}, // DPAD_UP -> KEY_UP
            {7, 11}, // 0
            {8, 2}, // 1
            {131, 59}, // F1
            {4, 158}, // BACK
        };
        for (int[] p : pairs) {
            eq(p[1], Input.Policy.scanCode(p[0]), "scanCode(" + p[0] + ")");
        }
        eq(0, Input.Policy.scanCode(999), "unknown keycode");
    }

    /**
     * Every Android keycode the window sends, copied from host/lantern/src/window/keymap.rs
     * ({@code android_keycode} plus {@code KEYCODE_BACK}/{@code KEYCODE_ESCAPE}); keep in sync.
     */
    static final int[] WINDOW_KEYCODES = {
        29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52,
        53, 54, // A..Z
        7, 8, 9, 10, 11, 12, 13, 14, 15, 16, // 0..9
        131, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141, 142, // F1..F12
        19, 20, 21, 22, // arrows
        66, 111, 67, 61, 62, 112, 124, 122, 123, 92, 93, // Enter Escape Backspace Tab Space Delete Insert Home End PgUp PgDn
        59, 60, 113, 114, 57, 58, 117, 118, // Shift Ctrl Alt Super, left/right
        115, 143, 116, 120, 121, 82, // CapsLock NumLock ScrollLock PrintScreen Pause ContextMenu
        69, 70, 71, 72, 73, 74, 75, 76, 55, 56, 68, // punctuation
        144, 145, 146, 147, 148, 149, 150, 151, 152, 153, // Numpad0..9
        154, 155, 156, 157, 158, 159, 160, 161, // Numpad / * - + . , Enter =
        24, 25, 164, 85, 86, 87, 88, // volume and media
        4, // KEYCODE_BACK
    };

    static void everyWindowKeycodeHasAScanCode() {
        for (int k : WINDOW_KEYCODES) {
            if (Input.Policy.scanCode(k) == 0) {
                throw new AssertionError("no scan code for window keycode " + k);
            }
        }
    }

    /**
     * Injected keys carry the Linux evdev scan code (field finding 3: apps that read the scan code
     * saw Ctrl as nothing). Args: {action, keycode, repeat, meta, deviceId, scanCode, flags, source}.
     */
    static void keyEventArgsCarryTheScanCode() {
        int[] ctrl = Input.Policy.keyEventArgs(new Proto.Key(Proto.KEY_DOWN, 113, 0x3000, 0));
        eq(0, ctrl[0], "ctrl action");
        eq(113, ctrl[1], "ctrl keycode");
        eq(0, ctrl[2], "ctrl repeat");
        eq(0x3000, ctrl[3], "ctrl meta");
        eq(-1, ctrl[4], "ctrl deviceId (VIRTUAL_KEYBOARD)");
        eq(29, ctrl[5], "ctrl scan code (KEY_LEFTCTRL)");
        eq(0, ctrl[6], "ctrl flags");
        eq(0x101, ctrl[7], "ctrl source (SOURCE_KEYBOARD)");
        int[] a = Input.Policy.keyEventArgs(new Proto.Key(Proto.KEY_UP, 29, 0, 0));
        eq(1, a[0], "A action");
        eq(30, a[5], "A scan code (KEY_A)");
        eq(8, a.length, "arg count");
    }

    /** Adding the scan code changes nothing else: keycode, meta and repeat pass through. */
    static void scanCodeDoesNotChangeKeycodeOrMeta() {
        int[] metas = {0, 0x1000 | 0x2000, 0x41, 0x100000};
        for (int k : WINDOW_KEYCODES) {
            for (int i = 0; i < metas.length; i++) {
                int repeat = i;
                int[] args = Input.Policy.keyEventArgs(new Proto.Key(Proto.KEY_DOWN, k, metas[i], repeat));
                eq(k, args[1], "keycode " + k);
                eq(repeat, args[2], "repeat for " + k);
                eq(metas[i], args[3], "meta for " + k);
                eq(Input.Policy.scanCode(k), args[5], "scan for " + k);
            }
        }
    }

    /** Ordinary input whose setDisplayId failed is dropped, never sent to the focused display. */
    static void unboundOrdinaryEventIsDropped() {
        eq(false, Input.Policy.boundOrDrop(false), "setDisplayId failed");
        eq(true, Input.Policy.boundOrDrop(true), "bound");
    }

    private static void expectUnbound(Runnable r, String what) {
        try {
            r.run();
        } catch (IllegalStateException e) {
            if (!e.getMessage().startsWith("unlock: ") || !e.getMessage().endsWith(" not bound to display 0")) {
                throw new AssertionError(what + ": message " + e.getMessage());
            }
            return;
        }
        throw new AssertionError(what + ": expected IllegalStateException");
    }

    private static void eq(Object want, Object got, String what) {
        if (want == null ? got != null : !want.equals(got)) {
            throw new AssertionError(what + ": want " + want + ", got " + got);
        }
    }

    interface Case {
        void run() throws Exception;
    }

    public static void main(String[] args) {
        Object[][] cases = {
            {"scalesNormalizedToDisplayPixels", (Case) InputTest::scalesNormalizedToDisplayPixels},
            {"mouseVsTouchSource", (Case) InputTest::mouseVsTouchSource},
            {"pointerActionMapping", (Case) InputTest::pointerActionMapping},
            {"actionButtonIsTheChangedButton", (Case) InputTest::actionButtonIsTheChangedButton},
            {"keyActionMapping", (Case) InputTest::keyActionMapping},
            {"swipeUpGeometry", (Case) InputTest::swipeUpGeometry},
            {"unlockEventMustBeBound", (Case) InputTest::unlockEventMustBeBound},
            {"scanCodesMatchLinux", (Case) InputTest::scanCodesMatchLinux},
            {"everyWindowKeycodeHasAScanCode", (Case) InputTest::everyWindowKeycodeHasAScanCode},
            {"keyEventArgsCarryTheScanCode", (Case) InputTest::keyEventArgsCarryTheScanCode},
            {"scanCodeDoesNotChangeKeycodeOrMeta", (Case) InputTest::scanCodeDoesNotChangeKeycodeOrMeta},
            {"unboundOrdinaryEventIsDropped", (Case) InputTest::unboundOrdinaryEventIsDropped},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   InputTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL InputTest." + c[0] + ": " + t);
            }
        }
        System.out.println("InputTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
