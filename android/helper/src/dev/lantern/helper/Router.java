package dev.lantern.helper;

import java.io.Closeable;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Callable;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.Consumer;

/**
 * The helper's server loop for one daemon connection (docs/protocol.md). Requires an authenticated
 * {@code Hello} first, then routes Open/Resize/Focus/Close and Input by window id (the frame's
 * stream) and muxes each window's video back on the same stream.
 *
 * <p>Threads: {@link #run} is the control thread (reads frames, handles Open/Resize/Focus/Close and
 * input). One worker thread polls {@code taskVanished} every {@value #POLL_MS} ms and runs work handed
 * off by display callbacks (stream failures, rotations), so a display is never closed from its own
 * drain thread. Each display's drain thread writes video directly.
 *
 * <p>Per-window failures (open, resize, stream) are reported as {@code error{msg}} then
 * {@code closed{reason:"error"}} on the window's stream. Session failures (bad hello, protocol error)
 * are one {@code error{msg}} on stream 0, after which {@link #run} returns.
 *
 * <p>Teardown never hangs on a jammed socket: it closes the transport first (unblocking any writer),
 * then closes every display (each bounded ~1 s), then the session.
 */
public final class Router {
    static final long POLL_MS = 250;
    /** How long teardown waits for in-flight worker tasks (one display close is ~1 s). */
    static final long WORKER_DRAIN_MS = 3000;
    /** How long a final error write may block before teardown closes the transport under it. */
    static final long FINAL_WRITE_MS = 1000;

    private static final class ProtocolError extends Exception {
        /** Optional machine-readable {@code code} for the final {@code error} (docs/protocol.md). */
        final String code;

        ProtocolError(String msg) {
            this(msg, null);
        }

        ProtocolError(String msg, String code) {
            super(msg);
            this.code = code;
        }
    }

    private final DataInputStream in;
    private final DataOutputStream out;
    private final AppDisplayFactory factory;
    private final Injector injector;
    private final ControlCodec codec;
    private final String token;
    private final Callable<AutoCloseable> sessionStarter;
    private final Closeable transport;
    private final Consumer<String> log;
    private final Map<Integer, Win> windows = new ConcurrentHashMap<>();
    private final ScheduledExecutorService worker = Executors.newSingleThreadScheduledExecutor(r -> {
        Thread t = new Thread(r, "lantern-router");
        t.setDaemon(true);
        return t;
    });
    private AutoCloseable session;
    /** The hello's {@code keyboard} (absent means true); set before the session starter runs. */
    private volatile boolean keyboardWanted = true;
    /** The hello's {@code screen_off} (absent means true); set before the session starter runs. */
    private volatile boolean screenOffWanted = true;
    /** The hello's {@code notifications} (absent means true); set before the session starter runs. */
    private volatile boolean notificationsWanted = true;
    private volatile boolean stopping;
    private volatile Runnable onSessionUp = () -> { };
    private volatile Extras extras = NO_EXTRAS;
    private volatile Labels labels = NO_LABELS;
    /** Guards {@link #sessionUp} and {@link #early}: session messages wait for the hello reply. */
    private final Object sessionLock = new Object();
    private boolean sessionUp;
    private final List<Msg> early = new ArrayList<>();

    /**
     * Session-level messages from lanternd that the router hands off instead of handling itself
     * (Tasks 7 and 9 route {@code ime} and {@code clip} here). Called on the control thread.
     */
    public interface Extras {
        /** {@code display}: the Android display of the window the text was typed in. */
        void ime(int display, String op, String text);

        void clip(String text);

        /**
         * {@code unlock{pin}} from lanternd: one unlock attempt. {@code pin} is 4 to 16 ASCII digits;
         * the callee owns the array and must zero it when done (also on failure). Never log it.
         * The default only zeroes it.
         */
        default void unlock(char[] pin) {
            java.util.Arrays.fill(pin, '\0');
        }

        /**
         * Window {@code win}'s open just failed; called before its {@code error}/{@code closed}
         * frames, so a {@code locked{reason:"open"}} sent from here precedes them.
         */
        default void openFailed(int win) {
        }

        /**
         * {@code notif_open{key, win}} for a live window: open notification {@code key} (already
         * checked by {@link Proto#validNotifKey}) on that window's {@code display}. Called on the
         * control thread, so it must not block. The default ignores it.
         */
        default void notifOpen(int display, String key) {
        }

        /**
         * {@code ui_tree{id, win}} for a live window: read the element tree of that window's
         * {@code display} ({@code w}x{@code h} its current size) and answer
         * {@code ui_tree_result} with this {@code id} on stream 0. Called on the control thread, so
         * it must not block. The default replies nothing.
         */
        default void uiTree(long id, int win, int display, int w, int h) {
        }

        /**
         * {@code ui_type{id, win, text}} for a live window (an agent's {@code type_text}, design
         * amendment 21): set {@code text} into the input-focused field of that window's
         * {@code display} through UiAutomation and answer {@code ui_type_result} with this
         * {@code id} on stream 0. Called on the control thread, so it must not block. Never log
         * the text. The default replies nothing.
         */
        default void uiType(long id, int win, int display, String text) {
        }

        /**
         * {@code lock_query{id}} (an agent's fresh lock read): read the lock and answer
         * {@code lock_state} with this {@code id} on stream 0. Called on the control thread, so it
         * must not block. The default replies nothing.
         */
        default void lockQuery(long id) {
        }

