package dev.lantern.helper;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.AbstractExecutorService;
import java.util.concurrent.Callable;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Delayed;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Host-JVM tests for {@link UiTree}: a fake {@link UiTree.Source}, a manual clock and an executor
 * whose scheduled tasks run only when the test advances the clock. Android classes must never be
 * loaded here.
 */
public final class UiTreeTest {
    static final String SECRET = "zq7-agent-secret-5813";

    // ---------------------------------------------------------------------------------------------
    // Fakes

    /** One element; children are fetched through {@link #child} so the fake can count and hook. */
    static final class FakeNode implements UiTree.Node {
        final FakeSource src;
        String cls;
        CharSequence text;
        CharSequence desc;
        String res;
        int[] b = {0, 0, 0, 0};
        String flags = "";
        final List<FakeNode> kids = new ArrayList<>();
        /** Only for a long chain: the next node, created on demand (100000 nodes held at once is fine too). */
        FakeNode next;

        FakeNode(FakeSource src, String cls) {
            this.src = src;
            this.cls = cls;
        }

        FakeNode add(FakeNode k) {
            kids.add(k);
            return this;
        }

        @Override
        public String cls() {
            return cls;
        }

        @Override
        public CharSequence text() {
            if (flags.indexOf('p') >= 0) {
                src.passwordTextReads.incrementAndGet();
            }
            return text;
        }

        @Override
        public CharSequence desc() {
            return desc;
        }

        @Override
        public String res() {
            return res;
        }

        @Override
        public int[] bounds() {
            return b.clone();
        }

        @Override
        public String flags() {
            return flags;
        }

        @Override
        public int childCount() {
            return next != null ? 1 : kids.size();
        }

        @Override
        public UiTree.Node child(int i) {
            src.childHook(i);
            FakeNode k = next != null ? next : kids.get(i);
            src.fetched.incrementAndGet();
            return k;
        }

        @Override
        public void recycle() {
            src.recycled.incrementAndGet();
        }
    }

    static final class FakeWin implements UiTree.Win {
        final FakeSource src;
        final FakeNode root;

        FakeWin(FakeSource src, FakeNode root) {
            this.src = src;
            this.root = root;
        }

        @Override
        public UiTree.Node root() {
            if (root != null) {
                src.fetched.incrementAndGet();
            }
            return root;
        }
    }

    static final class FakeSource implements UiTree.Source {
        final List<Integer> connects = Collections.synchronizedList(new ArrayList<>());
        final List<Integer> windowCalls = Collections.synchronizedList(new ArrayList<>());
        final AtomicInteger disconnects = new AtomicInteger();
        final AtomicInteger fetched = new AtomicInteger();
        final AtomicInteger recycled = new AtomicInteger();
        final AtomicInteger passwordTextReads = new AtomicInteger();
        final Map<Integer, List<UiTree.Win>> displays = new HashMap<>();
        /** Thrown by the next connects (then cleared when {@link #connectFailOnce}). */
        volatile Exception connectFailure;
        volatile boolean connectFailOnce = true;
        /** The first windows() call waits on this (null: no wait). */
        volatile CountDownLatch blockWindows;
        final CountDownLatch inWindows = new CountDownLatch(1);
        /** The first this-many windows() calls (counted over the source's life) answer empty. */
        volatile int emptyWindowCalls;
        /** The windows() call with this 1-based number throws (0: none). */
        volatile int windowsThrowAtCall;
        /** Called before every child(i) fetch. */
        volatile java.util.function.IntConsumer onChild = i -> { };
        volatile boolean connected;

        @Override
        public void connect(int flags) throws Exception {
            connects.add(flags);
            Exception e = connectFailure;
            if (e != null) {
                if (connectFailOnce) {
                    connectFailure = null;
                }
                if (e instanceof UiTree.InUseException) {
                    // The platform starts the half-made UiAutomation's own looper thread before the
                    // system refuses it ("already registered").
                    refusedThreadsStarted.incrementAndGet();
                    refusedThreadsLive.incrementAndGet();
                }
                throw e;
            }
            connected = true;
        }

        /** Looper threads of refused (in-use) connections: started, and still running. */
        final AtomicInteger refusedThreadsStarted = new AtomicInteger();
        final AtomicInteger refusedThreadsLive = new AtomicInteger();
        final AtomicInteger stopRefusedCalls = new AtomicInteger();
        /** Thrown by stopRefused() (after counting it, nothing stopped), when set. */
        volatile RuntimeException stopRefusedFailure;

        @Override
        public void stopRefused() {
            stopRefusedCalls.incrementAndGet();
            RuntimeException e = stopRefusedFailure;
            if (e != null) {
                throw e;
            }
            refusedThreadsLive.set(0);
        }

        @Override
        public List<UiTree.Win> windows(int display) throws Exception {
            windowCalls.add(display);
            inWindows.countDown();
            CountDownLatch b = blockWindows;
            if (b != null) {
                blockWindows = null;
                check(b.await(10, TimeUnit.SECONDS), "test never released the blocked read");
            }
            if (!connected) {
                throw new IllegalStateException("not connected");
            }
            int n = windowCalls.size();
            if (n == windowsThrowAtCall) {
                throw new IllegalStateException("windows() failed");
            }
            if (n <= emptyWindowCalls) {
                return Collections.emptyList(); // the new connection's window list not populated yet
            }
            List<UiTree.Win> ws = displays.get(display);
            return ws == null ? Collections.emptyList() : ws;
        }

        /** Thrown by disconnect() (after counting it), when set. */
        volatile RuntimeException disconnectFailure;

        /** What disconnect() answers: whether a registration was really removed. */
        volatile boolean disconnectRemoves = true;

        @Override
        public boolean disconnect() {
            disconnects.incrementAndGet();
            connected = false;
            RuntimeException e = disconnectFailure;
            if (e != null) {
                throw e;
            }
            return disconnectRemoves;
        }

        void childHook(int i) {
            onChild.accept(i);
        }

        void put(int display, FakeNode... roots) {
            List<UiTree.Win> ws = new ArrayList<>();
            for (FakeNode r : roots) {
                ws.add(new FakeWin(this, r));
            }
            displays.put(display, ws);
        }
    }

    /**
     * {@code execute} runs on one real worker thread (so a read can block while the test goes on);
     * {@code schedule} only records the task, which {@link #advanceTo} hands to the worker once the
     * manual clock reaches it.
     */
    static final class FakeExec extends AbstractExecutorService implements ScheduledExecutorService {
        final AtomicLong clock;
        final LinkedBlockingQueue<Runnable> queue = new LinkedBlockingQueue<>();
        final AtomicInteger outstanding = new AtomicInteger();
        final List<Sched> scheduled = Collections.synchronizedList(new ArrayList<>());
        final Thread worker;
        volatile boolean shutdown;

