package dev.lantern.helper;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

/** Host-JVM tests for {@link NotifRelay}. Android classes must never be loaded here. */
public final class NotifRelayTest {
    static final String KEY = "0123456789abcdef0123456789abcdef";

    static void sessionUpStates() throws Exception {
        eq(null, NotifRelay.sessionUpState(true, true), "wanted and linked: the companion's notif_ready decides");
        Msg off = NotifRelay.sessionUpState(false, true);
        eq("notif_state", off.t, "t");
        eq("unavailable", off.str("state"), "off: state");
        eq("notifications off in Lantern settings", off.str("msg"), "off: msg");
        Msg offUnlinked = NotifRelay.sessionUpState(false, false);
        eq("unavailable", offUnlinked.str("state"), "off and unlinked: state");
        eq(NotifRelay.OFF, offUnlinked.str("msg"), "off wins over unlinked");
        Msg none = NotifRelay.sessionUpState(true, false);
        eq("unavailable", none.str("state"), "unlinked: state");
        eq("companion unavailable", none.str("msg"), "unlinked: msg");
        eq("[state, msg]", none.fields().keySet().toString(), "field order");
    }

    static void stateFromReady() throws Exception {
        Msg ready = NotifRelay.state(true, null);
        eq("notif_state", ready.t, "t");
        eq("[state]", ready.fields().keySet().toString(), "ready has no msg");
        eq("ready", ready.str("state"), "ready");
        eq("ready", NotifRelay.state(true, "ignored").str("state"), "ok wins");
        eq("[state]", NotifRelay.state(true, "ignored").fields().keySet().toString(), "ready never carries a msg");
        eq("notification access not granted", NotifRelay.state(false, null).str("msg"), "default msg");
        eq("listener gone", NotifRelay.state(false, "listener gone").str("msg"), "the companion's msg");
        eq("unavailable", NotifRelay.state(false, null).str("state"), "unavailable");
    }

    /** F4: {@link Msg#toString} names the fields and their sizes, never a value. */
    static void msgToStringPrintsNamesAndSizesOnly() {
        Msg m = Msg.of("notif").put("key", KEY).put("title", "Synthetic title lantern-test-ttl")
            .put("text", "Synthetic text lantern-test-txt").put("when", 1794960000000L).put("silent", true);
        String s = m.toString();
        check(!s.contains("lantern-test-ttl") && !s.contains("Synthetic"), "the title is printed: " + s.length() + " chars");
        check(!s.contains("lantern-test-txt"), "the text is printed: " + s.length() + " chars");
        check(!s.contains(KEY) && !s.contains("1794960000000") && !s.contains("true"),
            "a value is printed: " + s.length() + " chars");
        eq("notif{key=<32 chars>, title=<32 chars>, text=<31 chars>, when=<number>, silent=<boolean>}", s,
            "names and sizes");
        eq("unlocked{}", Msg.of("unlocked").toString(), "no fields");
    }

    /** F4: an accessor's type error names the field and the type it found, never the value. */
    static void msgAccessorErrorsQuoteNoValue() {
        Msg m = Msg.of("notif").put("title", "Synthetic title lantern-test-ttl").put("when", 1794960000000L);
        try {
            m.num("title");
            throw new AssertionError("a string read as a number");
        } catch (java.io.IOException e) {
            check(!e.getMessage().contains("lantern-test-ttl"), "the title is quoted: " + e.getMessage().length() + " chars");
            eq("notif.title: want integer, got a string of 32 chars", e.getMessage(), "the message");
        }
        try {
            m.str("when");
            throw new AssertionError("a number read as a string");
        } catch (java.io.IOException e) {
            eq("notif.when: want string, got a number", e.getMessage(), "the message");
        }
        try {
            m.str("text");
            throw new AssertionError("a missing field read");
        } catch (java.io.IOException e) {
            eq("notif.text: want string, got nothing", e.getMessage(), "the message");
        }
    }