        /**
         * {@code clip_read{id}} (an agent's fresh clipboard read): answer {@code clip_result} with
         * this {@code id} on stream 0. Called on the control thread, so it must not block. The
         * default replies nothing.
         */
        default void clipRead(long id) {
        }

        /**
         * {@code clip_write{id, text}} (an agent's clipboard write; {@code text} non-empty, at most
         * {@link Proto#MAX_CLIP} UTF-8 bytes): answer {@code clip_result} with this {@code id} on
         * stream 0. Called on the control thread, so it must not block. Never log the text. The
         * default replies nothing.
         */
        default void clipWrite(long id, String text) {
        }

        /**
         * Window {@code win} just opened ({@code opened} and its listeners are in place):
         * {@code sound}/{@code mic} are the open's wants (absent = true). Called on the control
         * thread, so it must not block. Never called for a window that closed while it was
         * opening; ordered with {@link #windowClosed} for the same window, which runs after it.
         * A throwing hook is logged by class and never fails the open. The default does nothing.
         */
        default void windowOpened(int win, String pkg, int user, boolean sound, boolean mic) {
        }

        /**
         * Window {@code win} closed (any path: {@code close}, app exit, stream failure, teardown),
         * after its display; called once, before its {@code closed} goes out, and only for a
         * window whose {@link #windowOpened} ran (a window that closed while opening gets
         * neither). Called on the thread that closes the window: the control thread
         * ({@code close}, a failed resize, teardown) or the router's worker (app exit, a stream
         * failure). It may wait for an audio send to that window already in flight, which may wait
         * on the link like video; that wait is bounded by the link, like the {@code closed} write
         * that follows. The default does nothing.
         */
        default void windowClosed(int win) {
        }

        /**
         * One {@code audio} frame from lanternd for the open window {@code win} (the PC's
         * microphone for the app). Called on the control thread, so it must not block. The
         * default drops it.
         */
        default void audio(int win, AudioBlock block) {
        }
    }

    /** The launcher label of {@code pkg} in {@code user} for {@code opened.label}, or null if unknown. */
    public interface Labels {
        String label(String pkg, int user);
    }

    static final Labels NO_LABELS = (p, u) -> null;

    static final Extras NO_EXTRAS = new Extras() {
        @Override
        public void ime(int display, String op, String text) {
        }

        @Override
        public void clip(String text) {
        }
    };

    /**
     * @param sessionStarter called once, after a valid Hello and before the Hello reply (an
     *     unauthenticated client never changes phone state); its result is closed last at exit
     * @param transport closed first at exit, so writers blocked on {@code out} fail instead of hanging
     */
    public Router(DataInputStream in, DataOutputStream out, AppDisplayFactory factory, Injector injector,
            ControlCodec codec, String token, Callable<AutoCloseable> sessionStarter, Closeable transport,
            Consumer<String> log) {
        this.in = in;
        this.out = out;
        this.factory = factory;
        this.injector = injector;
        this.codec = codec;
        this.token = token;
        this.sessionStarter = sessionStarter;
        this.transport = transport;
        this.log = log;
    }

    /**
     * Whether lanternd wants the Lantern keyboard for this session (the hello's optional
     * {@code keyboard}, true when absent). Valid from the session starter on.
     */
    public boolean keyboardWanted() {
        return keyboardWanted;
    }

    /**
     * Whether lanternd wants the phone's own screen (panel) off for this session (the hello's
     * optional {@code screen_off}, true when absent). Valid from the session starter on.
     */
    public boolean screenOffWanted() {
        return screenOffWanted;
    }

    /**
     * Whether lanternd wants the phone's notifications for this session (the hello's optional
     * {@code notifications}, true when absent). Valid from the session starter on.
     */
    public boolean notificationsWanted() {
        return notificationsWanted;
    }

    /**
     * Runs on the control thread right after the hello reply, before any host frame is read
     * ({@code Main} sends {@code companion{state}} from it). A throwing hook is logged, not fatal.
     * Set before {@link #run}.
     */
    public void setOnSessionUp(Runnable r) {
        onSessionUp = r == null ? () -> { } : r;
    }

    /** Set before {@link #run}; the default does nothing. */
    public void setExtras(Extras e) {
        extras = e == null ? NO_EXTRAS : e;
    }

    /** Where {@code opened.label} comes from (the companion's catalogue); the default knows none. */
    public void setLabels(Labels l) {
        labels = l == null ? NO_LABELS : l;
    }

    /**
     * Sends {@code m} to lanternd on stream 0 (any thread). Before the session is up (hello reply
     * sent) it is held and sent right after the {@link #setOnSessionUp} hook's messages; it is
     * dropped if the session never comes up. False once tearing down or on a write failure.
     */
    public boolean sendSession(Msg m) {
        synchronized (sessionLock) {
            if (stopping) {
                return false;
            }
            if (!sessionUp) {
                early.add(m);
                return true;
            }
        }
        return send(0, m);
    }

    /**
     * Sends {@code m} on window {@code win}'s stream (any thread). False, sending nothing, unless
     * {@code win} is open and not closing, or on a write failure. May wait on the link like
     * video.
     */
    public boolean sendWindow(int win, Msg m) {
        Win wn = windows.get(win);
        if (win == 0 || wn == null || wn.closing.get()) {
            return false;
        }
        return send(win, m);
    }

