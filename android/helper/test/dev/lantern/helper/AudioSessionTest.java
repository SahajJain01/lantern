package dev.lantern.helper;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;

/**
 * Host-JVM tests for {@link AudioSession}: Main's window-audio set-up (D2: Broken only when the
 * device backend can't be built; a failed or absent cap read is no cap) and shut-down order (R1 f,
 * fix round 1 G2: queued audio work finishes, bounded, before the device closes). Android classes
 * are never loaded: the device backend is WindowAudioTest's fake.
 */
public final class AudioSessionTest {
    static final String SECRET = "zq7-agent-secret-5813";

    static void broken_fallback_when_the_device_throws() throws Exception {
        for (Throwable t : new Throwable[] {new IllegalStateException(SECRET), new NoClassDefFoundError(SECRET),
            new OutOfMemoryError(SECRET)}) {
            List<String> log = Collections.synchronizedList(new ArrayList<>());
            int[] capReads = {0};
            WindowAudio.Backend b = AudioSession.backend(() -> {
                if (t instanceof Error) {
                    throw (Error) t;
                }
                throw (Exception) t;
            }, () -> {
                capReads[0]++;
                return "1";
            }, log::add);
            check(b instanceof WindowAudio.Broken, t.getClass().getSimpleName() + " gives Broken: " + b);
            eq(0, capReads[0], "no cap read for a broken backend");
            eq(Collections.singletonList("audio: unavailable (" + t.getClass().getSimpleName() + ")"), log, "logged once, by class");
        }
        // A factory answering null is broken too.
        check(AudioSession.backend(() -> null, () -> "1", s -> { }) instanceof WindowAudio.Broken, "null backend");
    }

    static void cap_read_failure_is_no_cap_never_broken() throws Exception {
        WindowAudioTest.FakeBackend fake = new WindowAudioTest.FakeBackend();
        java.util.concurrent.Callable<?>[] reads = {
            () -> {
                throw new java.io.IOException(SECRET);
            },
            () -> {
                throw new SecurityException(SECRET);
            },
            () -> null, () -> "", () -> "0", () -> "6", () -> SECRET,
        };
        for (java.util.concurrent.Callable<?> read : reads) {
            List<String> log = new ArrayList<>();
            @SuppressWarnings("unchecked")
            WindowAudio.Backend b = AudioSession.backend(() -> fake, (java.util.concurrent.Callable<String>) read, log::add);
            check(b == fake, "no cap: the device backend itself, never Capped or Broken: " + b);
            check(log.isEmpty(), "nothing logged: " + log);
        }
        List<String> log = new ArrayList<>();
        WindowAudio.Backend b = AudioSession.backend(() -> fake, () -> " 2\n", log::add);
        check(b instanceof WindowAudio.Capped && ((WindowAudio.Capped) b).inner == fake, "capped over the device: " + b);
        eq(Collections.singletonList("audio: test cap of 2 uids"), log, "log");
    }

    static void read_cap_file() throws Exception {
        File dir = Files.createTempDirectory("t4cap").toFile();
        try {
            File f = new File(dir, "cap");
            eq(null, AudioSession.readCapFile(f), "absent");
            eq(null, AudioSession.readCapFile(dir), "a directory");
            Files.write(f.toPath(), "3\n".getBytes(StandardCharsets.US_ASCII));
            eq("3\n", AudioSession.readCapFile(f), "a cap");
            eq(3, WindowAudio.Capped.parseCap(AudioSession.readCapFile(f)), "parsed");
            byte[] big = new byte[AudioSession.MAX_CAP_FILE + 1];
            java.util.Arrays.fill(big, (byte) '1');
            Files.write(f.toPath(), big);
            eq(null, AudioSession.readCapFile(f), "oversized");
            Files.write(f.toPath(), SECRET.getBytes(StandardCharsets.US_ASCII));
            eq(0, WindowAudio.Capped.parseCap(AudioSession.readCapFile(f)), "garbage is no cap");
        } finally {
            for (File x : dir.listFiles()) {
                x.delete();
            }
            dir.delete();
        }
    }

