package dev.lantern.helper;

import java.util.ArrayList;
import java.util.List;
import java.util.function.Supplier;

/** Host-JVM tests for {@link KeyboardCheck}: a direct executor and a fake clock. */
public final class KeyboardCheckTest {
    static final String ID = "dev.lantern.companion/.LanternIme";

    static final class Rig {
        final List<String> log = new ArrayList<>();
        final long[] now = {1_000};
        int reads;
        final KeyboardCheck check;

        Rig(Supplier<String> current) {
            check = new KeyboardCheck(() -> {
                reads++;
                return current.get();
            }, () -> now[0], log::add, Runnable::run);
        }

        void after(long ms) {
            now[0] += ms;
            check.onIme();
        }
    }

    static void logsOncePerChangedValue() throws Exception {
        String[] value = {ID};
        Rig r = new Rig(() -> value[0]);
        r.after(0);
        value[0] = "g/.G";
        r.after(KeyboardCheck.MIN_INTERVAL_MS + 1);
        r.after(KeyboardCheck.MIN_INTERVAL_MS + 1);
        r.after(KeyboardCheck.MIN_INTERVAL_MS + 1);
        value[0] = ID;
        r.after(KeyboardCheck.MIN_INTERVAL_MS + 1);
        eq(5, r.reads, "every onIme past the interval reads");
        eq("[keyboard: default_input_method is g/.G, not the Lantern keyboard,"
            + " keyboard: the Lantern keyboard is selected again]", r.log.toString(), "two lines, in order");
        value[0] = "h/.H";
        r.after(KeyboardCheck.MIN_INTERVAL_MS + 1);
        value[0] = "g/.G";
        r.after(KeyboardCheck.MIN_INTERVAL_MS + 1);
        eq(4, r.log.size(), "each distinct non-Lantern value logs once: " + r.log);
    }

    static void readsAtMostEveryTenSeconds() throws Exception {
        Rig r = new Rig(() -> ID);
        for (int i = 0; i < 5; i++) {
            r.after(i == 0 ? 0 : 2_000);
        }
        eq(1, r.reads, "five onIme within 9 s: one read");
        r.after(2_000);
        eq(2, r.reads, "the next one past 10 s reads again");
        eq(0, r.log.size(), "the Lantern keyboard selected: nothing logged");
    }

    static void failedReadIsNoChange() throws Exception {
        Rig r = new Rig(() -> {
            throw new IllegalStateException("settings list secure exited 1");
        });
        for (int i = 0; i < 3; i++) {
            r.after(KeyboardCheck.MIN_INTERVAL_MS + 1);
        }
        eq(3, r.reads, "read each time");
        eq("[keyboard: check failed: java.lang.IllegalStateException]", r.log.toString(),
            "logged once, never the changed line");
    }

    private static void check(boolean ok, String what) {
        if (!ok) {
            throw new AssertionError(what);
        }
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
            {"logsOncePerChangedValue", (Case) KeyboardCheckTest::logsOncePerChangedValue},
            {"readsAtMostEveryTenSeconds", (Case) KeyboardCheckTest::readsAtMostEveryTenSeconds},
            {"failedReadIsNoChange", (Case) KeyboardCheckTest::failedReadIsNoChange},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   KeyboardCheckTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL KeyboardCheckTest." + c[0] + ": " + t);
            }
        }
        System.out.println("KeyboardCheckTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