    /**
     * Sends {@code len} bytes of {@code samples} as one {@code audio} frame on window {@code win}'s
     * stream (any thread). False, sending nothing, unless {@code win} is open and not closing, the
     * block is whole stereo frames within {@link AudioBlock#MAX_SAMPLES}, and the write works.
     * Never logs a sample; may wait on the link like video.
     */
    public boolean sendAudio(int win, long ptsUs, byte[] samples, int len) {
        Win wn = windows.get(win);
        if (win == 0 || wn == null || wn.closing.get()) {
            return false;
        }
        byte[] payload;
        try {
            payload = AudioBlock.encode(ptsUs, samples, 0, len);
        } catch (IllegalArgumentException | IndexOutOfBoundsException e) {
            return false;
        }
        try {
            Proto.write(out, Proto.KIND_AUDIO, win, payload);
            return true;
        } catch (IOException e) {
            return false;
        }
    }

    /** One open (or opening) window: also its video sink. */
    private final class Win implements VideoSink {
        final int id;
        final AtomicBoolean closing = new AtomicBoolean();
        volatile DisplayHandle handle;
        /**
         * Orders the window's two audio hooks: {@code windowOpened} runs only while not closing,
         * {@code windowClosed} only after it ran (fix round 1, G1).
         */
        final Object audioLock = new Object();
        /** Guarded by {@link #audioLock}: {@code windowOpened} ran. */
        boolean audioOpened;
        /** Video produced before Opened went out; flushed right after it. */
        private List<byte[]> pending = new ArrayList<>();
        private boolean ready;

        Win(int id) {
            this.id = id;
        }

        @Override
        public void packet(int win, long ptsUs, boolean config, boolean key, ByteBuffer data) {
            byte[] payload = Proto.encodeVideo(ptsUs, config, key, data);
            synchronized (this) {
                if (closing.get()) {
                    return;
                }
                if (!ready) {
                    pending.add(payload);
                    return;
                }
            }
            try {
                Proto.write(out, Proto.KIND_VIDEO, id, payload);
            } catch (IOException e) {
                // The display's drain loop reports this as a stream failure.
                throw new UncheckedIOException(e);
            }
        }

        /** Sends Opened, then any video produced while opening, then lets video flow live. */
        synchronized void ready(Msg opened) {
            send(id, opened);
            for (byte[] p : pending) {
                try {
                    Proto.write(out, Proto.KIND_VIDEO, id, p);
                } catch (IOException e) {
                    log.accept("win " + id + ": buffered video write failed: " + e);
                    break;
                }
            }
            pending = null;
            ready = true;
        }
    }

    /** Returns at EOF, Bye, a host Error, or after reporting a session/protocol error. */
    public void run() {
        try {
            if (handshake()) {
                worker.scheduleWithFixedDelay(this::poll, POLL_MS, POLL_MS, TimeUnit.MILLISECONDS);
                loop();
            }
        } catch (ProtocolError e) {
            log.accept("router: " + e.getMessage());
            Msg err = Msg.of("error").put("msg", e.getMessage());
            if (e.code != null) {
                // code "version": lanternd fails hard instead of retrying the same helper.
                err.put("code", e.code).put("version", Proto.VERSION);
            }
            sendFinal(err);
        } catch (IOException e) {
            log.accept("router: connection ended: " + e);
        } catch (RuntimeException e) {
            log.accept("router: internal error: " + e);
            sendFinal(Msg.of("error").put("msg", "internal error: " + e));
        } finally {
            teardown();
        }
    }

    private boolean handshake() throws IOException, ProtocolError {
        Proto.Frame f = Proto.read(in);
        if (f == null) {
            log.accept("router: EOF before hello");
            return false;
        }
        if (f.kind != Proto.KIND_CONTROL || f.stream != 0) {
            throw new ProtocolError("expected hello on stream 0 first");
        }
        Msg m = decode(f.payload);
        if (!m.t.equals("hello")) {
            throw new ProtocolError("expected hello first, got " + m.t);
        }
        long version = field(m, "version");
        if (version != Proto.VERSION) {
            throw new ProtocolError("protocol version mismatch: helper speaks " + Proto.VERSION
                + ", host sent " + version + "; update lantern so both sides match", "version");
        }
        String got = text(m, "token");
        if (!MessageDigest.isEqual(got.getBytes(StandardCharsets.UTF_8), token.getBytes(StandardCharsets.UTF_8))) {
            throw new ProtocolError("bad session token: this helper was started by another lanternd");
        }
        // Before the starter: it decides whether the session switches the keyboard.
        Object keyboard = m.fields().get("keyboard");
        if (keyboard != null && !(keyboard instanceof Boolean)) {
            throw new ProtocolError("hello.keyboard: want boolean, got " + keyboard);
        }
        keyboardWanted = keyboard == null || (Boolean) keyboard;
        Object screenOff = m.fields().get("screen_off");
        if (screenOff != null && !(screenOff instanceof Boolean)) {
            throw new ProtocolError("hello.screen_off: want boolean, got " + screenOff);
        }
        screenOffWanted = screenOff == null || (Boolean) screenOff;
        Object notifications = m.fields().get("notifications");
        if (notifications != null && !(notifications instanceof Boolean)) {
            throw new ProtocolError("hello.notifications: want boolean, got " + notifications);
        }
        notificationsWanted = notifications == null || (Boolean) notifications;
        try {
            session = sessionStarter.call();
        } catch (Exception e) {
            throw new ProtocolError("session start failed: " + e);
        }
        if (!send(0, Msg.of("hello").put("version", Proto.VERSION).put("token", ""))) {
            throw new IOException("hello reply failed");
        }
        log.accept("router: session up");
        // Under the lock: the hook's messages go first, then anything held, then live ones.
        synchronized (sessionLock) {
            sessionUp = true;
            try {
                onSessionUp.run();
            } catch (RuntimeException e) {
                log.accept("router: session-up hook failed: " + e);
            }
            for (Msg held : early) {
                send(0, held);
            }
            early.clear();
        }
        return true;
    }

