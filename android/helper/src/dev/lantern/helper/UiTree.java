package dev.lantern.helper;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/**
 * Reads a Lantern window's element tree for lanternd's {@code ui_tree} (Plan 8a, Task 2), and sets
 * the text of its input-focused field for lanternd's {@code ui_type} (an agent's
 * {@code type_text}, design amendment 21: through this UiAutomation connection, never the
 * keyboard, never moving a focus). Pure
 * Java: the UiAutomation lives behind {@link Source} ({@link DeviceUiSource} on the phone), so the
 * queue, the idle detach, the walk and its caps run in host-JVM tests.
 *
 * <p>Reads and types ("requests") run one at a time on {@code exec} (one thread,
 * {@code lantern-ui}), in one queue on one connection. {@link #request} and {@link #type} never
 * block: at most {@link #QUEUE} requests wait, more are answered {@code busy} at once. The
 * source is connected on the first read with {@link #CONNECT_FLAGS} only, never retried by itself
 * when that fails, and detached {@link #IDLE_DETACH_MS} after the last read, at {@link #close}, or
 * after any throw while reading (the next read connects afresh). A read that connected itself and
 * sees no window on its display asks again every {@link #WINDOWS_POLL_MS} for up to
 * {@link #WINDOWS_WAIT_MS} (a new connection's window list fills in a moment after the connect),
 * stopping at once at {@link #close}; a read on an attached connection answers at once. After an in-use refusal the
 * refused connection's own thread is stopped ({@link Source#stopRefused}) and, for
 * {@link #IN_USE_COOL_DOWN_MS}, reads are answered {@code ui_in_use} without connecting. Only the
 * requested display's windows are asked for.
 *
 * <p>A type finds the node with input focus ({@link Node#inputFocus}) in the windows of the
 * window's display, first one that is editable; none is {@code no_field}. The field's text
 * (nothing when it shows its hint) plus the new text is set ({@link Node#setText}), the cursor put
 * at the end, and the field read back: {@code done} only when it now ends with the new text, else
 * {@code not_applied}. A password field is never read: it is set to the new text alone and
 * judged by the set action's answer. A type more than {@link #TYPE_STALE_MS} past its receipt
 * when it would start, or again right before the set (after the attach, the window poll and the
 * field search), sets nothing and is answered {@code stale} (he may be using the phone by now;
 * lanternd checked his pause only when it sent the type). So every set starts within
 * {@link #TYPE_STALE_MS} of the type's receipt.
 *
 * <p>Privacy: the tree's text goes only into the reply's {@code nodes} string; a typed text only
 * into the field. Logs and error strings carry ids, counts, sizes and exception class names, never
 * a text and never an exception's message. A password field's text is never read.
 */
final class UiTree {
    /** Detach this long after the last read ends (spike S9 ruling). */
    static final long IDLE_DETACH_MS = 2000;
    /** Reads that may wait behind the running one. */
    static final int QUEUE = 4;
    /** {@code UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES}, the only flag ever used. */
    static final int CONNECT_FLAGS = 1;
    /** The walk stops (truncated) once this long has passed since it began. */
    static final long WALK_LIMIT_MS = 3000;
    /** A read that waited longer than this (lanternd's TREE_LIMIT) is answered busy unread. */
    static final long STALE_MS = 10_000;
    /**
     * A type more than this past its receipt (checked before it runs and again right before the
     * set) sets nothing and is answered {@code stale} (retryable): lanternd checked his pause
     * when it sent the type, and he may be using the phone by now (fix 6 rounds 1 and 2, design
     * amendment 21).
     */
    static final long TYPE_STALE_MS = 1_000;
    /** For this long after an in-use answer, reads are answered {@code ui_in_use} without connecting. */
    static final long IN_USE_COOL_DOWN_MS = 1000;
    /** Most nodes in one reply (lantern_proto::MAX_UI_NODES). */
    static final int MAX_UI_NODES = 2000;
    /** Most UTF-8 bytes of one text or desc (lantern_proto::MAX_UI_TEXT). */
    static final int MAX_UI_TEXT = 1 << 10;
    /** Most UTF-8 bytes of the node list's JSON (lantern_proto::MAX_UI_TREE). */
    static final int MAX_UI_TREE = 3 << 20;
    /** After a fresh attach that sees no window: ask windows() again this often... */
    static final long WINDOWS_POLL_MS = 50;
    /** ...until this long has passed since the connect returned (then {@code no_content}). */
    static final long WINDOWS_WAIT_MS = 2000;

