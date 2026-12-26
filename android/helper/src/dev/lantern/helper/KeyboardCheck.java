package dev.lantern.helper;

import java.util.Objects;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;
import java.util.function.LongSupplier;
import java.util.function.Supplier;

/**
 * Notices, while windows type through the Lantern keyboard, that someone selected another keyboard
 * mid-session (the typed text then goes nowhere). Driven by the ime relay: each relayed frame
 * calls {@link #onIme}, which reads {@code secure/default_input_method} at most every
 * {@link #MIN_INTERVAL_MS}, off the caller's thread. Logs once per distinct non-Lantern value and
 * once on the way back. A read that throws counts as no change (logged once per failing stretch).
 * Never sees typed text. Plain Java.
 */
final class KeyboardCheck {
    static final long MIN_INTERVAL_MS = 10_000;

    private final Supplier<String> current;
    private final LongSupplier clock;
    private final Consumer<String> log;
    private final Executor exec;
    /** The rate gate; its own lock, never held across a read, so onIme never waits for one. */
    private final Object gate = new Object();
    /** Guarded by gate. */
    private boolean everRead;
    private long lastRead;
    /** Touched only by the check (exec's single thread, or a direct executor in tests). */
    private boolean away;
    private String awayValue;
    private boolean failLogged;

    /**
     * @param current reads {@code secure/default_input_method}; may block, may throw
     * @param clock milliseconds, monotonic
     * @param exec runs the reads; on the device {@link #executor()}
     */
    KeyboardCheck(Supplier<String> current, LongSupplier clock, Consumer<String> log, Executor exec) {
        this.current = current;
        this.clock = clock;
        this.log = log;
        this.exec = exec;
    }

    /** One daemon thread {@code lantern-kbd-check} with a queue of 1; discards when busy. */
    static ExecutorService executor() {
        return new ThreadPoolExecutor(1, 1, 0, TimeUnit.MILLISECONDS, new ArrayBlockingQueue<>(1), r -> {
            Thread t = new Thread(r, "lantern-kbd-check");
            t.setDaemon(true);
            return t;
        }, new ThreadPoolExecutor.DiscardPolicy());
    }

    /** Called by the ime relay for each frame; reads at most every MIN_INTERVAL_MS, on exec. */
    void onIme() {
        long now = clock.getAsLong();
        synchronized (gate) {
            if (everRead && now - lastRead < MIN_INTERVAL_MS) {
                return;
            }
            everRead = true;
            lastRead = now;
        }
        try {
            exec.execute(this::check);
        } catch (RejectedExecutionException e) {
            // Shut down with the session, or busy: the next frame past the interval tries again.
        }
    }

    private void check() {
        String value;
        try {
            value = current.get();
        } catch (RuntimeException e) {
            if (Thread.currentThread().isInterrupted()) {
                return; // the session is ending (shutdownNow): not a failed check
            }
            if (!failLogged) {
                failLogged = true;
                log.accept("keyboard: check failed: " + e.getClass().getName());
            }
            return;
        }
        failLogged = false;
        if (ImeSetup.ID.equals(value)) {
            if (away) {
                away = false;
                awayValue = null;
                log.accept("keyboard: the Lantern keyboard is selected again");
            }
            return;
        }
        if (away && Objects.equals(value, awayValue)) {
            return;
        }
        away = true;
        awayValue = value;
        log.accept("keyboard: default_input_method is " + value + ", not the Lantern keyboard");
    }
}