    private void loop() throws IOException, ProtocolError {
        while (true) {
            Proto.Frame f = Proto.read(in);
            if (f == null) {
                log.accept("router: EOF");
                return;
            }
            if (f.kind == Proto.KIND_CONTROL) {
                if (!control(f.stream, decode(f.payload))) {
                    return;
                }
            } else if (f.kind == Proto.KIND_INPUT) {
                input(f.stream, f.payload);
            } else if (f.kind == Proto.KIND_AUDIO) {
                audio(f.stream, f.payload);
            } else {
                throw new ProtocolError("unexpected frame kind " + f.kind + " from host");
            }
        }
    }

    /** False when the session should end. */
    private boolean control(int stream, Msg m) throws ProtocolError {
        if (!Msg.TYPES.contains(m.t)) {
            throw new ProtocolError("unknown control type " + m.t);
        }
        if (stream == 0) {
            switch (m.t) {
                case "bye":
                    log.accept("router: bye");
                    return false;
                case "error":
                    log.accept("router: host error: " + m.fields().get("msg"));
                    return false;
                case "clip":
                    clip(m);
                    return true;
                case "unlock":
                    unlock(m);
                    return true;
                case "notif_open":
                    notifOpen(m);
                    return true;
                case "ui_tree":
                    uiTree(m);
                    return true;
                case "ui_type":
                    uiType(m);
                    return true;
                case "lock_query":
                    lockQuery(m);
                    return true;
                case "clip_read":
                    clipRead(m);
                    return true;
                case "clip_write":
                    clipWrite(m);
                    return true;
                default:
                    throw new ProtocolError(m.t + " is not valid on stream 0");
            }
        }
        switch (m.t) {
            case "ui_tree":
                throw new ProtocolError("bad ui_tree"); // stream 0 only
            case "ui_type":
                throw new ProtocolError("bad ui_type"); // stream 0 only
            case "open":
                open(stream, m);
                break;
            case "resize":
                resize(stream, m);
                break;
            case "focus":
                focus(stream);
                break;
            case "close":
                close(stream);
                break;
            case "ime":
                ime(stream, m);
                break;
            default:
                throw new ProtocolError(m.t + " is not valid from the host");
        }
        return true;
    }

    private void open(int win, Msg m) throws ProtocolError {
        String pkg = text(m, "pkg");
        int user = range(m, "user", 0, Integer.MAX_VALUE);
        int w = range(m, "w", 1, 16384);
        int h = range(m, "h", 1, 16384);
        int dpi = range(m, "dpi", 1, 4096);
        boolean sound = want(m, "sound");
        boolean mic = want(m, "mic");
        if (windows.containsKey(win)) {
            send(win, Msg.of("error").put("msg", "window " + win + " is already open"));
            return;
        }
        Win wn = new Win(win);
        DisplayHandle d;
        try {
            d = factory.open(win, pkg, user, w, h, dpi, wn);
        } catch (Exception e) {
            log.accept("router: open win=" + win + " " + pkg + " failed: " + describe(e));
            try {
                extras.openFailed(win);
            } catch (RuntimeException x) {
                log.accept("router: openFailed hook for win=" + win + " failed: " + x);
            }
            send(win, Msg.of("error").put("msg", "open " + pkg + " failed: " + describe(e)));
            send(win, Msg.of("closed").put("reason", "error"));
            return;
        }
        wn.handle = d;
        windows.put(win, wn);
        // Opened carries the display's current size: the app may already have rotated it.
        int ow = d.width();
        int oh = d.height();
        Msg opened = Msg.of("opened").put("display", d.displayId()).put("task", d.taskId()).put("codec", d.codec())
            .put("w", ow).put("h", oh);
        boolean moved = d.moved();
        if (moved) {
            // Optional, only when true: a v1 opened without it is byte-identical to before.
            opened.put("moved", Boolean.TRUE);
        }
        String label = null;
        try {
            label = labels.label(pkg, user);
        } catch (RuntimeException e) {
            log.accept("router: label lookup for " + pkg + " failed: " + e);
        }
        if (label != null) {
            opened.put("label", label); // optional: absent when unknown, so the v1 bytes
        }
        if (d.work()) {
            opened.put("work", Boolean.TRUE); // optional, only when true
        }
        wn.ready(opened);
        log.accept("router: opened win=" + win + " " + pkg + " display=" + d.displayId() + " task=" + d.taskId()
            + (label != null ? " label=\"" + label + "\"" : "") + (d.work() ? " work=true" : "")
            + (moved ? " moved=true (the task existed before the launch; closing the window quits it)" : ""));
        // Listeners after Opened, so nothing they send can precede it. Both hop to the worker: the
        // resize listener runs under the display's lock, the stream listener on its drain thread.
        d.setResizeListener((id, rw, rh) -> submit(() -> {
            if (!wn.closing.get()) {
                send(win, Msg.of("resized").put("w", rw).put("h", rh));
            }
        }));
        d.setStreamListener((id, reason) -> submit(() -> closeWindow(wn, "error", "video stream failed: " + reason)));
        if (d.width() != ow || d.height() != oh) {
            int rw = d.width();
            int rh = d.height();
            submit(() -> send(win, Msg.of("resized").put("w", rw).put("h", rh)));
        }
        // After opened and the listeners: the window's audio (nothing it sends precedes opened).
        // A close that already landed (app exit or a stream failure while opening) skips it, so
        // no rule outlives the window; a close racing it waits on audioLock and releases after.
        synchronized (wn.audioLock) {
            if (!wn.closing.get()) {
                wn.audioOpened = true;
                try {
                    extras.windowOpened(win, pkg, user, sound, mic);
                } catch (RuntimeException e) {
                    log.accept("router: windowOpened hook for win=" + win + " failed: " + e.getClass().getName());
                }
            }
        }
    }