    /** Milliseconds on a monotonic clock, and the sleeper of the fresh-attach window poll. */
    interface Clock {
        long now();

        /** Sleeps {@code ms} on the calling thread (host tests move a fake clock instead). */
        default void sleep(long ms) throws InterruptedException {
            Thread.sleep(ms);
        }
    }

    /** The phone's UiAutomation, or a test fake. Called on the {@code exec} thread (and from close). */
    interface Source {
        /** Registers with {@code flags}; {@link InUseException} when another tool holds it. */
        void connect(int flags) throws InUseException, Exception;

        /** The windows on {@code display} only, in the system's order; empty when none. */
        List<Win> windows(int display) throws Exception;

        /**
         * Detaches. True when a registration was really removed: always for an attached
         * connection; after a failed connect only when the half-made one had been registered.
         */
        boolean disconnect();

        /**
         * After {@link InUseException}: stops the refused connection's own looper thread (the
         * platform starts it before the system refuses), best effort. Nothing is registered.
         */
        void stopRefused() throws Exception;
    }

    /** Another tool (uiautomator, a UI test) holds the phone's one UiAutomation. */
    static final class InUseException extends Exception {
        InUseException() {
            super("in use by another tool");
        }
    }

    interface Win {
        /** The window's root node, or null when its content cannot be read (a secure window). */
        Node root();
    }

    interface Node {
        String cls();

        CharSequence text();

        CharSequence desc();

        String res();

        /** left, top, right, bottom in display pixels. */
        int[] bounds();

        /** Letters as lantern_proto::UiNode.f; {@code p} for a password field. */
        String flags();

        int childCount();

        /** Null allowed (a child that went away). */
        Node child(int i);

        void recycle();

        /** On a window's root: the node with input focus in that window, or null. */
        Node inputFocus();

        /** The field shows its hint (its {@link #text} is then the hint, not a text). */
        boolean showingHint();

        /** {@code ACTION_SET_TEXT}; false when the node refused it. */
        boolean setText(String text);

        /** {@code ACTION_SET_SELECTION}; false when the node refused it. */
        boolean setSelection(int start, int end);

        /** Re-reads the node from the app; false when it is gone. */
        boolean refresh();
    }

    /** One tree read, or one type when {@link #text} is set. Never printed (it may hold a text). */
    private static final class Req {
        final long id;
        final int win;
        final int display;
        final int w;
        final int h;
        final long at;
        /** The text to type; null for a tree read. */
        final String text;

        Req(long id, int win, int display, int w, int h, long at, String text) {
            this.id = id;
            this.win = win;
            this.display = display;
            this.w = w;
            this.h = h;
            this.at = at;
            this.text = text;
        }

        String what() {
            return text == null ? "tree" : "type";
        }
    }

    private final Source source;
    private final Consumer<Msg> send;
    private final Clock clock;
    private final ScheduledExecutorService exec;
    private final Consumer<String> log;

    private final Object lock = new Object();
    private final ArrayDeque<Req> queue = new ArrayDeque<>();
    /** A read or an idle detach is using the source (on exec). */
    private boolean busy;
    private boolean connected;
    private boolean closed;
    private ScheduledFuture<?> detach;
    /** On exec only: when the last in-use answer from a real connect was given, if any. */
    private boolean refusedOnce;
    private long refusedAt;

    UiTree(Source source, Consumer<Msg> send, Clock clock, ScheduledExecutorService exec, Consumer<String> log) {
        this.source = source;
        this.send = send;
        this.clock = clock;
        this.exec = exec;
        this.log = log;
    }

    /** Queues one read (any thread, never blocks). The answer goes through {@code send}. */
    void request(long id, int win, int display, int w, int h) {
        queue(new Req(id, win, display, w, h, clock.now(), null));
    }

    /**
     * Queues one type of {@code text} into the input-focused field on window {@code win}'s
     * {@code display} (any thread, never blocks). The answer, {@code ui_type_result}, goes
     * through {@code send}. The text is never logged.
     */
    void type(long id, int win, int display, String text) {
        queue(new Req(id, win, display, 0, 0, clock.now(), text));
    }

