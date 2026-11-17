package dev.lantern.helper;

/** Host-JVM tests for {@link ShellSettings}' bounded command runner (used for {@code ime reset}). */
public final class ShellSettingsTest {
    static void boundedRunReturnsOutput() throws Exception {
        eq("hi\n", ShellSettings.run(5_000, "sh", "-c", "echo hi"), "output");
    }

    static void boundedRunThrowsOnExitCode() throws Exception {
        try {
            ShellSettings.run(5_000, "sh", "-c", "echo nope; exit 3");
            throw new AssertionError("no throw");
        } catch (IllegalStateException e) {
            check(e.getMessage().contains("exited 3: nope"), e.getMessage());
        }
    }

    /** A hung command is killed at the deadline, not waited for. */
    static void boundedRunKillsAHungCommand() throws Exception {
        long t0 = System.nanoTime();
        try {
            ShellSettings.run(300, "sleep", "30");
            throw new AssertionError("no throw");
        } catch (IllegalStateException e) {
            check(e.getMessage().contains("timed out"), e.getMessage());
        }
        long ms = (System.nanoTime() - t0) / 1_000_000;
        check(ms < 5_000, "took " + ms + " ms");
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
            {"boundedRunReturnsOutput", (Case) ShellSettingsTest::boundedRunReturnsOutput},
            {"boundedRunThrowsOnExitCode", (Case) ShellSettingsTest::boundedRunThrowsOnExitCode},
            {"boundedRunKillsAHungCommand", (Case) ShellSettingsTest::boundedRunKillsAHungCommand},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   ShellSettingsTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL ShellSettingsTest." + c[0] + ": " + t);
            }
        }
        System.out.println("ShellSettingsTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