        FakeExec(AtomicLong clock) {
            this(clock, 0);
        }

        FakeExec(AtomicLong clock, long stack) {
            this.clock = clock;
            worker = new Thread(null, () -> {
                while (true) {
                    Runnable r;
                    try {
                        r = queue.take();
                    } catch (InterruptedException e) {
                        return;
                    }
                    try {
                        r.run();
                    } catch (Throwable t) {
                        System.out.println("fake exec task threw: " + t);
                    } finally {
                        outstanding.decrementAndGet();
                    }
                }
            }, "lantern-ui-test", stack);
            worker.setDaemon(true);
            worker.start();
        }

        final class Sched implements ScheduledFuture<Object> {
            final Runnable r;
            final long due;
            volatile boolean cancelled;
            volatile boolean done;

            Sched(Runnable r, long due) {
                this.r = r;
                this.due = due;
            }

            @Override
            public long getDelay(TimeUnit unit) {
                return unit.convert(due - clock.get(), TimeUnit.MILLISECONDS);
            }

            @Override
            public int compareTo(Delayed o) {
                return Long.compare(getDelay(TimeUnit.MILLISECONDS), o.getDelay(TimeUnit.MILLISECONDS));
            }

            @Override
            public boolean cancel(boolean interrupt) {
                if (done) {
                    return false;
                }
                cancelled = true;
                return true;
            }

            @Override
            public boolean isCancelled() {
                return cancelled;
            }

            @Override
            public boolean isDone() {
                return done || cancelled;
            }

            @Override
            public Object get() {
                throw new UnsupportedOperationException();
            }

            @Override
            public Object get(long t, TimeUnit u) {
                throw new UnsupportedOperationException();
            }
        }

        /** Scheduled tasks neither run nor cancelled. */
        int pendingScheduled() {
            synchronized (scheduled) {
                int n = 0;
                for (Sched s : scheduled) {
                    if (!s.cancelled && !s.done) {
                        n++;
                    }
                }
                return n;
            }
        }

        /** Moves the clock to {@code ms}, runs every task due by then, and waits until the worker is idle. */
        void advanceTo(long ms) throws InterruptedException {
            clock.set(ms);
            List<Sched> due = new ArrayList<>();
            synchronized (scheduled) {
                for (Sched s : scheduled) {
                    if (!s.cancelled && !s.done && s.due <= ms) {
                        due.add(s);
                    }
                }
            }
            due.sort((a, b) -> Long.compare(a.due, b.due));
            for (Sched s : due) {
                s.done = true;
                execute(() -> {
                    if (!s.cancelled) {
                        s.r.run();
                    }
                });
            }
            idle();
        }

        void idle() throws InterruptedException {
            long end = System.currentTimeMillis() + 10_000;
            while (outstanding.get() != 0) {
                if (System.currentTimeMillis() > end) {
                    throw new AssertionError("executor still busy");
                }
                Thread.sleep(2);
            }
        }

        @Override
        public void execute(Runnable r) {
            if (shutdown) {
                throw new java.util.concurrent.RejectedExecutionException("shut down");
            }
            outstanding.incrementAndGet();
            queue.add(r);
        }

        @Override
        public ScheduledFuture<?> schedule(Runnable r, long delay, TimeUnit unit) {
            Sched s = new Sched(r, clock.get() + unit.toMillis(delay));
            scheduled.add(s);
            return s;
        }

        @Override
        public <V> ScheduledFuture<V> schedule(Callable<V> c, long delay, TimeUnit unit) {
            throw new UnsupportedOperationException();
        }

        @Override
        public ScheduledFuture<?> scheduleAtFixedRate(Runnable r, long a, long b, TimeUnit u) {
            throw new UnsupportedOperationException();
        }

        @Override
        public ScheduledFuture<?> scheduleWithFixedDelay(Runnable r, long a, long b, TimeUnit u) {
            throw new UnsupportedOperationException();
        }

        @Override
        public void shutdown() {
            shutdown = true;
        }

        @Override
        public List<Runnable> shutdownNow() {
            shutdown = true;
            return new ArrayList<>();
        }

        @Override
        public boolean isShutdown() {
            return shutdown;
        }

        @Override
        public boolean isTerminated() {
            return shutdown && outstanding.get() == 0;
        }

        @Override
        public boolean awaitTermination(long t, TimeUnit u) {
            return isTerminated();
        }

        @Override
        public <T> List<java.util.concurrent.Future<T>> invokeAll(Collection<? extends Callable<T>> tasks) {
            throw new UnsupportedOperationException();
        }
    }

    /** One UiTree with its fakes. */
    static final class Rig {
        final AtomicLong clock = new AtomicLong();
        final FakeSource src = new FakeSource();
        final FakeExec exec;
        final List<Msg> sent = Collections.synchronizedList(new ArrayList<>());
        final List<String> logs = Collections.synchronizedList(new ArrayList<>());
        /** Every sleep UiTree asked its clock for, in ms; each one moves the manual clock on. */
        final List<Long> sleeps = Collections.synchronizedList(new ArrayList<>());
        /** Run (on the read's thread) after each sleep, with the sleep's 1-based number. */
        volatile java.util.function.IntConsumer onSleep = i -> { };
        final UiTree tree;

        Rig() {
            this(0);
        }

        Rig(long stack) {
            exec = new FakeExec(clock, stack);
            UiTree.Clock c = new UiTree.Clock() {
                @Override
                public long now() {
                    return clock.get();
                }

                // No @Override: the seam's sleep is what this fix adds.
                public void sleep(long ms) {
                    sleeps.add(ms);
                    clock.addAndGet(ms);
                    onSleep.accept(sleeps.size());
                }
            };
            tree = new UiTree(src, sent::add, c, exec, logs::add);
        }

        /** Requests a read of {@code display} as win 3 (720x1440) and waits for the worker to finish. */
        Msg read(long id, int display) throws Exception {
            int before = sent.size();
            tree.request(id, 3, display, 720, 1440);
            exec.idle();
            eq(before + 1, sent.size(), "one reply");
            return sent.get(before);
        }

        String allText() {
            StringBuilder b = new StringBuilder();
            synchronized (sent) {
                for (Msg m : sent) {
                    for (Map.Entry<String, Object> e : m.fields().entrySet()) {
                        b.append(e.getKey()).append('=').append(e.getValue()).append('\n');
                    }
                }
            }
            synchronized (logs) {
                for (String l : logs) {
                    b.append(l).append('\n');
                }
            }
            return b.toString();
        }
    }