    /** A rig: a WindowAudio over the fake on a real single-thread exec, its sound registration held. */
    static final class Pending {
        final List<String> events = Collections.synchronizedList(new ArrayList<>());
        final CountDownLatch go = new CountDownLatch(1);
        final WindowAudioTest.FakeBackend backend = new WindowAudioTest.FakeBackend();
        final ExecutorService exec = Executors.newSingleThreadExecutor(r -> {
            Thread t = new Thread(r, "test-lantern-audio");
            t.setDaemon(true);
            return t;
        });
        final WindowAudioTest.Threads threads = new WindowAudioTest.Threads();
        final List<String> log = Collections.synchronizedList(new ArrayList<>());
        final WindowAudio wa;

        Pending() throws InterruptedException {
            backend.onSound = s -> {
                try {
                    go.await(10, TimeUnit.SECONDS);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    return; // the bounded close gave up on it: not a finished registration
                }
                events.add("sound registered");
            };
            wa = new WindowAudio(backend, new WindowAudioTest.FakeOut(), exec, threads, log::add);
            wa.open(3, WindowAudioTest.PKG, 0, true, true);
            WindowAudioTest.waitFor(() -> backend.count("sound") == 1, "the registration is under way");
        }

        Thread closer() {
            Thread t = new Thread(() -> AudioSession.close(wa, exec, () -> events.add("device closed"), log::add),
                "test-closer");
            t.setDaemon(true);
            t.start();
            return t;
        }
    }

    /** {@code t} is inside an executor's awaitTermination. */
    static boolean waitsForTheExec(Thread t) {
        for (StackTraceElement e : t.getStackTrace()) {
            if (e.getMethodName().equals("awaitTermination")) {
                return true;
            }
        }
        return false;
    }

    static void close_waits_for_queued_registration_before_the_device() throws Exception {
        Pending p = new Pending();
        Thread closer = p.closer();
        // The rules are released and the closer now waits for the queued work (or, broken, is done).
        WindowAudioTest.waitFor(() -> !closer.isAlive() || waitsForTheExec(closer), "the closer waits for the exec");
        p.go.countDown();
        closer.join(3 * WindowAudio.CLOSE_MS);
        check(!closer.isAlive(), "close returned");
        eq(java.util.Arrays.asList("sound registered", "device closed"), new ArrayList<>(p.events),
            "the queued registration ends before the device closes");
        // The late registration found the session closed and released its fresh rule at once.
        eq(1, p.backend.soundOf(WindowAudioTest.UID).releases.get(), "the late sound rule released");
        eq(0, p.backend.mics.size(), "no mic rule after close");
        check(p.exec.isTerminated(), "exec terminated");
    }

    static void close_is_bounded_when_queued_work_hangs() throws Exception {
        Pending p = new Pending();
        try {
            long t0 = System.nanoTime();
            Thread closer = p.closer();
            closer.join(3 * WindowAudio.CLOSE_MS);
            long ms = (System.nanoTime() - t0) / 1000000;
            check(!closer.isAlive(), "close returned");
            check(ms < 2 * WindowAudio.CLOSE_MS + 500, "close took " + ms + " ms");
            eq(Collections.singletonList("device closed"), new ArrayList<>(p.events), "the device closed anyway");
            check(p.log.contains("audio: queued work still running after " + WindowAudio.CLOSE_MS + " ms"), "log: " + p.log);
        } finally {
            p.go.countDown();
        }
    }

    // ---------------------------------------------------------------------------------------------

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
            {"broken_fallback_when_the_device_throws", (Case) AudioSessionTest::broken_fallback_when_the_device_throws},
            {"cap_read_failure_is_no_cap_never_broken", (Case) AudioSessionTest::cap_read_failure_is_no_cap_never_broken},
            {"read_cap_file", (Case) AudioSessionTest::read_cap_file},
            {"close_waits_for_queued_registration_before_the_device", (Case) AudioSessionTest::close_waits_for_queued_registration_before_the_device},
            {"close_is_bounded_when_queued_work_hangs", (Case) AudioSessionTest::close_is_bounded_when_queued_work_hangs},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   AudioSessionTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL AudioSessionTest." + c[0] + ": " + t);
            }
        }
        System.out.println("AudioSessionTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