    private void queue(Req r) {
        String refused = null;
        synchronized (lock) {
            if (closed) {
                refused = "ended";
            } else if (queue.size() >= QUEUE) {
                refused = "busy";
            } else {
                queue.add(r);
            }
        }
        if (refused != null) {
            if (refused.equals("busy")) {
                log.accept("ui: " + r.what() + " win=" + r.win + " refused, " + QUEUE + " requests waiting");
                fail(r, "busy", r.text == null ? "too many tree reads waiting" : "too many UI requests waiting");
            } else {
                fail(r, "session_ended", "session ended");
            }
            return;
        }
        try {
            exec.execute(this::next);
        } catch (RejectedExecutionException e) {
            boolean mine;
            synchronized (lock) {
                mine = queue.remove(r);
            }
            if (mine) {
                fail(r, "session_ended", "session ended");
            }
        }
    }

    /**
     * Session end: every waiting read is answered {@code session_ended}, the idle detach is
     * cancelled and the source detached now (by the running read when it ends, if one is running).
     */
    void close() {
        List<Req> waiting;
        boolean detachNow;
        synchronized (lock) {
            if (closed) {
                return;
            }
            closed = true;
            waiting = new ArrayList<>(queue);
            queue.clear();
            cancelDetach();
            detachNow = connected && !busy;
            if (detachNow) {
                connected = false;
            }
        }
        for (Req r : waiting) {
            fail(r, "session_ended", "session ended");
        }
        if (detachNow) {
            disconnect();
        }
    }

    /** On exec: the oldest waiting read. */
    private void next() {
        Req r;
        synchronized (lock) {
            if (closed || busy) {
                return;
            }
            r = queue.poll();
            if (r == null) {
                return;
            }
            busy = true;
            cancelDetach();
        }
        try {
            if (clock.now() - r.at > STALE_MS) {
                // lanternd has already answered it timeout: reading it only keeps us attached.
                log.accept("ui: " + r.what() + " win=" + r.win + " dropped after waiting " + (clock.now() - r.at) + " ms");
                fail(r, "busy", "waited too long behind other reads");
            } else if (r.text != null && clock.now() - r.at > TYPE_STALE_MS) {
                // lanternd checked his pause when it sent the type; after this long he may be
                // using the phone: set nothing, the agent tries again (TYPE_STALE_MS).
                log.accept("ui: type win=" + r.win + " stale after waiting " + (clock.now() - r.at) + " ms");
                fail(r, "stale", STALE_TYPE);
            } else if (r.text == null) {
                read(r);
            } else {
                type(r);
            }
        } finally {
            boolean detachNow = false;
            synchronized (lock) {
                busy = false;
                if (closed) {
                    detachNow = connected;
                    connected = false;
                } else if (connected && queue.isEmpty()) {
                    detach = exec.schedule(this::idleDetach, IDLE_DETACH_MS, TimeUnit.MILLISECONDS);
                }
            }
            if (detachNow) {
                disconnect();
            }
        }
    }

    /** On exec, {@link #IDLE_DETACH_MS} after the last read. */
    private void idleDetach() {
        synchronized (lock) {
            if (closed || busy || !connected || !queue.isEmpty()) {
                return;
            }
            connected = false;
            busy = true;
        }
        try {
            disconnect();
        } finally {
            synchronized (lock) {
                busy = false;
            }
        }
    }

    private void cancelDetach() {
        if (detach != null) {
            detach.cancel(false);
            detach = null;
        }
    }

    private void disconnect() {
        try {
            source.disconnect();
        } catch (Throwable e) {
            log.accept("ui: disconnect failed (" + e.getClass().getName() + ")");
        }
        log.accept("ui: detached");
    }

    /**
     * After a connect that failed other than in-use: "ui: detached" only when the half-made
     * connection had really been registered and was removed (nothing was attached otherwise).
     */
    private void disconnectFailed() {
        boolean removed;
        try {
            removed = source.disconnect();
        } catch (Throwable e) {
            log.accept("ui: disconnect failed (" + e.getClass().getName() + ")");
            removed = false;
        }
        if (removed) {
            log.accept("ui: detached");
        }
    }