    static void trampolineSpec() throws Exception {
        NotifRelay.Trampoline t = NotifRelay.trampoline(42, KEY);
        eq("dev.lantern.companion", t.pkg, "pkg");
        eq("dev.lantern.companion.NotifOpen", t.cls, "cls");
        eq("key", t.extra, "extra");
        eq(KEY, t.key, "key");
        eq(42, t.display, "display");
        eq(0x10000000, t.flags, "flags: NEW_TASK only");
        for (int d : new int[] {0, -1}) {
            try {
                NotifRelay.trampoline(d, KEY);
                throw new AssertionError("display " + d + " accepted");
            } catch (IllegalArgumentException e) {
                check(!e.getMessage().contains(KEY), "no key in the message");
            }
        }
        for (String k : new String[] {null, "", "ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ", KEY.toUpperCase(), KEY + "0"}) {
            try {
                NotifRelay.trampoline(5, k);
                throw new AssertionError("bad key accepted");
            } catch (IllegalArgumentException e) {
                check(k == null || k.isEmpty() || !e.getMessage().contains(k), "no key in the message");
            }
        }
    }

    static final class OpenerRig {
        final AtomicBoolean wanted = new AtomicBoolean(true);
        final AtomicBoolean linked = new AtomicBoolean(true);
        /** Displays that belong to an open window (all of them unless a test says otherwise). */
        final java.util.Set<Integer> closedDisplays = java.util.concurrent.ConcurrentHashMap.newKeySet();
        final List<String> started = Collections.synchronizedList(new ArrayList<>());
        final List<String> logs = Collections.synchronizedList(new ArrayList<>());
        final NotifRelay.Opener opener;

        OpenerRig(java.util.concurrent.Executor exec, NotifRelay.Starter starter) {
            opener = new NotifRelay.Opener(wanted::get, linked::get, d -> !closedDisplays.contains(d), starter, exec,
                logs::add);
        }
    }

    /** A rig whose starter records {@code "display key"} in {@link OpenerRig#started}. */
    static OpenerRig recording(java.util.concurrent.Executor exec) {
        OpenerRig[] self = {null};
        OpenerRig r = new OpenerRig(exec, t -> self[0].started.add(t.display + " " + t.key));
        self[0] = r;
        return r;
    }

    /** Only while notifications are wanted and the companion link is up, and only a valid key. */
    static void openerGates() throws Exception {
        OpenerRig r = recording(Runnable::run);
        r.opener.open(42, KEY);
        eq(Collections.singletonList("42 " + KEY), new ArrayList<>(r.started), "started on its display");
        r.wanted.set(false);
        r.opener.open(42, KEY);
        r.wanted.set(true);
        r.linked.set(false);
        r.opener.open(42, KEY);
        r.linked.set(true);
        r.opener.open(0, KEY);
        r.opener.open(42, "ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ");
        eq(1, r.started.size(), "nothing else started");
        List<String> logs = new ArrayList<>(r.logs);
        check(logs.contains("notif: notif_open ignored: notifications off"), "off logged: " + logs);
        check(logs.contains("notif: notif_open ignored: companion unavailable"), "unlinked logged: " + logs);
        check(logs.contains("notif: notif_open ignored: java.lang.IllegalArgumentException display=0"), "bad display logged: " + logs);
        for (String l : logs) {
            check(!l.contains("ZZZ") && !l.contains(KEY), "a log line carries the key: " + l);
        }
    }

    /** The gate is checked again on the worker, right before the start. */
    static void openerRechecksBeforeStart() throws Exception {
        List<Runnable> queued = new ArrayList<>();
        OpenerRig r = recording(queued::add);
        r.opener.open(42, KEY);
        r.opener.open(43, KEY);
        eq(2, queued.size(), "both queued");
        r.linked.set(false);
        queued.get(0).run();
        r.linked.set(true);
        r.wanted.set(false);
        queued.get(1).run();
        check(r.started.isEmpty(), "nothing started: " + r.started);
        List<String> logs = new ArrayList<>(r.logs);
        check(logs.contains("notif: notif_open ignored: companion unavailable"), "logged: " + logs);
        check(logs.contains("notif: notif_open ignored: notifications off"), "logged: " + logs);
    }

