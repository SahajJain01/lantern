package dev.lantern.helper;

import java.util.Arrays;
import java.util.List;

/** Host-JVM tests for {@link KeyProbe}'s pure event plans. No Android classes. */
public final class KeyProbeTest {
    private static final int DOWN = 0;
    private static final int UP = 1;
    private static final int SPACE = 62;
    private static final int V = 50;
    private static final int DEL = 67;
    private static final int CTRL_LEFT = 113;
    /** The marker ` v<k>` is 3 keys, each down and up. */
    private static final int MARKER = 6;

    private static int[] fields(KeyProbe.Key k) {
        return new int[] {k.action, k.keycode, k.meta, k.deviceId, k.scanCode};
    }

    private static String show(KeyProbe.Key k) {
        return Arrays.toString(fields(k));
    }

    static void variantsDifferOnlyInTheCtrlCombo() {
        List<KeyProbe.Key> p0 = KeyProbe.plan(0);
        List<KeyProbe.Key> p1 = KeyProbe.plan(1);
        List<KeyProbe.Key> p2 = KeyProbe.plan(2);
        eq(MARKER + 4, p0.size(), "plan(0) size");
        eq(p0.size(), p1.size(), "plan(1) size");
        eq(p0.size(), p2.size(), "plan(2) size");
        // Same marker events apart from the digit (today's encoding in every variant).
        for (int i = 0; i < MARKER; i++) {
            KeyProbe.Key a = p0.get(i);
            KeyProbe.Key b = p1.get(i);
            eq(a.action, b.action, "marker action " + i);
            if (i < 4) {
                eq(a.keycode, b.keycode, "marker keycode " + i);
            }
            for (KeyProbe.Key k : new KeyProbe.Key[] {a, b, p2.get(i)}) {
                eq(0, k.meta, "marker meta " + i);
                eq(-1, k.deviceId, "marker deviceId " + i);
                eq(0, k.scanCode, "marker scan " + i);
            }
        }
        // The combo: Ctrl down, DEL down, DEL up, Ctrl up.
        int[] keycodes = {CTRL_LEFT, DEL, DEL, CTRL_LEFT};
        int[] actions = {DOWN, DOWN, UP, UP};
        int[] scans = {29, 14, 14, 29};
        for (int i = 0; i < 4; i++) {
            KeyProbe.Key a = p0.get(MARKER + i);
            KeyProbe.Key b = p1.get(MARKER + i);
            KeyProbe.Key c = p2.get(MARKER + i);
            for (KeyProbe.Key k : new KeyProbe.Key[] {a, b, c}) {
                eq(keycodes[i], k.keycode, "combo keycode " + i);
                eq(actions[i], k.action, "combo action " + i);
            }
            eq(a.meta, b.meta, "combo meta 0/1 " + i);
            eq(0, a.scanCode, "lantern-now scan " + i);
            eq(scans[i], b.scanCode, "scan variant scan " + i);
            eq(-1, a.deviceId, "lantern-now deviceId " + i);
            eq(-1, b.deviceId, "scan variant deviceId " + i);
            // plan(2) = plan(1) except deviceId 0 on the combo.
            eq(b.action, c.action, "dev0 action " + i);
            eq(b.keycode, c.keycode, "dev0 keycode " + i);
            eq(b.meta, c.meta, "dev0 meta " + i);
            eq(b.scanCode, c.scanCode, "dev0 scan " + i);
            eq(0, c.deviceId, "dev0 deviceId " + i);
        }
        // The marker's digit is the variant's number (KEYCODE_0 + k); nothing else in it differs.
        for (int i = 0; i < MARKER; i++) {
            KeyProbe.Key b = p1.get(i);
            KeyProbe.Key c = p2.get(i);
            eq(show(b), show(c).replace("[" + c.action + ", 9,", "[" + c.action + ", 8,"), "dev0 marker " + i);
        }
        eq(7, p0.get(4).keycode, "plan(0) digit");
        eq(8, p1.get(4).keycode, "plan(1) digit");
    }

    static void comboMetaIsCtrl() {
        for (int v = 0; v < 3; v++) {
            List<KeyProbe.Key> p = KeyProbe.plan(v);
            eq(0x3000, p.get(MARKER).meta, "v" + v + " ctrl down");
            eq(0x3000, p.get(MARKER + 1).meta, "v" + v + " del down");
            eq(0x3000, p.get(MARKER + 2).meta, "v" + v + " del up");
            eq(0, p.get(MARKER + 3).meta, "v" + v + " ctrl up");
        }
    }