    /**
     * On exec, {@code busy} held: connects unless attached. Returns whether it was attached
     * already, or null when the request has been answered (in use, cool-down, connect failure).
     * {@code connectedAt[0]} gets the connect's time.
     */
    private Boolean attach(Req r, long[] connectedAt) {
        boolean wasConnected;
        synchronized (lock) {
            wasConnected = connected;
        }
        if (!wasConnected) {
            if (refusedOnce && clock.now() - refusedAt < IN_USE_COOL_DOWN_MS) {
                // Refused moments ago: answer the same without connecting, so a polling agent
                // makes at most one connect (and one platform thread) per second.
                log.accept("ui: in use by another tool (refused less than " + IN_USE_COOL_DOWN_MS
                    + " ms ago, not connecting)");
                fail(r, "ui_in_use", "UI automation is in use by another tool");
                return null;
            }
            try {
                source.connect(CONNECT_FLAGS);
            } catch (InUseException e) {
                // Android refused the registration ("already registered"): nothing of ours is
                // registered, so there is nothing to disconnect. The half-made connection's own
                // looper thread is still running, though: stop it, best effort.
                try {
                    source.stopRefused();
                } catch (Throwable t) {
                    log.accept("ui: stopping the refused connection's thread failed (" + t.getClass().getName() + ")");
                }
                log.accept("ui: in use by another tool");
                refusedOnce = true;
                refusedAt = clock.now();
                fail(r, "ui_in_use", "UI automation is in use by another tool");
                return null;
            } catch (Throwable e) {
                // Any other failure may come after the system registered us (the platform's connect
                // registers first, then waits for the bind and throws on its timeout): disconnect
                // once, best effort, so the phone's one UiAutomation is never left taken. No retry.
                log.accept("ui: connect failed (" + e.getClass().getName() + ")");
                disconnectFailed();
                fail(r, "ui_unavailable", "UI automation unavailable (" + e.getClass().getName() + ")");
                return null;
            }
            synchronized (lock) {
                connected = true;
            }
            connectedAt[0] = clock.now();
            log.accept("ui: attached");
        }
        return wasConnected;
    }

    /**
     * On exec: the windows of {@code r}'s display, polled after a fresh attach; null when the
     * request has been answered (none, or close() cut the poll short).
     */
    private List<Win> windowsFor(Req r, boolean wasConnected, long connectedAt) throws Exception {
        List<Win> ws = source.windows(r.display);
        if (!wasConnected && (ws == null || ws.isEmpty())) {
            ws = pollWindows(r.display, connectedAt);
        }
        if (ws == null || ws.isEmpty()) {
            if (isClosed()) {
                fail(r, "session_ended", "session ended"); // close() cut the poll short
                return null;
            }
            fail(r, "no_content", "no window on this display yet");
            return null;
        }
        return ws;
    }

    /** One read on exec, {@code busy} held. */
    private void read(Req r) {
        long[] connectedAt = {0};
        Boolean wasConnected = attach(r, connectedAt);
        if (wasConnected == null) {
            return;
        }
        long t0 = clock.now();
        Walk walk = new Walk();
        try {
            List<Win> ws = windowsFor(r, wasConnected, connectedAt[0]);
            if (ws == null) {
                return;
            }
            walk.t0 = clock.now(); // the budget covers the walk, not windows()
            walk.run(ws);
            walk.recycleAll(); // the open path left by a cap or the time limit
        } catch (Throwable e) {
            walk.recycleAll();
            synchronized (lock) {
                connected = false;
            }
            log.accept("ui: tree win=" + r.win + " failed (" + e.getClass().getName() + ")");
            disconnect();
            fail(r, "ui_unavailable", "UI automation unavailable (" + e.getClass().getName() + ")");
            return;
        }
        if (walk.nodes == 0 && walk.roots == 0) {
            fail(r, "no_content", "the window's content cannot be read (a secure window)");
            return;
        }
        String json = walk.out.append(']').toString();
        Msg m = Msg.of("ui_tree_result").put("id", r.id).put("win", r.win).put("w", r.w).put("h", r.h)
            .put("nodes", json);
        if (walk.truncated) {
            m.put("truncated", Boolean.TRUE);
        }
        log.accept("ui: tree win=" + r.win + " nodes=" + walk.nodes + " bytes=" + (walk.bytes + 1)
            + " truncated=" + walk.truncated + " ms=" + (clock.now() - t0));
        send.accept(m);
    }

