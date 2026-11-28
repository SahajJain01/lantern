package dev.lantern.test.audio;

import java.util.concurrent.atomic.AtomicBoolean;

/**
 * The tone service's runs, pure (no Android class). Each start gets its own stop flag: a newer
 * start stops the older run's threads, and an older run's end timer never ends a newer run, so a
 * device item never reads a line of a run it didn't start.
 */
final class ToneRuns {
    /** One run: its play, record and end threads check {@link #stopped()}. */
    static final class Run {
        private final AtomicBoolean stopped = new AtomicBoolean();

        boolean stopped() {
            return stopped.get();
        }

        void stop() {
            stopped.set(true);
        }
    }

    private Run current;

    /** A new run; the one before it (if any) is told to stop. */
    synchronized Run start() {
        if (current != null) {
            current.stop();
        }
        current = new Run();
        return current;
    }

    /** {@code cmd=stop}: stops the current run; true if one was running. */
    synchronized boolean stop() {
        Run r = current;
        current = null;
        if (r == null) {
            return false;
        }
        r.stop();
        return true;
    }

    /** Run {@code r}'s end timer: stops {@code r}; true (end the service) only if it was current. */
    synchronized boolean finish(Run r) {
        r.stop();
        if (current != r) {
            return false;
        }
        current = null;
        return true;
    }
}