    static void markerTypesVk() {
        List<KeyProbe.Key> p = KeyProbe.plan(2);
        int[] want = {SPACE, SPACE, V, V, 9, 9};
        for (int i = 0; i < MARKER; i++) {
            eq(want[i], p.get(i).keycode, "marker keycode " + i);
            eq(i % 2 == 0 ? DOWN : UP, p.get(i).action, "marker action " + i);
        }
    }

    static void endTypesEnd() {
        List<KeyProbe.Key> e = KeyProbe.end();
        int[] want = {SPACE, SPACE, 33, 33, 42, 42, 32, 32}; // space E N D
        eq(want.length, e.size(), "end size");
        for (int i = 0; i < want.length; i++) {
            eq(want[i], e.get(i).keycode, "end keycode " + i);
            eq(i % 2 == 0 ? DOWN : UP, e.get(i).action, "end action " + i);
            eq(0, e.get(i).meta, "end meta " + i);
            eq(-1, e.get(i).deviceId, "end deviceId " + i);
            eq(0, e.get(i).scanCode, "end scan " + i);
        }
    }

    static void unknownVariantIsRefused() {
        for (int v : new int[] {-1, 3}) {
            try {
                KeyProbe.plan(v);
            } catch (IllegalArgumentException e) {
                continue;
            }
            throw new AssertionError("plan(" + v + ") accepted");
        }
    }

    static void parsesArguments() {
        eq(19, KeyProbe.display(new String[] {"display=19"}), "display");
        eq(19, KeyProbe.display(new String[] {"variants=1", "display=19"}), "display after variants");
        eq(null, KeyProbe.display(new String[] {"variants=1"}), "no display");
        eq(null, KeyProbe.display(new String[] {"display=x"}), "bad display");
        eq(null, KeyProbe.display(new String[] {"display=-2"}), "negative display");
        eq(null, KeyProbe.display(new String[] {"display=0"}), "display 0 (the phone's own screen)");
        eq(null, KeyProbe.display(new String[] {"display=00"}), "display 00");
        eq(1, KeyProbe.display(new String[] {"display=1"}), "display 1");
        eq(Arrays.asList(0, 1, 2), KeyProbe.variants(new String[] {"display=19"}), "default variants");
        eq(Arrays.asList(2, 0), KeyProbe.variants(new String[] {"display=19", "variants=2,0"}), "variants");
        eq(null, KeyProbe.variants(new String[] {"variants=0,7"}), "out-of-range variant");
        eq(null, KeyProbe.variants(new String[] {"variants="}), "empty variants");
        eq(null, KeyProbe.variants(new String[] {"variants=a"}), "bad variants");
        eq(true, KeyProbe.endOnly(new String[] {"display=19", "end"}), "end");
        eq(false, KeyProbe.endOnly(new String[] {"display=19", "variants=0"}), "no end");
        eq("lantern-now", KeyProbe.NAMES[0], "name 0");
        eq("scan", KeyProbe.NAMES[1], "name 1");
        eq("scan-dev0", KeyProbe.NAMES[2], "name 2");
    }

    /** After a failed injection, the Ctrl up to send is the one for a Ctrl down left pressed. */
    static void releaseAfterAFailedInjection() {
        for (int v = 0; v < 3; v++) {
            List<KeyProbe.Key> p = KeyProbe.plan(v);
            for (int sent = 0; sent <= p.size(); sent++) {
                KeyProbe.Key r = KeyProbe.release(p, sent);
                boolean held = sent > MARKER && sent < MARKER + 4;
                if (!held) {
                    eq(null, r == null ? null : show(r), "v" + v + " sent " + sent);
                    continue;
                }
                // Exactly the plan's own Ctrl up: same keycode, device and scan code, meta 0.
                eq(show(p.get(MARKER + 3)), r == null ? null : show(r), "v" + v + " sent " + sent);
            }
        }
        eq(null, KeyProbe.release(KeyProbe.end(), KeyProbe.end().size()), "end");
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
            {"variantsDifferOnlyInTheCtrlCombo", (Case) KeyProbeTest::variantsDifferOnlyInTheCtrlCombo},
            {"comboMetaIsCtrl", (Case) KeyProbeTest::comboMetaIsCtrl},
            {"markerTypesVk", (Case) KeyProbeTest::markerTypesVk},
            {"endTypesEnd", (Case) KeyProbeTest::endTypesEnd},
            {"unknownVariantIsRefused", (Case) KeyProbeTest::unknownVariantIsRefused},
            {"parsesArguments", (Case) KeyProbeTest::parsesArguments},
            {"releaseAfterAFailedInjection", (Case) KeyProbeTest::releaseAfterAFailedInjection},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   KeyProbeTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL KeyProbeTest." + c[0] + ": " + t);
            }
        }
        System.out.println("KeyProbeTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