    /**
     * On exec, after a fresh attach whose first windows() saw none: asks again every
     * {@link #WINDOWS_POLL_MS} until a window shows or {@link #WINDOWS_WAIT_MS} have passed since
     * {@code connectedAt}, or {@link #close} has been called (checked before each sleep and each
     * ask). A throw goes to the caller (handled as the first call's). Interrupted: stops polling
     * (the flag kept) and returns the empty list.
     */
    private List<Win> pollWindows(int display, long connectedAt) throws Exception {
        List<Win> ws = null;
        boolean found = false;
        while (!found && !isClosed()) {
            long left = WINDOWS_WAIT_MS - (clock.now() - connectedAt);
            if (left <= 0) {
                break;
            }
            try {
                clock.sleep(Math.min(WINDOWS_POLL_MS, left));
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            }
            if (isClosed()) {
                break;
            }
            ws = source.windows(display);
            found = ws != null && !ws.isEmpty();
        }
        log.accept("ui: " + (found ? "windows" : isClosed() ? "window poll stopped (session ended)" : "no window")
            + " after " + (clock.now() - connectedAt) + " ms");
        return ws;
    }

    private boolean isClosed() {
        synchronized (lock) {
            return closed;
        }
    }

    /** {@code no_field}'s error. */
    static final String NO_FIELD = "no text field has input focus in this window; tap a text field first";
    /** {@code stale}'s error (a type that waited over {@link #TYPE_STALE_MS}). */
    static final String STALE_TYPE = "the type waited too long behind other UI requests; nothing was set";
    /** {@code not_applied}'s error. */
    static final String NOT_APPLIED = "the field did not take the text (the app may not accept it this way)";

    /**
     * One type on exec, {@code busy} held: the editable input-focused node of the display's
     * windows (in the system's order) gets its text (nothing of a hint) plus {@code r.text}, the
     * cursor at the end; read back, it must end with {@code r.text}. A password field is set to
     * {@code r.text} alone, never read, and judged by the set action's answer. Logs the window,
     * the outcome and the time only.
     */
    private void type(Req r) {
        long[] connectedAt = {0};
        Boolean wasConnected = attach(r, connectedAt);
        if (wasConnected == null) {
            return;
        }
        long t0 = clock.now();
        String outcome;
        Node field = null;
        try {
            List<Win> ws = windowsFor(r, wasConnected, connectedAt[0]);
            if (ws == null) {
                log.accept("ui: type win=" + r.win + " no window ms=" + (clock.now() - t0));
                return;
            }
            for (Win w : ws) {
                Node root = w.root();
                if (root == null) {
                    continue;
                }
                Node f;
                try {
                    f = root.inputFocus();
                } finally {
                    root.recycle();
                }
                if (f == null) {
                    continue;
                }
                String flags = f.flags();
                if (flags != null && flags.indexOf('e') >= 0) {
                    field = f;
                    break;
                }
                f.recycle();
            }
            if (field == null) {
                outcome = "no_field";
                fail(r, "no_field", NO_FIELD);
            } else if (isClosed()) {
                outcome = "session_ended";
                fail(r, "session_ended", "session ended");
            } else {
                outcome = setInto(field, r);
                if (outcome.equals("done")) {
                    send.accept(Msg.of("ui_type_result").put("id", r.id).put("win", r.win));
                } else if (outcome.equals("stale")) {
                    fail(r, "stale", STALE_TYPE);
                } else {
                    fail(r, "not_applied", NOT_APPLIED);
                }
            }
        } catch (Throwable e) {
            synchronized (lock) {
                connected = false;
            }
            log.accept("ui: type win=" + r.win + " failed (" + e.getClass().getName() + ")");
            recycleQuietly(field);
            disconnect();
            fail(r, "ui_unavailable", "UI automation unavailable (" + e.getClass().getName() + ")");
            return;
        }
        recycleQuietly(field);
        log.accept("ui: type win=" + r.win + " " + outcome + " ms=" + (clock.now() - t0));
    }