    /** {@code open.sound}/{@code open.mic}: absent is true; anything but a boolean is a protocol error. */
    private static boolean want(Msg m, String key) throws ProtocolError {
        Object v = m.fields().get(key);
        if (v != null && !(v instanceof Boolean)) {
            throw new ProtocolError("open." + key + ": want boolean"); // never the value
        }
        return v == null || (Boolean) v;
    }

    /**
     * An {@code audio} frame from lanternd (the PC's microphone for window {@code win}'s app). On
     * stream 0 (reserved, Decision 2) or undecodable it is a protocol error naming the size only;
     * for an unknown or closing window it is dropped silently; else it goes to
     * {@link Extras#audio}. Never logs a sample.
     */
    private void audio(int win, byte[] payload) throws ProtocolError {
        if (win == 0) {
            throw new ProtocolError("audio on stream 0");
        }
        AudioBlock block;
        try {
            block = AudioBlock.decode(payload);
        } catch (IOException e) {
            throw new ProtocolError("bad audio frame (" + payload.length + " bytes)");
        }
        Win wn = windows.get(win);
        if (wn == null || wn.closing.get()) {
            return; // e.g. racing a close; not worth a log line per block
        }
        try {
            extras.audio(win, block);
        } catch (RuntimeException e) {
            log.accept("router: audio hook for win=" + win + " failed: " + e.getClass().getName());
        }
    }

    private Win live(int win, String what) {
        return live(win, what, "ignored");
    }

    /** As {@link #live(int, String)}; {@code outcome} says in the log what is done instead. */
    private Win live(int win, String what, String outcome) {
        Win wn = windows.get(win);
        if (wn == null || wn.closing.get()) {
            log.accept("router: " + what + " for unknown or closing win=" + win + ", " + outcome);
            return null;
        }
        return wn;
    }

    private void resize(int win, Msg m) throws ProtocolError {
        int w = range(m, "w", 1, 16384);
        int h = range(m, "h", 1, 16384);
        int dpi = range(m, "dpi", 1, 4096);
        Win wn = live(win, "resize");
        if (wn == null) {
            return;
        }
        try {
            wn.handle.resize(w, h, dpi);
        } catch (RuntimeException e) {
            closeWindow(wn, "error", "resize to " + w + "x" + h + " failed: " + describe(e));
            return;
        }
        send(win, Msg.of("resized").put("w", wn.handle.width()).put("h", wn.handle.height()));
    }

    private void focus(int win) {
        Win wn = live(win, "focus");
        if (wn == null) {
            return;
        }
        try {
            injector.focus(wn.handle.taskId());
            wn.handle.requestKeyframe();
        } catch (RuntimeException e) {
            log.accept("router: focus win=" + win + " failed: " + e);
        }
    }

    private void close(int win) {
        Win wn = live(win, "close");
        if (wn != null) {
            closeWindow(wn, "closed", null);
        }
    }

    /** The {@code ime} ops (docs/protocol.md, "Text, clipboard, catalogue rules"). */
    static final java.util.Set<String> IME_OPS = java.util.Collections.unmodifiableSet(
        new java.util.HashSet<>(java.util.Arrays.asList("commit", "compose", "finish")));

    /**
     * {@code ime{op, text}} for a live window goes to {@link Extras#ime} with that window's display
     * (the companion applies it only in an editor on that display); for an unknown or closing
     * window it is dropped. An unknown op or a text over {@link Proto#MAX_IME_TEXT} UTF-8 bytes is a
     * protocol error. Never logs the text.
     */
    private void ime(int win, Msg m) throws ProtocolError {
        String op = text(m, "op");
        if (!IME_OPS.contains(op)) {
            throw new ProtocolError("ime.op=" + op + " is not commit, compose or finish");
        }
        String t = text(m, "text");
        int bytes = utf8Length(t);
        if (bytes > Proto.MAX_IME_TEXT) {
            throw new ProtocolError("ime.text of " + bytes + " bytes exceeds MAX_IME_TEXT");
        }
        Win wn = live(win, "ime");
        if (wn == null) {
            return;
        }
        try {
            extras.ime(wn.handle.displayId(), op, t);
        } catch (RuntimeException e) {
            log.accept("router: ime win=" + win + " op=" + op + " failed: " + e);
        }
    }