    static FakeNode node(FakeSource s, String cls, String flags, int l, int t, int r, int b) {
        FakeNode n = new FakeNode(s, cls);
        n.flags = flags;
        n.b = new int[] {l, t, r, b};
        return n;
    }

    /** Root FrameLayout with one TextView "Lantern test", as in the brief. */
    static FakeNode twoNodes(FakeSource s) {
        FakeNode root = node(s, "android.widget.FrameLayout", "n", 0, 0, 720, 1440);
        FakeNode tv = node(s, "android.widget.TextView", "cn", 24, 96, 696, 160);
        tv.text = "Lantern test";
        return root.add(tv);
    }

    static final String TWO_NODES_JSON = "[{\"i\":0,\"p\":-1,\"c\":\"android.widget.FrameLayout\",\"b\":[0,0,720,1440],\"f\":\"n\"},"
        + "{\"i\":1,\"p\":0,\"c\":\"android.widget.TextView\",\"t\":\"Lantern test\",\"b\":[24,96,696,160],\"f\":\"cn\"}]";

    static FakeNode flat(FakeSource s, int n) {
        FakeNode root = node(s, "android.widget.FrameLayout", "n", 0, 0, 720, 1440);
        for (int i = 1; i < n; i++) {
            root.add(node(s, "android.widget.TextView", "n", 0, i, 720, i + 1));
        }
        return root;
    }

    static int nodeCount(String json) {
        int n = 0;
        for (int i = json.indexOf("{\"i\":"); i >= 0; i = json.indexOf("{\"i\":", i + 1)) {
            n++;
        }
        return n;
    }

    // ---------------------------------------------------------------------------------------------
    // Cases