    /**
     * Sets {@code r.text} into {@code field} as {@link #type} says: {@code done} when it took
     * it, {@code not_applied} when not, {@code stale} (nothing set) when the type is more than
     * {@link #TYPE_STALE_MS} past its receipt right before the set action (fix 6 round 2: the
     * attach and a fresh attach's window poll can take seconds, and no set may start later).
     */
    private String setInto(Node field, Req r) {
        String add = r.text;
        String flags = field.flags();
        boolean password = flags != null && flags.indexOf('p') >= 0;
        String want;
        if (password) {
            want = add;
        } else {
            CharSequence now = field.showingHint() ? null : field.text();
            want = (now == null ? "" : now.toString()) + add;
        }
        if (clock.now() - r.at > TYPE_STALE_MS) {
            return "stale";
        }
        if (!field.setText(want)) {
            return "not_applied";
        }
        field.setSelection(want.length(), want.length());
        if (password) {
            return "done";
        }
        if (!field.refresh() || field.showingHint()) {
            return "not_applied";
        }
        CharSequence after = field.text();
        return after != null && after.toString().endsWith(add) ? "done" : "not_applied";
    }

    private static void recycleQuietly(Node n) {
        if (n == null) {
            return;
        }
        try {
            n.recycle();
        } catch (RuntimeException e) {
            // the connection is gone; nothing left to free
        }
    }

    private void fail(Req r, String code, String error) {
        if (r.text != null) {
            send.accept(Msg.of("ui_type_result").put("id", r.id).put("win", r.win)
                .put("error", error).put("code", code));
            return;
        }
        send.accept(Msg.of("ui_tree_result").put("id", r.id).put("win", r.win).put("w", r.w).put("h", r.h)
            .put("error", error).put("code", code));
    }

    /**
     * Depth-first, pre-order walk with an explicit stack (no recursion: a 100000-deep chain must not
     * overflow the thread's stack). Node ids count from 0 in visit order; children are fetched
     * lazily, so at most one path's nodes are held. Every node fetched is recycled.
     */
    private final class Walk {
        /** When the walk began (after windows() returned). */
        long t0;
        final StringBuilder out = new StringBuilder("[");
        /** UTF-8 bytes in {@link #out}, the closing bracket not counted. */
        int bytes = 1;
        int nodes;
        /** Windows whose root could be read. */
        int roots;
        boolean truncated;
        /** Open path: node, its id, the next child index. */
        final ArrayDeque<Frame> stack = new ArrayDeque<>();

        final class Frame {
            final Node node;
            final int id;
            int next;

            Frame(Node node, int id) {
                this.node = node;
                this.id = id;
            }
        }

        /**
         * The {@link #WALK_LIMIT_MS} budget bounds the walk's node work only, not the whole read:
         * the queue wait, the connect (the platform waits up to 5 s for its bind), windows(), the
         * first root() and one binder call still in flight when the budget passes all come on top.
         * A reply later than lanternd's TREE_LIMIT finds no pending request there and is dropped by
         * its id; the stale check keeps the queue from compounding it.
         */
        boolean outOfTime() {
            return clock.now() - t0 >= WALK_LIMIT_MS;
        }

        void run(List<Win> ws) {
            for (int wi = 0; wi < ws.size(); wi++) {
                if (wi > 0 && outOfTime()) {
                    truncated = true;
                    return;
                }
                Node root = ws.get(wi).root();
                if (root == null) {
                    continue;
                }
                roots++;
                if (!visit(root, -1)) {
                    return;
                }
                while (!stack.isEmpty()) {
                    Frame f = stack.peek();
                    if (f.next >= f.node.childCount()) {
                        stack.pop().node.recycle();
                        continue;
                    }
                    if (outOfTime()) {
                        truncated = true;
                        return;
                    }
                    Node c = f.node.child(f.next++);
                    if (c != null && !visit(c, f.id)) {
                        return;
                    }
                }
            }
        }

