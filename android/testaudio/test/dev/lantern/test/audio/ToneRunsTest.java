package dev.lantern.test.audio;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;

/**
 * Host-JVM tests for {@link ToneRuns} (pure) and two static checks of ToneService's source (it
 * loads Android classes, so it can't run here). Device items read this app's log lines as
 * evidence: an older run must never keep playing or recording under a newer one, and a stop must
 * never crash the app.
 */
public final class ToneRunsTest {
    static final Path SERVICE = Paths.get("android/testaudio/src/dev/lantern/test/audio/ToneService.java");

    static void a_new_run_stops_the_previous_one() {
        ToneRuns runs = new ToneRuns();
        ToneRuns.Run a = runs.start();
        check(!a.stopped(), "a fresh run is not stopped");
        ToneRuns.Run b = runs.start();
        check(a.stopped(), "the older run's threads are told to stop");
        check(!b.stopped(), "the newer run goes on");
    }

    static void an_old_timer_never_ends_a_newer_run() {
        ToneRuns runs = new ToneRuns();
        ToneRuns.Run a = runs.start();
        ToneRuns.Run b = runs.start();
        check(!runs.finish(a), "the older run's end timer ends nothing");
        check(!b.stopped(), "the newer run still runs");
        check(runs.finish(b), "the newer run's own timer ends the service");
        check(b.stopped(), "and stops its threads");
        check(!runs.finish(b), "only once");
    }

    static void stop_without_a_run_is_a_no_op() {
        ToneRuns runs = new ToneRuns();
        check(!runs.stop(), "nothing was running");
        ToneRuns.Run a = runs.start();
        check(!a.stopped(), "a start after the stop runs");
    }

    static void stop_ends_the_current_run() {
        ToneRuns runs = new ToneRuns();
        ToneRuns.Run a = runs.start();
        check(runs.stop(), "a run was running");
        check(a.stopped(), "its threads are told to stop");
        check(!runs.finish(a), "its timer ends nothing more");
    }

    static String stopBranch(String src) {
        int at = src.indexOf("\"stop\".equals(");
        check(at >= 0, "ToneService has a cmd=stop branch");
        int end = src.indexOf("return START_NOT_STICKY;", at);
        check(end > at, "the stop branch returns");
        return src.substring(at, end);
    }

    /** Review M1: a cmd=stop sent with start-foreground-service to a service that isn't running
     * must call startForeground before it stops, or Android ends the app. */
    static void stop_goes_foreground_before_it_ends() throws Exception {
        String src = new String(Files.readAllBytes(SERVICE), StandardCharsets.UTF_8);
        String branch = stopBranch(src);
        int fg = branch.indexOf("startForeground(");
        int stop = branch.indexOf("runs.stop()");
        int end = branch.indexOf("end(tag)");
        check(fg >= 0 && stop > fg && end > stop,
            "the stop branch calls startForeground, then runs.stop(), then end(tag): " + branch);
    }

    /** Review M2: every thread of a run checks that run's own flag, not one shared field. */
    static void threads_check_their_own_run() throws Exception {
        String src = new String(Files.readAllBytes(SERVICE), StandardCharsets.UTF_8);
        check(!src.matches("(?s).*volatile\\s+boolean\\s+stop\\b.*"), "no shared stop field");
        for (String loop : new String[] {"b < secs * 10 && !run.stopped();", "sec < secs && !run.stopped();",
                "got < buf.length && !run.stopped()"}) {
            check(src.contains(loop), "the play and rec loops check their run's flag: " + loop);
        }
        check(src.contains("runs.finish(mine)"), "the end timer ends only its own run");
    }

    static void check(boolean ok, String what) {
        if (!ok) {
            throw new AssertionError(what);
        }
    }

    interface Case {
        void run() throws Exception;
    }

    public static void main(String[] args) {
        Object[][] cases = {
            {"a_new_run_stops_the_previous_one", (Case) ToneRunsTest::a_new_run_stops_the_previous_one},
            {"an_old_timer_never_ends_a_newer_run", (Case) ToneRunsTest::an_old_timer_never_ends_a_newer_run},
            {"stop_without_a_run_is_a_no_op", (Case) ToneRunsTest::stop_without_a_run_is_a_no_op},
            {"stop_ends_the_current_run", (Case) ToneRunsTest::stop_ends_the_current_run},
            {"stop_goes_foreground_before_it_ends", (Case) ToneRunsTest::stop_goes_foreground_before_it_ends},
            {"threads_check_their_own_run", (Case) ToneRunsTest::threads_check_their_own_run},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   ToneRunsTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL ToneRunsTest." + c[0] + ": " + t);
            }
        }
        System.out.println("ToneRunsTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