    /**
     * {@code clip{text}} on stream 0 (the PC's clipboard) goes to {@link Extras#clip}. A text over
     * {@link Proto#MAX_CLIP} UTF-8 bytes is a protocol error (lanternd never sends one). Never logs
     * the text.
     */
    private void clip(Msg m) throws ProtocolError {
        String t = text(m, "text");
        int bytes = utf8Length(t);
        if (bytes > Proto.MAX_CLIP) {
            throw new ProtocolError("clip.text of " + bytes + " bytes exceeds MAX_CLIP");
        }
        try {
            extras.clip(t);
        } catch (RuntimeException e) {
            log.accept("router: clip of " + bytes + " bytes failed: " + e);
        }
    }

    /** Shortest and longest PIN {@code unlock} accepts. */
    static final int MIN_PIN = 4;
    static final int MAX_PIN = 16;

    /**
     * {@code unlock{pin}} on stream 0 goes to {@link Extras#unlock} as a char[]. A pin that is not
     * a string of {@value #MIN_PIN}..{@value #MAX_PIN} ASCII digits is the protocol error
     * {@code "bad unlock"}, which never names the value. Logs only {@code router: unlock requested}.
     */
    private void unlock(Msg m) throws ProtocolError {
        Object v = m.fields().get("pin");
        if (!(v instanceof String)) {
            throw new ProtocolError("bad unlock");
        }
        String s = (String) v;
        if (s.length() < MIN_PIN || s.length() > MAX_PIN) {
            throw new ProtocolError("bad unlock");
        }
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c < '0' || c > '9') {
                throw new ProtocolError("bad unlock");
            }
        }
        log.accept("router: unlock requested");
        char[] pin = s.toCharArray();
        try {
            extras.unlock(pin);
        } catch (RuntimeException e) {
            // The class only: a careless message could quote the PIN.
            log.accept("router: unlock handler failed: " + e.getClass().getName());
            java.util.Arrays.fill(pin, '\0');
        }
    }

    /**
     * {@code notif_open{key, win}} on stream 0 (a click on the PC). A key that is not
     * {@link Proto#validNotifKey} is the protocol error {@code "bad notif_open"}, which never names
     * the value; {@code win} out of range is a protocol error too. An unknown or closing window is
     * logged and ignored. Otherwise {@link Extras#notifOpen} gets the window's display; whether
     * the click may start anything (notifications on, companion linked) is the handler's call. A
     * throwing handler is logged by class only. Never logs the key.
     */
    private void notifOpen(Msg m) throws ProtocolError {
        Object k = m.fields().get("key");
        if (!(k instanceof String) || !Proto.validNotifKey((String) k)) {
            throw new ProtocolError("bad notif_open");
        }
        String key = (String) k;
        int win = range(m, "win", 1, Integer.MAX_VALUE);
        Win wn = live(win, "notif_open");
        if (wn == null) {
            return;
        }
        int display = wn.handle.displayId();
        log.accept("router: notif_open win=" + win + " display=" + display);
        try {
            extras.notifOpen(display, key);
        } catch (RuntimeException e) {
            log.accept("router: notif_open handler failed: " + e.getClass().getName());
        }
    }

    /**
     * {@code ui_tree{id, win}} on stream 0 (an agent's tree read). An {@code id} that is not an
     * integer {@code >= 0}, or a {@code win} outside 1..MAX_INT, is the protocol error
     * {@code "bad ui_tree"}, which never names the value. An unknown or closing window is answered
     * here, {@code ui_tree_result{code:"no_window"}}, without calling the handler; otherwise
     * {@link Extras#uiTree} gets the window's display and current size. A throwing handler is
     * logged by class only.
     */
    private void uiTree(Msg m) throws ProtocolError {
        Object idv = m.fields().get("id");
        Object winv = m.fields().get("win");
        if (!(idv instanceof Long) || (Long) idv < 0 || !(winv instanceof Long)
                || (Long) winv < 1 || (Long) winv > Integer.MAX_VALUE) {
            throw new ProtocolError("bad ui_tree");
        }
        long id = (Long) idv;
        int win = (int) (long) (Long) winv;
        Win wn = live(win, "ui_tree", "answered no_window");
        if (wn == null) {
            sendSession(Msg.of("ui_tree_result").put("id", id).put("win", win).put("w", 0).put("h", 0)
                .put("error", "window not open").put("code", "no_window"));
            return;
        }
        DisplayHandle d = wn.handle;
        int display = d.displayId();
        log.accept("router: ui_tree id=" + id + " win=" + win + " display=" + display);
        try {
            extras.uiTree(id, win, display, d.width(), d.height());
        } catch (RuntimeException e) {
            log.accept("router: ui_tree handler failed: " + e.getClass().getName());
        }
    }

    /**
     * {@code ui_type{id, win, text}} on stream 0 (an agent's {@code type_text}, design amendment
     * 21). An {@code id} that is not an integer {@code >= 0}, a {@code win} outside 1..MAX_INT, or
     * a {@code text} that is not a non-empty string of at most {@link Proto#MAX_IME_TEXT} UTF-8
     * bytes is the protocol error {@code "bad ui_type"}, which never names the value. An unknown
     * or closing window is answered here, {@code ui_type_result{code:"no_window"}}, without
     * calling the handler; otherwise {@link Extras#uiType} gets the window's display. A throwing
     * handler is logged by class only. Never logs the text.
     */
    private void uiType(Msg m) throws ProtocolError {
        Object idv = m.fields().get("id");
        Object winv = m.fields().get("win");
        Object tv = m.fields().get("text");
        if (!(idv instanceof Long) || (Long) idv < 0 || !(winv instanceof Long)
                || (Long) winv < 1 || (Long) winv > Integer.MAX_VALUE
                || !(tv instanceof String) || ((String) tv).isEmpty()
                || utf8Length((String) tv) > Proto.MAX_IME_TEXT) {
            throw new ProtocolError("bad ui_type");
        }
        long id = (Long) idv;
        int win = (int) (long) (Long) winv;
        String text = (String) tv;
        Win wn = live(win, "ui_type", "answered no_window");
        if (wn == null) {
            sendSession(Msg.of("ui_type_result").put("id", id).put("win", win)
                .put("error", "window not open").put("code", "no_window"));
            return;
        }
        int display = wn.handle.displayId();
        log.accept("router: ui_type id=" + id + " win=" + win + " display=" + display);
        try {
            extras.uiType(id, win, display, text);
        } catch (RuntimeException e) {
            log.accept("router: ui_type handler failed: " + e.getClass().getName());
        }
    }

    /** The {@code id} of an agent request: an integer {@code >= 0}, else {@code bad}, which never names the value. */
    private static long agentId(Msg m, String bad) throws ProtocolError {
        Object idv = m.fields().get("id");
        if (!(idv instanceof Long) || (Long) idv < 0) {
            throw new ProtocolError(bad);
        }
        return (Long) idv;
    }

    /**
     * {@code lock_query{id}} on stream 0 (an agent's fresh lock read) goes to
     * {@link Extras#lockQuery}. A bad {@code id} is the protocol error {@code "bad lock_query"}.
     * A throwing handler is logged by class only.
     */
    private void lockQuery(Msg m) throws ProtocolError {
        long id = agentId(m, "bad lock_query");
        log.accept("router: lock_query id=" + id);
        try {
            extras.lockQuery(id);
        } catch (RuntimeException e) {
            log.accept("router: lock_query handler failed: " + e.getClass().getName());
        }
    }

    /**
     * {@code clip_read{id}} on stream 0 (an agent's fresh clipboard read) goes to
     * {@link Extras#clipRead}. A bad {@code id} is the protocol error {@code "bad clip_read"}. A
     * throwing handler is logged by class only.
     */
    private void clipRead(Msg m) throws ProtocolError {
        long id = agentId(m, "bad clip_read");
        log.accept("router: clip_read id=" + id);
        try {
            extras.clipRead(id);
        } catch (RuntimeException e) {
            log.accept("router: clip_read handler failed: " + e.getClass().getName());
        }
    }

    /**
     * {@code clip_write{id, text}} on stream 0 (an agent's clipboard write) goes to
     * {@link Extras#clipWrite}. A bad {@code id}, or a {@code text} that is not a non-empty string,
     * is the protocol error {@code "bad clip_write"}; a text over {@link Proto#MAX_CLIP} UTF-8 bytes
     * is a protocol error naming its size. Neither names the value. A throwing handler is logged
     * by class only. Never logs the text.
     */
    private void clipWrite(Msg m) throws ProtocolError {
        long id = agentId(m, "bad clip_write");
        Object tv = m.fields().get("text");
        if (!(tv instanceof String) || ((String) tv).isEmpty()) {
            throw new ProtocolError("bad clip_write");
        }
        String text = (String) tv;
        int bytes = utf8Length(text);
        if (bytes > Proto.MAX_CLIP) {
            throw new ProtocolError("clip_write.text of " + bytes + " bytes exceeds MAX_CLIP");
        }
        log.accept("router: clip_write id=" + id + " (" + bytes + " bytes)");
        try {
            extras.clipWrite(id, text);
        } catch (RuntimeException e) {
            log.accept("router: clip_write handler failed: " + e.getClass().getName());
        }
    }

    /**
     * Whether a window that is open and not closing shows on {@code display} (any thread). The
     * notification opener checks it right before it starts the trampoline (R12).
     */
    public boolean displayOpen(int display) {
        for (Win wn : windows.values()) {
            DisplayHandle h = wn.handle;
            if (h != null && !wn.closing.get() && h.displayId() == display) {
                return true;
            }
        }
        return false;
    }

    /** UTF-8 length of {@code s} without encoding it; an unpaired surrogate counts as 3 bytes (an over-estimate). */
    static int utf8Length(String s) {
        int n = 0;
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c < 0x80) {
                n += 1;
            } else if (c < 0x800) {
                n += 2;
            } else if (Character.isHighSurrogate(c) && i + 1 < s.length() && Character.isLowSurrogate(s.charAt(i + 1))) {
                n += 4;
                i++;
            } else {
                n += 3;
            }
        }
        return n;
    }

    private void input(int win, byte[] payload) throws ProtocolError {
        Proto.InputEvent ev;
        try {
            ev = Proto.decodeInput(payload);
        } catch (IOException e) {
            throw new ProtocolError("bad input event: " + e.getMessage());
        }
        Win wn = windows.get(win);
        if (wn == null || wn.closing.get()) {
            return; // e.g. racing a close; not worth a log line per event
        }
        DisplayHandle d = wn.handle;
        try {
            // The window normalizes to the video it shows, which is the encoder's top-left crop
            // of the display: scale by the video size, not the display's.
            injector.inject(d.displayId(), d.videoWidth(), d.videoHeight(), ev);
        } catch (RuntimeException e) {
            log.accept("router: inject win=" + win + " failed: " + e);
        }
    }

    /**
     * Closes {@code wn} once (later calls, e.g. a stream failure fired by the close itself, are
     * ignored), then reports {@code error{msg}} (if {@code err}) and {@code closed{reason}}. Silent
     * during teardown.
     */
    private void closeWindow(Win wn, String reason, String err) {
        if (!wn.closing.compareAndSet(false, true)) {
            return;
        }
        windows.remove(wn.id, wn);
        log.accept("router: closing win=" + wn.id + " reason=" + reason + (err != null ? " (" + err + ")" : ""));
        try {
            wn.handle.close();
        } catch (RuntimeException e) {
            log.accept("router: close win=" + wn.id + " failed: " + e);
        }
        // Every path, teardown included: the window's audio rules go with it. Only after its
        // windowOpened (which a close during the open skips: closing is already set).
        synchronized (wn.audioLock) {
            if (wn.audioOpened) {
                try {
                    extras.windowClosed(wn.id);
                } catch (RuntimeException e) {
                    log.accept("router: windowClosed hook for win=" + wn.id + " failed: " + e.getClass().getName());
                }
            }
        }
        if (stopping) {
            return;
        }
        if (err != null) {
            send(wn.id, Msg.of("error").put("msg", err));
        }
        send(wn.id, Msg.of("closed").put("reason", reason));
    }

    /** Worker thread, every POLL_MS: windows whose app quit are closed as app_exited. */
    private void poll() {
        for (Win wn : windows.values()) {
            if (stopping) {
                return;
            }
            if (wn.closing.get()) {
                continue;
            }
            try {
                if (wn.handle.taskVanished()) {
                    closeWindow(wn, "app_exited", null);
                }
            } catch (RuntimeException e) {
                log.accept("router: poll win=" + wn.id + " failed: " + e);
            }
        }
    }

    private void submit(Runnable r) {
        try {
            worker.execute(() -> {
                try {
                    r.run();
                } catch (RuntimeException e) {
                    log.accept("router: worker task failed: " + e);
                }
            });
        } catch (RejectedExecutionException e) {
            // tearing down
        }
    }

    private boolean send(int stream, Msg m) {
        try {
            Proto.write(out, Proto.KIND_CONTROL, stream, codec.encode(m));
            return true;
        } catch (IOException e) {
            log.accept("router: send " + m.t + " on " + stream + " failed: " + e);
            return false;
        }
    }

    /** The session-ending error, written by a helper thread so a jammed socket can't stall teardown. */
    private void sendFinal(Msg error) {
        Thread t = new Thread(() -> send(0, error), "lantern-final-error");
        t.setDaemon(true);
        t.start();
        try {
            t.join(FINAL_WRITE_MS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    private void teardown() {
        stopping = true;
        try {
            transport.close();
        } catch (IOException | RuntimeException e) {
            log.accept("router: transport close failed: " + e);
        }
        worker.shutdown();
        try {
            if (!worker.awaitTermination(WORKER_DRAIN_MS, TimeUnit.MILLISECONDS)) {
                log.accept("router: worker still busy after " + WORKER_DRAIN_MS + " ms");
            }
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        for (Win wn : windows.values()) {
            closeWindow(wn, "closed", null);
        }
        if (session != null) {
            try {
                session.close();
            } catch (Exception e) {
                log.accept("router: session close failed: " + e);
            }
        }
        log.accept("router: done");
    }

    private Msg decode(byte[] payload) throws ProtocolError {
        try {
            return codec.decode(payload);
        } catch (IOException e) {
            // Never the parser's message: it may quote the payload (typed or clipboard text), and
            // this one is logged here and by lanternd.
            throw new ProtocolError("bad control message (" + payload.length + " bytes)");
        }
    }

    private static long field(Msg m, String key) throws ProtocolError {
        try {
            return m.num(key);
        } catch (IOException e) {
            throw new ProtocolError(e.getMessage());
        }
    }

    private static String text(Msg m, String key) throws ProtocolError {
        try {
            return m.str(key);
        } catch (IOException e) {
            throw new ProtocolError(e.getMessage());
        }
    }

    private static int range(Msg m, String key, int min, int max) throws ProtocolError {
        long v = field(m, key);
        if (v < min || v > max) {
            throw new ProtocolError(m.t + "." + key + "=" + v + " out of range " + min + ".." + max);
        }
        return (int) v;
    }

    /** {@code e} plus its causes' messages: "open x win=1: no launch intent for x". */
    private static String describe(Throwable e) {
        StringBuilder b = new StringBuilder(String.valueOf(e.getMessage() != null ? e.getMessage() : e.toString()));
        for (Throwable c = e.getCause(); c != null && c != c.getCause(); c = c.getCause()) {
            b.append(": ").append(c.getMessage() != null ? c.getMessage() : c.toString());
        }
        return b.toString();
    }
}