    /** R12: a window closed between queueing and the start gets no start; other windows still do. */
    static void openerSkipsAWindowClosedWhileQueued() throws Exception {
        List<Runnable> queued = new ArrayList<>();
        OpenerRig r = recording(queued::add);
        r.opener.open(42, KEY);
        r.opener.open(43, KEY);
        eq(2, queued.size(), "both queued while their windows were open");
        r.closedDisplays.add(42); // window on display 42 closed meanwhile
        queued.get(0).run();
        queued.get(1).run();
        eq(Collections.singletonList("43 " + KEY), new ArrayList<>(r.started), "only the still-open window's start");
        List<String> logs = new ArrayList<>(r.logs);
        check(logs.contains("notif: notif_open ignored: window closed display=42"), "logged: " + logs);
        for (String l : logs) {
            check(!l.contains(KEY), "a log line carries the key");
        }
        r.opener.open(42, KEY); // a click arriving for a closed window: nothing queued either
        eq(2, queued.size(), "not queued");
    }

    /** One worker with a queue of {@link NotifRelay#OPEN_QUEUE}; when full, a click is discarded and logged. */
    static void openerQueueDiscardsWhenFull() throws Exception {
        ExecutorService exec = NotifRelay.Opener.executor(NotifRelay.OPEN_QUEUE);
        try {
            CountDownLatch release = new CountDownLatch(1);
            CountDownLatch running = new CountDownLatch(1);
            List<String> started = Collections.synchronizedList(new ArrayList<>());
            String[] thread = {null};
            OpenerRig r = new OpenerRig(exec, t -> {
                thread[0] = Thread.currentThread().getName();
                running.countDown();
                release.await(5, TimeUnit.SECONDS);
                started.add(t.display + "");
            });
            r.opener.open(1, KEY); // runs and blocks
            check(running.await(2, TimeUnit.SECONDS), "first start running");
            for (int i = 0; i < NotifRelay.OPEN_QUEUE; i++) {
                r.opener.open(2 + i, KEY); // queued
            }
            r.opener.open(99, KEY); // discarded
            release.countDown();
            long end = System.currentTimeMillis() + 3000;
            while (started.size() < 1 + NotifRelay.OPEN_QUEUE && System.currentTimeMillis() < end) {
                Thread.sleep(10);
            }
            eq(1 + NotifRelay.OPEN_QUEUE, started.size(), "the first and the queued ones started");
            check(!started.contains("99"), "the one over the queue was discarded");
            eq("lantern-notif-open", thread[0], "worker thread name");
            check(new ArrayList<>(r.logs).contains("notif: notif_open discarded: queue full"), "logged: " + r.logs);
            eq(4, NotifRelay.OPEN_QUEUE, "queue 4");
        } finally {
            exec.shutdownNow();
        }
    }

    /** A failing start is logged by class only, and later clicks still work. */
    static void openerStartFailureLoggedByClass() throws Exception {
        List<String> started = new ArrayList<>();
        OpenerRig r = new OpenerRig(Runnable::run, t -> {
            if (started.isEmpty()) {
                started.add("first");
                throw new SecurityException("Synthetic title");
            }
            started.add(t.display + "");
        });
        r.opener.open(42, KEY);
        r.opener.open(43, KEY);
        eq(2, started.size(), "the second start still ran");
        List<String> logs = new ArrayList<>(r.logs);
        check(logs.contains("notif: trampoline start failed: java.lang.SecurityException"), "logged by class: " + logs);
        for (String l : logs) {
            check(!l.contains("Synthetic"), "an exception message reached the log");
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
            {"sessionUpStates", (Case) NotifRelayTest::sessionUpStates},
            {"stateFromReady", (Case) NotifRelayTest::stateFromReady},
            {"msgToStringPrintsNamesAndSizesOnly", (Case) NotifRelayTest::msgToStringPrintsNamesAndSizesOnly},
            {"msgAccessorErrorsQuoteNoValue", (Case) NotifRelayTest::msgAccessorErrorsQuoteNoValue},
            {"trampolineSpec", (Case) NotifRelayTest::trampolineSpec},
            {"openerGates", (Case) NotifRelayTest::openerGates},
            {"openerRechecksBeforeStart", (Case) NotifRelayTest::openerRechecksBeforeStart},
            {"openerSkipsAWindowClosedWhileQueued", (Case) NotifRelayTest::openerSkipsAWindowClosedWhileQueued},
            {"openerQueueDiscardsWhenFull", (Case) NotifRelayTest::openerQueueDiscardsWhenFull},
            {"openerStartFailureLoggedByClass", (Case) NotifRelayTest::openerStartFailureLoggedByClass},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   NotifRelayTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL NotifRelayTest." + c[0] + ": " + t);
            }
        }
        System.out.println("NotifRelayTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