        /** Writes {@code n} and pushes it; false (n recycled, truncated) when a cap stops the walk. */
        boolean visit(Node n, int parent) {
            if (nodes >= MAX_UI_NODES) {
                n.recycle();
                truncated = true;
                return false;
            }
            String f = n.flags();
            if (f == null) {
                f = "";
            }
            CharSequence t = f.indexOf('p') >= 0 ? null : cut(n.text());
            CharSequence d = cut(n.desc());
            StringBuilder one = new StringBuilder(128);
            Writer.node(one, nodes, parent, n.cls(), t, d, n.res(), n.bounds(), f);
            int b = utf8Length(one) + (nodes > 0 ? 1 : 0);
            // + 1 for the closing bracket.
            if (bytes + b + 1 > MAX_UI_TREE) {
                n.recycle();
                truncated = true;
                return false;
            }
            if (nodes > 0) {
                out.append(',');
            }
            out.append(one);
            bytes += b;
            stack.push(new Frame(n, nodes));
            nodes++;
            return true;
        }

        void recycleAll() {
            while (!stack.isEmpty()) {
                try {
                    stack.pop().node.recycle();
                } catch (RuntimeException e) {
                    // the connection is gone; nothing left to free
                }
            }
        }
    }

    /**
     * {@code s} cut to at most {@link #MAX_UI_TEXT} UTF-8 bytes on a code point boundary (an
     * unpaired surrogate counts as the 3 bytes of the U+FFFD it is written as); null stays null.
     */
    static CharSequence cut(CharSequence s) {
        if (s == null) {
            return null;
        }
        int n = 0;
        int i = 0;
        while (i < s.length()) {
            char c = s.charAt(i);
            int len;
            int bytes;
            if (Character.isHighSurrogate(c) && i + 1 < s.length() && Character.isLowSurrogate(s.charAt(i + 1))) {
                len = 2;
                bytes = 4;
            } else {
                len = 1;
                bytes = c < 0x80 ? 1 : c < 0x800 ? 2 : 3;
            }
            if (n + bytes > MAX_UI_TEXT) {
                return s.subSequence(0, i);
            }
            n += bytes;
            i += len;
        }
        return s;
    }

    /** UTF-8 length of text already written by {@link Writer} (no unpaired surrogates left). */
    static int utf8Length(CharSequence s) {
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

    /**
     * The node list's JSON, by hand (no org.json, so host-JVM tests run it). A helper {@link Msg}
     * field holds only a string, a long or a boolean, so the list travels as the string {@code nodes}.
     */
    static final class Writer {
        private Writer() {
        }

        private static final char[] HEX = "0123456789abcdef".toCharArray();

        /**
         * {@code s} as a JSON string: {@code "} and {@code \} escaped, control characters as
         * {@code \}{@code u00XX}, an unpaired surrogate as U+FFFD, everything else raw. Null is
         * written as an empty string.
         */
        static void quote(StringBuilder out, CharSequence s) {
            out.append('"');
            if (s != null) {
                for (int i = 0; i < s.length(); i++) {
                    char c = s.charAt(i);
                    if (c == '"' || c == '\\') {
                        out.append('\\').append(c);
                    } else if (c < 0x20) {
                        out.append("\\u00").append(HEX[c >> 4]).append(HEX[c & 0xf]);
                    } else if (Character.isHighSurrogate(c)) {
                        if (i + 1 < s.length() && Character.isLowSurrogate(s.charAt(i + 1))) {
                            out.append(c).append(s.charAt(++i));
                        } else {
                            out.append('\uFFFD');
                        }
                    } else if (Character.isLowSurrogate(c)) {
                        out.append('\uFFFD');
                    } else {
                        out.append(c);
                    }
                }
            }
            out.append('"');
        }

        /**
         * One node in lantern_proto::UiNode's field order: {@code i, p, c, t?, d?, r?, b, f}
         * ({@code t}/{@code d}/{@code r} omitted when null; a null class is written empty).
         */
        static void node(StringBuilder out, int i, int p, String c, CharSequence t, CharSequence d, String r,
                int[] b, String f) {
            out.append("{\"i\":").append(i).append(",\"p\":").append(p).append(",\"c\":");
            quote(out, c);
            if (t != null) {
                out.append(",\"t\":");
                quote(out, t);
            }
            if (d != null) {
                out.append(",\"d\":");
                quote(out, d);
            }
            if (r != null) {
                out.append(",\"r\":");
                quote(out, r);
            }
            out.append(",\"b\":[");
            for (int k = 0; k < 4; k++) {
                if (k > 0) {
                    out.append(',');
                }
                out.append(b != null && b.length > k ? b[k] : 0);
            }
            out.append("],\"f\":");
            quote(out, f);
            out.append('}');
        }
    }
}