    static void first_request_attaches_and_replies() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        Msg m = r.read(41, 5);
        eq("ui_tree_result", m.t, "t");
        eq(41L, m.num("id"), "id");
        eq(3L, m.num("win"), "win");
        eq(720L, m.num("w"), "w");
        eq(1440L, m.num("h"), "h");
        eq(TWO_NODES_JSON, m.str("nodes"), "nodes");
        check(!m.fields().containsKey("truncated"), "not truncated");
        check(!m.fields().containsKey("code") && !m.fields().containsKey("error"), "no error");
        eq(Collections.singletonList(1), new ArrayList<>(r.src.connects), "connect(1) once");
        eq(r.src.fetched.get(), r.src.recycled.get(), "every node recycled");
        check(r.logs.contains("ui: attached"), "attached logged: " + r.logs);
    }

    static void connects_with_flag_1_only() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.read(1, 5);
        r.exec.advanceTo(5_000); // idle detach
        r.read(2, 5);
        r.exec.advanceTo(10_000);
        r.read(3, 5);
        eq(UiTree.CONNECT_FLAGS, 1, "CONNECT_FLAGS");
        eq(3, r.src.connects.size(), "three connects");
        for (int f : r.src.connects) {
            eq(1, f, "connect flags");
        }
    }

    static void tree_reads_only_the_windows_display() throws Exception {
        Rig r = new Rig();
        FakeNode secret = node(r.src, "android.widget.TextView", "n", 0, 0, 10, 10);
        secret.text = SECRET;
        r.src.put(0, secret);
        r.src.put(7, twoNodes(r.src));
        r.src.put(9, twoNodes(r.src));
        r.read(1, 7);
        r.read(2, 9);
        eq(java.util.Arrays.asList(7, 9), new ArrayList<>(r.src.windowCalls), "windows(d) calls");
        check(!r.allText().contains(SECRET) && !r.allText().contains("5813"), "display 0's text never in a reply or log");
    }

    static void detaches_two_seconds_after_the_last_read() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.read(1, 5);
        r.exec.advanceTo(1_500);
        eq(0, r.src.disconnects.get(), "no detach before the second read");
        r.read(2, 5);
        eq(1, r.src.connects.size(), "still attached for the second read");
        r.exec.advanceTo(3_400);
        eq(0, r.src.disconnects.get(), "no detach at 3.4 s");
        r.exec.advanceTo(3_500);
        eq(1, r.src.disconnects.get(), "one detach at 3.5 s");
        check(r.logs.contains("ui: detached"), "detached logged");
        r.read(3, 5);
        eq(2, r.src.connects.size(), "the next request connects again");
    }

    static void close_detaches_at_once() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.read(1, 5);
        eq(0, r.src.disconnects.get(), "attached");
        r.tree.close();
        eq(1, r.src.disconnects.get(), "detached by close, no clock advance");
        r.exec.advanceTo(10_000);
        eq(1, r.src.disconnects.get(), "the idle detach does not detach twice");
        int before = r.sent.size();
        r.tree.request(9, 3, 5, 720, 1440);
        eq(before + 1, r.sent.size(), "answered at once after close");
        eq("session_ended", r.sent.get(before).str("code"), "code");
        eq(1, r.src.connects.size(), "no connect after close");
    }

    static void close_answers_waiting_requests() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        CountDownLatch release = new CountDownLatch(1);
        r.src.blockWindows = release;
        r.tree.request(1, 3, 5, 720, 1440);
        check(r.src.inWindows.await(5, TimeUnit.SECONDS), "read started");
        r.tree.request(2, 3, 5, 720, 1440);
        r.tree.request(3, 3, 5, 720, 1440);
        r.tree.close();
        List<Msg> ended = new ArrayList<>();
        synchronized (r.sent) {
            ended.addAll(r.sent);
        }
        eq(2, ended.size(), "both waiting requests answered by close");
        for (int i = 0; i < 2; i++) {
            eq((long) (i + 2), ended.get(i).num("id"), "id");
            eq("session_ended", ended.get(i).str("code"), "code");
        }
        release.countDown();
        r.exec.idle();
        eq(1, r.src.disconnects.get(), "one disconnect");
        eq(1, r.src.windowCalls.size(), "the waiting ones were never read");
        r.exec.advanceTo(10_000);
        eq(1, r.src.disconnects.get(), "still one disconnect");
    }

    static void in_use_by_another_tool_is_reported_and_not_retried() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.connectFailure = new UiTree.InUseException();
        Msg m = r.read(1, 5);
        eq("ui_in_use", m.str("code"), "code");
        eq("UI automation is in use by another tool", m.str("error"), "error");
        check(!m.fields().containsKey("nodes"), "no nodes");
        eq(1, r.src.connects.size(), "exactly one connect");
        eq(0, r.exec.pendingScheduled(), "nothing scheduled");
        r.exec.advanceTo(30_000);
        eq(1, r.src.connects.size(), "no retry later either");
        eq(0, r.src.disconnects.get(), "nothing to disconnect");
        check(r.logs.contains("ui: in use by another tool"), "logged: " + r.logs);
        Msg next = r.read(2, 5);
        eq(2, r.src.connects.size(), "the next request connects once more");
        eq(TWO_NODES_JSON, next.str("nodes"), "and reads");
    }

    static void connect_failure_is_unavailable_by_class() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.connectFailure = new IllegalArgumentException(SECRET);
        Msg m = r.read(1, 5);
        eq("ui_unavailable", m.str("code"), "code");
        eq("UI automation unavailable (java.lang.IllegalArgumentException)", m.str("error"), "error");
        eq(1, r.src.connects.size(), "one connect");
        eq(0, r.exec.pendingScheduled(), "no retry scheduled");
        check(!r.allText().contains("5813"), "no message in a reply or log");
    }

    /** I1: a connect that fails other than in-use may have registered half-way: disconnect once, no retry. */
    static void failed_connect_disconnects_and_is_not_retried() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.connectFailure = new IllegalStateException(SECRET);
        Msg m = r.read(1, 5);
        eq("ui_unavailable", m.str("code"), "code");
        eq("UI automation unavailable (java.lang.IllegalStateException)", m.str("error"), "class only");
        eq(1, r.src.connects.size(), "one connect");
        eq(1, r.src.disconnects.get(), "one disconnect after the failed connect");
        eq(0, r.exec.pendingScheduled(), "no retry scheduled");
        r.exec.advanceTo(30_000);
        eq(1, r.src.connects.size(), "no retry later either");
        eq(1, r.src.disconnects.get(), "no second disconnect");
        check(!r.allText().contains("5813"), "no message in a reply or log");
        Msg next = r.read(2, 5);
        eq(2, r.src.connects.size(), "the next request connects once more");
        eq(TWO_NODES_JSON, next.str("nodes"), "and reads");
        // In use: nothing of ours was registered, so no disconnect.
        Rig u = new Rig();
        u.src.put(5, twoNodes(u.src));
        u.src.connectFailure = new UiTree.InUseException();
        eq("ui_in_use", u.read(1, 5).str("code"), "in use");
        eq(0, u.src.disconnects.get(), "in use: no disconnect");
    }

    static void disconnect_throwing_after_failed_connect_is_contained() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.connectFailure = new IllegalStateException(SECRET);
        r.src.disconnectFailure = new IllegalStateException("Cannot call disconnect() while connecting " + SECRET);
        Msg m = r.read(1, 5);
        eq("ui_unavailable", m.str("code"), "code");
        eq("UI automation unavailable (java.lang.IllegalStateException)", m.str("error"), "the connect's class");
        eq(1, r.src.disconnects.get(), "one disconnect attempt");
        eq(0, r.exec.pendingScheduled(), "no retry scheduled");
        check(r.logs.contains("ui: disconnect failed (java.lang.IllegalStateException)"), "class logged: " + r.logs);
        check(!r.allText().contains("5813") && !r.allText().contains("while connecting"), "no message anywhere");
        check(!r.logs.contains("ui: detached"), "not unregistered, so no detach logged: " + r.logs);
        r.src.disconnectFailure = null;
        r.read(2, 5);
        eq(2, r.src.connects.size(), "the next request connects once more");
    }

    /** M3: after every in-use refusal the half-made connection's own looper thread is stopped. */
    static void in_use_stops_the_refused_connections_thread() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.connectFailure = new UiTree.InUseException();
        r.src.connectFailOnce = false;
        for (int i = 0; i < 5; i++) {
            r.exec.advanceTo(i * 1500L); // past the cool-down each time, so every read connects
            eq("ui_in_use", r.read(i + 1, 5).str("code"), "in use");
        }
        eq(5, r.src.connects.size(), "five connects");
        eq(5, r.src.refusedThreadsStarted.get(), "five refused connections made a thread");
        eq(0, r.src.refusedThreadsLive.get(), "none left running");
        eq(5, r.src.stopRefusedCalls.get(), "stopped once per refusal");
        eq(0, r.src.disconnects.get(), "still nothing to disconnect");
        check(!r.logs.contains("ui: detached"), "no detach logged: " + r.logs);
        // Best effort: a failed stop is logged by class only and the answer is unchanged.
        Rig f = new Rig();
        f.src.put(5, twoNodes(f.src));
        f.src.connectFailure = new UiTree.InUseException();
        f.src.stopRefusedFailure = new IllegalStateException(SECRET);
        Msg m = f.read(1, 5);
        eq("ui_in_use", m.str("code"), "in use");
        eq("UI automation is in use by another tool", m.str("error"), "error");
        check(f.logs.contains("ui: stopping the refused connection's thread failed (java.lang.IllegalStateException)"),
            "class logged: " + f.logs);
        check(!f.allText().contains("5813"), "no message in a reply or log");
        f.exec.advanceTo(1000);
        eq(TWO_NODES_JSON, f.read(2, 5).str("nodes"), "the next read after 1 s reads");
    }

    /** For 1 s after an in-use answer, reads answer ui_in_use without connecting; then one connect. */
    static void in_use_cool_down_answers_without_connecting() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.connectFailure = new UiTree.InUseException(); // once
        r.exec.advanceTo(10_000);
        eq("ui_in_use", r.read(1, 5).str("code"), "refused");
        eq(1, r.src.connects.size(), "one connect");
        r.exec.advanceTo(10_500);
        Msg m = r.read(2, 5);
        eq("ui_in_use", m.str("code"), "within 1 s: in use");
        eq("UI automation is in use by another tool", m.str("error"), "error");
        check(!m.fields().containsKey("nodes"), "no nodes");
        r.exec.advanceTo(10_999);
        eq("ui_in_use", r.read(3, 5).str("code"), "still within 1 s (not extended by the cool-down answers)");
        eq(1, r.src.connects.size(), "no connect during the cool-down");
        eq(1, r.src.stopRefusedCalls.get(), "nothing new to stop");
        eq(0, r.exec.pendingScheduled(), "nothing scheduled");
        check(r.logs.contains("ui: in use by another tool (refused less than 1000 ms ago, not connecting)"),
            "logged: " + r.logs);
        r.exec.advanceTo(11_000);
        Msg ok = r.read(4, 5);
        eq(2, r.src.connects.size(), "after 1 s it connects once");
        eq(TWO_NODES_JSON, ok.str("nodes"), "and reads");
        eq(UiTree.IN_USE_COOL_DOWN_MS, 1000L, "IN_USE_COOL_DOWN_MS");
    }

    /** W2-N1: after a failed connect, "ui: detached" only when a registration was really removed. */
    static void detached_logged_only_when_a_failed_connect_was_unregistered() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.connectFailure = new IllegalStateException(SECRET);
        r.src.disconnectRemoves = false; // still CONNECTING: nothing was registered
        eq("ui_unavailable", r.read(1, 5).str("code"), "code");
        eq(1, r.src.disconnects.get(), "one disconnect attempt");
        check(!r.logs.contains("ui: detached"), "nothing attached, nothing detached: " + r.logs);
        Rig t = new Rig();
        t.src.put(5, twoNodes(t.src));
        t.src.connectFailure = new IllegalStateException(SECRET); // a bind timeout: registered, then removed
        eq("ui_unavailable", t.read(1, 5).str("code"), "code");
        check(t.logs.contains("ui: detached"), "the removed registration is logged: " + t.logs);
        // An attached connection is always logged detached.
        Rig a = new Rig();
        a.src.put(5, twoNodes(a.src));
        a.read(1, 5);
        a.src.disconnectRemoves = false;
        a.exec.advanceTo(5_000);
        a.exec.idle();
        eq(1, a.src.disconnects.get(), "idle detach");
        check(a.logs.contains("ui: detached"), "attached then detached: " + a.logs);
    }

    static void busy_past_the_queue() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        CountDownLatch release = new CountDownLatch(1);
        r.src.blockWindows = release;
        r.tree.request(1, 3, 5, 720, 1440);
        check(r.src.inWindows.await(5, TimeUnit.SECONDS), "read started");
        for (int i = 2; i <= 1 + UiTree.QUEUE; i++) {
            r.tree.request(i, 3, 5, 720, 1440);
        }
        eq(0, r.sent.size(), "four waiting, none answered yet");
        r.tree.request(6, 3, 5, 720, 1440);
        eq(1, r.sent.size(), "the sixth answered at once");
        eq(6L, r.sent.get(0).num("id"), "id");
        eq("busy", r.sent.get(0).str("code"), "code");
        release.countDown();
        r.exec.idle();
        eq(6, r.sent.size(), "every request answered once");
        for (int i = 1; i < 6; i++) {
            eq(TWO_NODES_JSON, r.sent.get(i).str("nodes"), "read " + i);
        }
        eq(4, UiTree.QUEUE, "QUEUE");
    }

    static void walk_caps_nodes_text_and_size() throws Exception {
        // 2500 nodes -> 2000 and truncated.
        Rig r = new Rig();
        r.src.put(5, flat(r.src, 2500));
        Msg m = r.read(1, 5);
        eq(2000, nodeCount(m.str("nodes")), "nodes");
        eq(Boolean.TRUE, m.fields().get("truncated"), "truncated");
        eq(r.src.fetched.get(), r.src.recycled.get(), "every fetched node recycled");
        // Exactly 2000 nodes is not truncated.
        Rig exact = new Rig();
        exact.src.put(5, flat(exact.src, 2000));
        Msg e = exact.read(1, 5);
        eq(2000, nodeCount(e.str("nodes")), "2000 nodes");
        check(!e.fields().containsKey("truncated"), "2000 is not truncated");
        // Text cut to <= 1024 UTF-8 bytes on a code point boundary.
        Rig t = new Rig();
        FakeNode root = node(t.src, "android.widget.TextView", "n", 0, 0, 1, 1);
        StringBuilder e2 = new StringBuilder();
        for (int i = 0; i < 1500; i++) {
            e2.append('\u00e9'); // 2 bytes each: 3000 bytes
        }
        root.text = e2.toString();
        StringBuilder ck = new StringBuilder();
        for (int i = 0; i < 1000; i++) {
            ck.append('\u2713'); // 3 bytes each
        }
        root.desc = ck.toString();
        t.src.put(5, root);
        String json = t.read(1, 5).str("nodes");
        String tt = between(json, "\"t\":\"", "\"");
        String dd = between(json, "\"d\":\"", "\"");
        eq(512, tt.length(), "512 x U+00E9 = 1024 bytes");
        eq(341, dd.length(), "341 x U+2713 = 1023 bytes (the 342nd would pass 1024)");
        check(tt.getBytes(StandardCharsets.UTF_8).length <= 1024, "t <= 1024 bytes");
        check(dd.getBytes(StandardCharsets.UTF_8).length <= 1024, "d <= 1024 bytes");
        // A pair is never split: 1023 ASCII bytes then a 4-byte character.
        Rig sp = new Rig();
        FakeNode pn = node(sp.src, "x", "n", 0, 0, 1, 1);
        StringBuilder a = new StringBuilder();
        for (int i = 0; i < 1022; i++) {
            a.append('a');
        }
        pn.text = a.append("\uD83D\uDE00\uD83D\uDE00").toString();
        sp.src.put(5, pn);
        String spt = between(sp.read(1, 5).str("nodes"), "\"t\":\"", "\"");
        eq(1022, spt.length(), "the emoji that would pass 1024 bytes is dropped whole");
        // 2000 nodes of 1 KiB text + 1 KiB desc of '"' (each written \", ~4 KiB of JSON) stop
        // before 3 MiB, truncated.
        Rig big = new Rig();
        StringBuilder q = new StringBuilder();
        for (int i = 0; i < 1024; i++) {
            q.append('"');
        }
        FakeNode broot = flat(big.src, 2000);
        broot.text = q.toString();
        broot.desc = q.toString();
        for (FakeNode k : broot.kids) {
            k.text = q.toString();
            k.desc = q.toString();
        }
        big.src.put(5, broot);
        Msg bm = big.read(1, 5);
        int bytes = bm.str("nodes").getBytes(StandardCharsets.UTF_8).length;
        check(bytes <= UiTree.MAX_UI_TREE, "under 3 MiB: " + bytes);
        check(bytes > UiTree.MAX_UI_TREE - 8 * 1024, "stopped near the cap: " + bytes);
        int n = nodeCount(bm.str("nodes"));
        check(n > 700 && n < 800, "about 760 nodes: " + n);
        eq(Boolean.TRUE, bm.fields().get("truncated"), "truncated");
        check(bm.str("nodes").endsWith("}]"), "still a closed list");
        eq(big.src.fetched.get(), big.src.recycled.get(), "every fetched node recycled");
        eq(3 << 20, UiTree.MAX_UI_TREE, "MAX_UI_TREE");
        eq(2000, UiTree.MAX_UI_NODES, "MAX_UI_NODES");
        eq(1024, UiTree.MAX_UI_TEXT, "MAX_UI_TEXT");
    }

    /** M1: the 3 MiB cap counts UTF-8 bytes, not chars (CJK: 3 bytes per char). */
    static void size_cap_counts_utf8_bytes() throws Exception {
        Rig r = new Rig();
        StringBuilder cjk = new StringBuilder();
        for (int i = 0; i < 341; i++) {
            cjk.append('\u6f22'); // 3 bytes: 341 chars = 1023 bytes
        }
        FakeNode root = flat(r.src, 2000);
        root.text = cjk.toString();
        root.desc = cjk.toString();
        for (FakeNode k : root.kids) {
            k.text = cjk.toString();
            k.desc = cjk.toString();
        }
        r.src.put(5, root);
        Msg m = r.read(1, 5);
        String json = m.str("nodes");
        int bytes = json.getBytes(StandardCharsets.UTF_8).length;
        check(bytes <= UiTree.MAX_UI_TREE, "at most 3 MiB of UTF-8: " + bytes);
        check(bytes > UiTree.MAX_UI_TREE - 8 * 1024, "stopped near the cap: " + bytes);
        check(json.length() < UiTree.MAX_UI_TREE / 2, "far fewer chars than bytes: " + json.length());
        eq(Boolean.TRUE, m.fields().get("truncated"), "truncated");
        int n = nodeCount(json);
        check(n > 1300 && n < 1600, "about 1450 nodes: " + n);
        check(json.endsWith("}]"), "still a closed list");
        eq(r.src.fetched.get(), r.src.recycled.get(), "every fetched node recycled");
    }

    /** A naive recursive walk (the control for the 64 KiB stack): visit, then recurse into child 0. */
    static int recursiveWalk(UiTree.Node n, int id, int depth) {
        StringBuilder one = new StringBuilder(128);
        UiTree.Writer.node(one, id, id - 1, n.cls(), n.text(), n.desc(), n.res(), n.bounds(), n.flags());
        if (depth >= UiTree.MAX_UI_NODES - 1 || n.childCount() == 0) {
            return one.length();
        }
        UiTree.Node c = n.child(0);
        return one.length() + (c == null ? 0 : recursiveWalk(c, id + 1, depth + 1));
    }

    static String between(String s, String start, String end) {
        int a = s.indexOf(start);
        check(a >= 0, "missing " + start);
        a += start.length();
        return s.substring(a, s.indexOf(end, a));
    }

    static void deep_tree_is_walked_without_recursion() throws Exception {
        Rig r = new Rig(64 * 1024);
        FakeNode root = node(r.src, "android.widget.FrameLayout", "n", 0, 0, 1, 1);
        FakeNode cur = root;
        for (int i = 1; i < 100_000; i++) {
            FakeNode k = node(r.src, "android.view.View", "n", 0, 0, 1, 1);
            cur.next = k;
            cur = k;
        }
        r.src.put(5, root);
        Msg m = r.read(1, 5);
        check(!m.fields().containsKey("code"), "read, no error: " + m);
        String json = m.str("nodes");
        eq(2000, nodeCount(json), "capped at 2000");
        check(json.contains("{\"i\":1999,\"p\":1998,"), "a chain: each node's parent is the one before");
        eq(Boolean.TRUE, m.fields().get("truncated"), "truncated");
        eq(r.src.fetched.get(), r.src.recycled.get(), "every node recycled");
        // Control (M2): a recursive walk of the same 2000-node chain on the same 64 KiB worker must
        // overflow, or this test proves nothing about recursion on this JVM.
        Throwable[] got = {null};
        r.exec.execute(() -> {
            try {
                recursiveWalk(root, 0, 0);
            } catch (Throwable t) {
                got[0] = t;
            }
        });
        r.exec.idle();
        check(got[0] instanceof StackOverflowError,
            "stack too large for this test to mean anything (the recursive control did not overflow: " + got[0] + ")");
    }

    static void walk_stops_at_its_time_budget() throws Exception {
        Rig r = new Rig();
        r.src.onChild = i -> r.clock.addAndGet(10);
        r.src.put(5, flat(r.src, 1000));
        Msg m = r.read(1, 5);
        int n = nodeCount(m.str("nodes"));
        check(n >= 290 && n <= 310, "about 300 nodes: " + n);
        eq(Boolean.TRUE, m.fields().get("truncated"), "truncated");
        eq(3000L, UiTree.WALK_LIMIT_MS, "WALK_LIMIT_MS");
        eq(r.src.fetched.get(), r.src.recycled.get(), "every node recycled");
    }

    static void throw_during_the_walk_detaches() throws Exception {
        Rig r = new Rig();
        r.src.onChild = i -> {
            if (i == 5) {
                throw new IllegalStateException(SECRET);
            }
        };
        r.src.put(5, flat(r.src, 20));
        Msg m = r.read(1, 5);
        eq("ui_unavailable", m.str("code"), "code");
        eq("UI automation unavailable (java.lang.IllegalStateException)", m.str("error"), "class only");
        check(!m.fields().containsKey("nodes"), "no nodes");
        eq(1, r.src.disconnects.get(), "one disconnect");
        eq(0, r.exec.pendingScheduled(), "no retry, no idle detach left");
        eq(r.src.fetched.get(), r.src.recycled.get(), "every fetched node recycled");
        check(!r.allText().contains("5813"), "no message in a reply or log");
        r.src.onChild = i -> { };
        Msg next = r.read(2, 5);
        eq(2, r.src.connects.size(), "the next request connects afresh");
        eq(20, nodeCount(next.str("nodes")), "and reads");
        // A throw from windows() itself does the same.
        Rig w = new Rig();
        w.src.put(5, twoNodes(w.src));
        w.read(1, 5);
        w.src.connected = false; // the system dropped the connection: windows() throws
        Msg wm = w.read(2, 5);
        eq("ui_unavailable", wm.str("code"), "windows() throw");
        eq("UI automation unavailable (java.lang.IllegalStateException)", wm.str("error"), "class only");
        eq(1, w.src.disconnects.get(), "disconnected");
        w.read(3, 5);
        eq(2, w.src.connects.size(), "connects afresh");
    }

    static void stale_waiting_read_is_not_read() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        CountDownLatch release = new CountDownLatch(1);
        r.src.blockWindows = release;
        r.tree.request(1, 3, 5, 720, 1440);
        check(r.src.inWindows.await(5, TimeUnit.SECONDS), "read started");
        r.tree.request(2, 3, 5, 720, 1440);
        r.clock.set(11_000); // the first read is blocked for 11 s
        release.countDown();
        r.exec.idle();
        eq(2, r.sent.size(), "both answered");
        eq(TWO_NODES_JSON, r.sent.get(0).str("nodes"), "the blocked one still answers");
        eq(2L, r.sent.get(1).num("id"), "id");
        eq("busy", r.sent.get(1).str("code"), "code");
        eq("waited too long behind other reads", r.sent.get(1).str("error"), "error");
        eq(1, r.src.windowCalls.size(), "windows() called once");
        eq(10_000L, UiTree.STALE_MS, "STALE_MS");
    }

    static void password_text_is_never_read() throws Exception {
        Rig r = new Rig();
        FakeNode root = node(r.src, "android.widget.FrameLayout", "n", 0, 0, 720, 1440);
        FakeNode pw = node(r.src, "android.widget.EditText", "ep", 24, 96, 696, 160);
        pw.text = SECRET;
        root.add(pw);
        r.src.put(5, root);
        String json = r.read(1, 5).str("nodes");
        eq("[{\"i\":0,\"p\":-1,\"c\":\"android.widget.FrameLayout\",\"b\":[0,0,720,1440],\"f\":\"n\"},"
            + "{\"i\":1,\"p\":0,\"c\":\"android.widget.EditText\",\"b\":[24,96,696,160],\"f\":\"ep\"}]", json, "no t, flags kept");
        eq(0, r.src.passwordTextReads.get(), "text() never called on a password node");
        check(!r.allText().contains("5813"), "secret nowhere");
    }

    static void empty_and_secure_windows_say_why() throws Exception {
        Rig r = new Rig();
        Msg none = r.read(1, 5);
        eq("no_content", none.str("code"), "no windows");
        eq("no window on this display yet", none.str("error"), "error");
        r.src.put(6, null, null);
        Msg secure = r.read(2, 6);
        eq("no_content", secure.str("code"), "null roots");
        eq("the window's content cannot be read (a secure window)", secure.str("error"), "error");
        eq(3L, secure.num("win"), "win echoed");
        eq(2L, secure.num("id"), "id echoed");
    }

    /** Acceptance fix 1: a fresh connection's window list fills in a moment after the connect. */
    static void fresh_attach_polls_windows_until_one_appears() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.emptyWindowCalls = 3;
        Msg m = r.read(1, 5);
        eq(TWO_NODES_JSON, m.str("nodes"), "the tree, once the window appeared");
        check(!m.fields().containsKey("code"), "no error: " + m.fields());
        eq(4, r.src.windowCalls.size(), "windows() asked 4 times");
        eq(java.util.Arrays.asList(50L, 50L, 50L), new ArrayList<>(r.sleeps), "slept 50 ms between asks");
        eq(1, r.src.connects.size(), "one connect");
        eq(0, r.src.disconnects.get(), "still attached");
        check(r.logs.contains("ui: windows after 150 ms"), "poll logged by count: " + r.logs);
        // The idle detach counts from the read's end (150 ms), not from its start.
        r.exec.advanceTo(2149);
        eq(0, r.src.disconnects.get(), "no detach 2 s after the read began");
        r.exec.advanceTo(2150);
        eq(1, r.src.disconnects.get(), "detached 2 s after the read ended");
    }

    static void fresh_attach_gives_up_after_the_bound() throws Exception {
        Rig r = new Rig();
        Msg m = r.read(1, 5); // display 5 never gets a window
        eq("no_content", m.str("code"), "code");
        eq("no window on this display yet", m.str("error"), "error");
        eq(2000L, r.clock.get(), "gave up after 2000 ms of fake time, never later");
        long total = 0;
        for (long s : new ArrayList<>(r.sleeps)) {
            check(s > 0 && s <= 50, "each sleep at most the poll interval: " + r.sleeps);
            total += s;
        }
        eq(2000L, total, "slept the bound in all");
        eq(40, r.sleeps.size(), "40 polls");
        eq(41, r.src.windowCalls.size(), "the first ask and 40 polls");
        eq(1, r.src.connects.size(), "one connect");
        check(r.logs.contains("ui: no window after 2000 ms"), "give-up logged by count: " + r.logs);
        r.exec.advanceTo(3999);
        eq(0, r.src.disconnects.get(), "the idle detach counts from the read's end");
        r.exec.advanceTo(4000);
        eq(1, r.src.disconnects.get(), "detached 2 s after the read ended");
    }

    static void attached_read_does_not_poll() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.emptyWindowCalls = 2; // the fresh attach polls twice
        eq(TWO_NODES_JSON, r.read(1, 5).str("nodes"), "first read (fresh attach)");
        eq(2, r.sleeps.size(), "the fresh attach polled");
        r.src.displays.clear(); // the window went away; the connection is still attached
        int calls = r.src.windowCalls.size();
        long at = r.clock.get();
        Msg m = r.read(2, 5);
        eq("no_content", m.str("code"), "answered at once");
        eq(calls + 1, r.src.windowCalls.size(), "one windows() call");
        eq(at, r.clock.get(), "no time passed");
        eq(2, r.sleeps.size(), "no sleep on the attached read");
        eq(1, r.src.connects.size(), "the same connection");
    }

    static void fresh_attach_poll_throw_detaches() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.emptyWindowCalls = 2;
        r.src.windowsThrowAtCall = 3;
        Msg m = r.read(1, 5);
        eq("ui_unavailable", m.str("code"), "code");
        eq("UI automation unavailable (java.lang.IllegalStateException)", m.str("error"), "error");
        eq(1, r.src.disconnects.get(), "disconnected");
        check(r.logs.contains("ui: detached"), "detached logged: " + r.logs);
        r.read(2, 5);
        eq(2, r.src.connects.size(), "the next read connects afresh");
    }

    /** Review M1: session end cuts a running window poll short and detaches at once. */
    static void close_stops_the_window_poll() throws Exception {
        Rig r = new Rig();
        r.src.put(5, twoNodes(r.src));
        r.src.emptyWindowCalls = 1000; // the window never shows on this connection
        r.onSleep = i -> {
            if (i == 2) {
                r.tree.close(); // the session ends during the second sleep
            }
        };
        Msg m = r.read(1, 5);
        eq("session_ended", m.str("code"), "code");
        eq("session ended", m.str("error"), "error");
        eq(2, r.sleeps.size(), "no sleep after close");
        eq(2, r.src.windowCalls.size(), "no windows() after close");
        eq(100L, r.clock.get(), "stopped 100 ms after the connect");
        eq(1, r.src.disconnects.get(), "detached at once, no clock advance");
        check(r.logs.contains("ui: detached"), "detached logged: " + r.logs);
    }

    static void json_writer_escapes() {
        StringBuilder b = new StringBuilder();
        UiTree.Writer.quote(b, "a\"b\\c\nd\u0001e\uD800f\u2713g\uDC00");
        eq("\"a\\\"b\\\\c\\u000ad\\u0001e\uFFFDf\u2713g\uFFFD\"", b.toString(), "escaped");
        StringBuilder pair = new StringBuilder();
        UiTree.Writer.quote(pair, "\uD83D\uDE00/");
        eq("\"\uD83D\uDE00/\"", pair.toString(), "a pair and / raw");
    }

    static void tree_logs_counts_only() throws Exception {
        Rig r = new Rig();
        FakeNode root = node(r.src, "dev.lantern.SecretClass" + SECRET, "n", 0, 0, 720, 1440);
        FakeNode tv = node(r.src, "android.widget.TextView", "cn", 24, 96, 696, 160);
        tv.text = "Lantern test " + SECRET;
        tv.desc = "desc " + SECRET;
        tv.res = "dev.lantern:id/" + SECRET;
        root.add(tv);
        r.src.put(5, root);
        r.read(1, 5);
        boolean counted = false;
        synchronized (r.logs) {
            for (String l : r.logs) {
                check(!l.contains("5813") && !l.contains("Lantern test") && !l.contains("SecretClass")
                    && !l.contains("TextView") && !l.contains("desc "), "a text reached the log: " + l);
                if (l.startsWith("ui: tree win=3 nodes=2 bytes=") && l.contains(" truncated=false ms=")) {
                    counted = true;
                }
            }
        }
        check(counted, "the count line: " + r.logs);
    }

    static String stripComments(String src) {
        String s = src.replaceAll("(?s)/\\*.*?\\*/", "");
        return s.replaceAll("//[^\n]*", "");
    }

    static void source_never_touches_settings() throws Exception {
        for (String f : new String[] {"UiTree.java", "DeviceUiSource.java"}) {
            String src = new String(Files.readAllBytes(Paths.get("android/helper/src/dev/lantern/helper", f)),
                StandardCharsets.UTF_8);
            String code = stripComments(src);
            for (String bad : new String[] {"Settings", "ShellSettings", "settings put", "accessibility_enabled"}) {
                check(!code.contains(bad), f + " contains " + bad);
            }
        }
        check(!stripComments("a /* Settings */ b // accessibility_enabled\nc").contains("Settings"), "strip works");
    }

    // ---------------------------------------------------------------------------------------------

    static void eq(Object want, Object got, String what) {
        if (want == null ? got != null : !want.equals(got)) {
            String w = String.valueOf(want);
            String g = String.valueOf(got);
            throw new AssertionError(what + ": want " + (w.length() > 300 ? w.substring(0, 300) + "..." : w)
                + ", got " + (g.length() > 300 ? g.substring(0, 300) + "..." : g));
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
            {"first_request_attaches_and_replies", (Case) UiTreeTest::first_request_attaches_and_replies},
            {"connects_with_flag_1_only", (Case) UiTreeTest::connects_with_flag_1_only},
            {"tree_reads_only_the_windows_display", (Case) UiTreeTest::tree_reads_only_the_windows_display},
            {"detaches_two_seconds_after_the_last_read", (Case) UiTreeTest::detaches_two_seconds_after_the_last_read},
            {"close_detaches_at_once", (Case) UiTreeTest::close_detaches_at_once},
            {"close_answers_waiting_requests", (Case) UiTreeTest::close_answers_waiting_requests},
            {"in_use_by_another_tool_is_reported_and_not_retried", (Case) UiTreeTest::in_use_by_another_tool_is_reported_and_not_retried},
            {"connect_failure_is_unavailable_by_class", (Case) UiTreeTest::connect_failure_is_unavailable_by_class},
            {"failed_connect_disconnects_and_is_not_retried", (Case) UiTreeTest::failed_connect_disconnects_and_is_not_retried},
            {"disconnect_throwing_after_failed_connect_is_contained", (Case) UiTreeTest::disconnect_throwing_after_failed_connect_is_contained},
            {"in_use_stops_the_refused_connections_thread", (Case) UiTreeTest::in_use_stops_the_refused_connections_thread},
            {"in_use_cool_down_answers_without_connecting", (Case) UiTreeTest::in_use_cool_down_answers_without_connecting},
            {"detached_logged_only_when_a_failed_connect_was_unregistered", (Case) UiTreeTest::detached_logged_only_when_a_failed_connect_was_unregistered},
            {"busy_past_the_queue", (Case) UiTreeTest::busy_past_the_queue},
            {"walk_caps_nodes_text_and_size", (Case) UiTreeTest::walk_caps_nodes_text_and_size},
            {"size_cap_counts_utf8_bytes", (Case) UiTreeTest::size_cap_counts_utf8_bytes},
            {"deep_tree_is_walked_without_recursion", (Case) UiTreeTest::deep_tree_is_walked_without_recursion},
            {"walk_stops_at_its_time_budget", (Case) UiTreeTest::walk_stops_at_its_time_budget},
            {"throw_during_the_walk_detaches", (Case) UiTreeTest::throw_during_the_walk_detaches},
            {"stale_waiting_read_is_not_read", (Case) UiTreeTest::stale_waiting_read_is_not_read},
            {"password_text_is_never_read", (Case) UiTreeTest::password_text_is_never_read},
            {"empty_and_secure_windows_say_why", (Case) UiTreeTest::empty_and_secure_windows_say_why},
            {"fresh_attach_polls_windows_until_one_appears", (Case) UiTreeTest::fresh_attach_polls_windows_until_one_appears},
            {"fresh_attach_gives_up_after_the_bound", (Case) UiTreeTest::fresh_attach_gives_up_after_the_bound},
            {"attached_read_does_not_poll", (Case) UiTreeTest::attached_read_does_not_poll},
            {"fresh_attach_poll_throw_detaches", (Case) UiTreeTest::fresh_attach_poll_throw_detaches},
            {"close_stops_the_window_poll", (Case) UiTreeTest::close_stops_the_window_poll},
            {"json_writer_escapes", (Case) UiTreeTest::json_writer_escapes},
            {"tree_logs_counts_only", (Case) UiTreeTest::tree_logs_counts_only},
            {"source_never_touches_settings", (Case) UiTreeTest::source_never_touches_settings},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   UiTreeTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL UiTreeTest." + c[0] + ": " + t);
            }
        }
        System.out.println("UiTreeTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
