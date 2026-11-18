package dev.lantern.helper;

import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import java.util.function.IntPredicate;

/**
 * The helper's notification decisions (docs/protocol.md, "Notifications"), pure Java so they run
 * under host-JVM tests: the {@code notif_state} lanternd gets, the trampoline a click starts, and
 * the gate in front of that start. {@link DeviceTrampoline} does the device call.
 *
 * <p>Privacy: nothing here sees a notification's title or text, and no log line carries the key.
 */
final class NotifRelay {
    /** {@code notif_state.msg} when the hello switched notifications off. */
    static final String OFF = "notifications off in Lantern settings";
    /** {@code notif_state.msg} when the companion did not link. */
    static final String NO_COMPANION = "companion unavailable";
    /** {@code notif_state.msg} when the companion's {@code notif_ready{ok:false}} carries none. */
    static final String NOT_GRANTED = "notification access not granted";

    /** The click trampoline: {@code dev.lantern.companion/.NotifOpen}, string extra {@code key}. */
    static final String TRAMPOLINE_PKG = "dev.lantern.companion";
    static final String TRAMPOLINE_CLS = "dev.lantern.companion.NotifOpen";
    static final String TRAMPOLINE_EXTRA = "key";
    /** {@code Intent.FLAG_ACTIVITY_NEW_TASK}, and nothing else. */
    static final int FLAG_NEW_TASK = 0x10000000;

    /** How many clicks may wait for the trampoline worker before new ones are discarded. */
    static final int OPEN_QUEUE = 4;

    private NotifRelay() {
    }

    /**
     * The {@code notif_state} the session-up hook sends, or null when the companion's
     * {@code notif_ready} decides (notifications wanted and the companion linked).
     */
    static Msg sessionUpState(boolean wanted, boolean linked) {
        if (!wanted) {
            return unavailable(OFF);
        }
        if (!linked) {
            return unavailable(NO_COMPANION);
        }
        return null;
    }

    /** The companion's {@code notif_ready{ok, msg?}} as {@code notif_state}. */
    static Msg state(boolean ok, String msg) {
        if (ok) {
            return Msg.of("notif_state").put("state", "ready");
        }
        return unavailable(msg != null ? msg : NOT_GRANTED);
    }

    private static Msg unavailable(String msg) {
        return Msg.of("notif_state").put("state", "unavailable").put("msg", msg);
    }

    /** What {@link DeviceTrampoline#start} starts. Every value but display and key is fixed. */
    static final class Trampoline {
        final String pkg;
        final String cls;
        final String extra;
        final String key;
        final int display;
        final int flags;

        private Trampoline(int display, String key) {
            this.pkg = TRAMPOLINE_PKG;
            this.cls = TRAMPOLINE_CLS;
            this.extra = TRAMPOLINE_EXTRA;
            this.key = key;
            this.display = display;
            this.flags = FLAG_NEW_TASK;
        }
    }

    /**
     * The trampoline for opening {@code key} on {@code display}. Throws
     * {@link IllegalArgumentException} (never naming the key) for display ≤ 0 or an invalid key.
     */
    static Trampoline trampoline(int display, String key) {
        if (display <= 0) {
            throw new IllegalArgumentException("display=" + display);
        }
        if (!Proto.validNotifKey(key)) {
            throw new IllegalArgumentException("bad notif key");
        }
        return new Trampoline(display, key);
    }

    /** Starts a trampoline on the device ({@link DeviceTrampoline#start}). */
    interface Starter {
        void start(Trampoline t) throws Exception;
    }

    /**
     * {@link Router.Extras#notifOpen} on the device: starts the trampoline from one worker
     * ({@code lantern-notif-open}), only while notifications are wanted and the companion link is
     * up, checked when the click arrives and again right before the start. A full queue discards
     * the click. Logs reasons and exception classes, never the key.
     */
    static final class Opener {
        private final BooleanSupplier wanted;
        private final BooleanSupplier linked;
        private final IntPredicate displayOpen;
        private final Starter starter;
        private final Executor exec;
        private final Consumer<String> log;

        /** One worker thread {@code lantern-notif-open} with a queue of {@code capacity}; a full queue rejects. */
        static ExecutorService executor(int capacity) {
            return new ThreadPoolExecutor(1, 1, 0, TimeUnit.MILLISECONDS, new ArrayBlockingQueue<>(capacity), r -> {
                Thread t = new Thread(r, "lantern-notif-open");
                t.setDaemon(true);
                return t;
            }, new ThreadPoolExecutor.AbortPolicy());
        }

        /**
         * @param wanted the hello's {@code notifications}
         * @param linked whether the verified companion link is up now
         * @param displayOpen whether a display still belongs to an open window (any thread)
         * @param exec runs the starts (on the device {@link #executor}{@code (OPEN_QUEUE)})
         */
        Opener(BooleanSupplier wanted, BooleanSupplier linked, IntPredicate displayOpen, Starter starter, Executor exec,
                Consumer<String> log) {
            this.wanted = wanted;
            this.linked = linked;
            this.displayOpen = displayOpen;
            this.starter = starter;
            this.exec = exec;
            this.log = log;
        }

        void open(int display, String key) {
            if (!allowed(display)) {
                return;
            }
            Trampoline t;
            try {
                t = trampoline(display, key);
            } catch (IllegalArgumentException e) {
                log.accept("notif: notif_open ignored: " + e.getClass().getName() + " display=" + display);
                return;
            }
            try {
                exec.execute(() -> {
                    if (!allowed(display)) {
                        return; // the session's state or the window changed while the click waited
                    }
                    try {
                        starter.start(t);
                    } catch (Exception | LinkageError e) {
                        // The class only: a platform message may quote the intent and its extra.
                        log.accept("notif: trampoline start failed: " + e.getClass().getName());
                    }
                });
            } catch (RejectedExecutionException e) {
                log.accept("notif: notif_open discarded: queue full");
            }
        }

        private boolean allowed(int display) {
            if (!wanted.getAsBoolean()) {
                log.accept("notif: notif_open ignored: notifications off");
                return false;
            }
            if (!linked.getAsBoolean()) {
                log.accept("notif: notif_open ignored: companion unavailable");
                return false;
            }
            if (!displayOpen.test(display)) {
                // The window on that display closed: start nothing (R12).
                log.accept("notif: notif_open ignored: window closed display=" + display);
                return false;
            }
            return true;
        }
    }
}
