package dev.lantern.test.audio;

/** Host-JVM tests for {@link ToneMath} (pure: no Android class is loaded here). */
public final class ToneMathTest {
    static final int RATE = 48000;

    static void share_of_a_pure_tone_is_one() {
        short[] t = ToneMath.tone(1000, 1600, 0, RATE, RATE);
        eq(RATE, t.length, "one second of samples");
        double s = ToneMath.share(t, t.length, RATE, 1000);
        check(s >= 0.999, "share of a pure 1000 Hz tone at 1000 Hz: " + s);
        // A block that starts mid-stream (startSample) is still a pure tone.
        short[] later = ToneMath.tone(1000, 1600, 12345, RATE, RATE);
        check(ToneMath.share(later, later.length, RATE, 1000) >= 0.999, "a later block");
    }

    static void share_of_another_tone_is_near_zero() {
        short[] t = ToneMath.tone(440, 1600, 0, RATE, RATE);
        double s = ToneMath.share(t, t.length, RATE, 1000);
        check(s <= 0.01, "share of a 440 Hz tone at 1000 Hz: " + s);
    }

    static void share_of_silence_is_zero() {
        short[] t = new short[RATE];
        eq(0.0, ToneMath.share(t, t.length, RATE, 1000), "silence");
        eq(0.0, ToneMath.share(t, 0, RATE, 1000), "no samples");
    }

    /** Consecutive blocks (startSample = the samples already written) join into one stream. */
    static void tone_blocks_join() {
        for (int hz : new int[] {440, 997, 1000}) {
            int n = 4800;
            short[] whole = ToneMath.tone(hz, 1600, 0, 2 * n, RATE);
            short[] a = ToneMath.tone(hz, 1600, 0, n, RATE);
            short[] b = ToneMath.tone(hz, 1600, n, n, RATE);
            for (int k = 0; k < n; k++) {
                eq(whole[k], a[k], hz + " Hz, first block, sample " + k);
                eq(whole[n + k], b[k], hz + " Hz, second block, sample " + k);
            }
        }
    }

    static void eq(Object want, Object got, String what) {
        if (want == null ? got != null : !want.equals(got)) {
            throw new AssertionError(what + ": want " + want + ", got " + got);
        }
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
            {"share_of_a_pure_tone_is_one", (Case) ToneMathTest::share_of_a_pure_tone_is_one},
            {"share_of_another_tone_is_near_zero", (Case) ToneMathTest::share_of_another_tone_is_near_zero},
            {"share_of_silence_is_zero", (Case) ToneMathTest::share_of_silence_is_zero},
            {"tone_blocks_join", (Case) ToneMathTest::tone_blocks_join},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   ToneMathTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL ToneMathTest." + c[0] + ": " + t);
            }
        }
        System.out.println("ToneMathTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
