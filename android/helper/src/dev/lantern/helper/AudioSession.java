package dev.lantern.helper;

import java.io.File;
import java.io.FileInputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/**
 * The session's window-audio set-up and shut-down decisions, pure Java so the host JVM tests them
 * ({@link Main} cannot load there). Logs name exception classes only.
 */
final class AudioSession {
    /** A cap file longer than this is no cap. */
    static final int MAX_CAP_FILE = 64;

    private AudioSession() {
    }

    /**
     * D2: the device backend {@code device} builds, or {@link WindowAudio.Broken} (logged by class
     * once) when building it throws anything or answers null; wrapped in {@link WindowAudio.Capped}
     * when {@code capText} reads to a cap (Decision 11). The cap is read once, here, and a read that
     * throws or says anything else is no cap, never Broken.
     */
    static WindowAudio.Backend backend(Callable<? extends WindowAudio.Backend> device, Callable<String> capText,
            Consumer<String> log) {
        WindowAudio.Backend b;
        try {
            b = device.call();
            if (b == null) {
                throw new IllegalStateException("no audio backend");
            }
        } catch (Throwable e) {
            log.accept("audio: unavailable (" + WindowAudio.name(e) + ")");
            return new WindowAudio.Broken(e);
        }
        int cap;
        try {
            cap = WindowAudio.Capped.parseCap(capText.call());
        } catch (Throwable e) {
            cap = 0;
        }
        if (cap > 0) {
            log.accept("audio: test cap of " + cap + " uids");
            return new WindowAudio.Capped(b, cap);
        }
        return b;
    }

    /** The cap file's text; null when it is absent, not a file, over {@link #MAX_CAP_FILE} bytes or unreadable. */
    static String readCapFile(File f) {
        try {
            if (!f.isFile() || f.length() > MAX_CAP_FILE) {
                return null;
            }
            try (FileInputStream in = new FileInputStream(f)) {
                byte[] b = new byte[MAX_CAP_FILE + 1];
                int n = 0;
                int r;
                while (n < b.length && (r = in.read(b, n, b.length - n)) > 0) {
                    n += r;
                }
                return n > MAX_CAP_FILE ? null : new String(b, 0, n, StandardCharsets.US_ASCII);
            }
        } catch (Exception e) {
            return null;
        }
    }

    /**
     * The session's audio shut-down (R1 f, fix round 1 G2): every rule released ({@code wa.close()},
     * within {@link WindowAudio#CLOSE_MS}), then the work still queued on {@code exec} (a
     * registration or release handed over just before) finishes, waited for at most
     * {@link WindowAudio#CLOSE_MS}, and only then {@code device} closes (it quits the audio looper,
     * which a late registration would need). Never throws.
     */
    static void close(WindowAudio wa, ExecutorService exec, Runnable device, Consumer<String> log) {
        if (wa != null) {
            try {
                wa.close();
            } catch (Throwable e) {
                log.accept("audio: close failed (" + WindowAudio.name(e) + ")");
            }
        }
        exec.shutdown();
        try {
            if (!exec.awaitTermination(WindowAudio.CLOSE_MS, TimeUnit.MILLISECONDS)) {
                log.accept("audio: queued work still running after " + WindowAudio.CLOSE_MS + " ms");
            }
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        exec.shutdownNow();
        if (device != null) {
            try {
                device.run();
            } catch (Throwable e) {
                log.accept("audio: device close failed (" + WindowAudio.name(e) + ")");
            }
        }
    }
}
