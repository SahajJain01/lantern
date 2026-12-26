package dev.lantern.helper;

import java.io.IOException;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Deque;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Host-JVM tests for {@link LockWatch}: a stretch ends only on a successful read of unlocked
 * ({@code deviceLocked=0}); an unknown read keeps polling; closing the session never counts as an
 * unlock and drops the held PC copy. Fake {@link LockState.Source}s, no device.
 */
public final class LockWatchTest {
    static final long POLL_MS = 5;

    static String dump(int locked) {
        return " User \"Owner\" (id=0, flags=0x4c13) (current): trustManaged=0, deviceLocked=" + locked + "\n";
    }

    /** Sends and logs, recorded. */
    static final class Rec {
        final List<String> sent = Collections.synchronizedList(new ArrayList<>());
        final List<String> logs = Collections.synchronizedList(new ArrayList<>());

        /** {@code t{field=value, ...}}: these messages carry no text (Msg's own toString shows sizes only). */
        static String form(Msg m) {
            return m.t + m.fields();
        }

        LockWatch watch(LockState lock) {
            return new LockWatch(lock, m -> sent.add(Rec.form(m)), logs::add, POLL_MS);
        }
    }

    /** A ClipSync holding a PC copy (the phone is locked), with its held writes recorded. */
    static ClipSync heldClip(List<String> heldWrites) {
        ClipSync c = new ClipSync(t -> { }, t -> { throw new AssertionError("normal write while locked"); },
            heldWrites::add, new LockState(() -> dump(1), s -> { }), r -> { });
        c.fromHost("pc copy");
        return c;
    }

    /** close() lands while a read is in flight; the read then returns "unlocked" anyway. */
    static void closeDuringReadIsNotAnUnlock() throws Exception {
        CountDownLatch inRead = new CountDownLatch(1);
        CountDownLatch release = new CountDownLatch(1);
        AtomicInteger reads = new AtomicInteger();
        LockState lock = new LockState(() -> {
            reads.incrementAndGet();
            inRead.countDown();
            // Not interruptible: models a read that completes despite close()'s interrupt.
            boolean interrupted = false;
            while (true) {
                try {
                    release.await();
                    break;
                } catch (InterruptedException e) {
                    interrupted = true;
                }
            }
            if (interrupted) {
                Thread.currentThread().interrupt();
            }
            return dump(0);
        }, s -> { });
        Rec rec = new Rec();
        List<String> held = Collections.synchronizedList(new ArrayList<>());
        ClipSync clip = heldClip(held);
        LockWatch w = rec.watch(lock);
        AtomicInteger unlockedRuns = new AtomicInteger();
        w.onUnlocked = () -> {
            unlockedRuns.incrementAndGet();
            clip.unlocked();
        };
        w.onClosed = clip::dropHeld;
        w.onLocked("clipboard");
        eq(true, inRead.await(2, TimeUnit.SECONDS), "a read started");
        Thread poller = w.poller();
        w.close();
        release.countDown();
        poller.join(2000);
        eq(false, poller.isAlive(), "poller ended");
        eq(List.of("locked{reason=clipboard}"), rec.sent, "no unlocked after close");
        eq(0, unlockedRuns.get(), "onUnlocked not run");
        clip.unlocked(); // a follow-up already posted to lantern-clip would find nothing
        eq(List.of(), held, "held copy never written");
        eq(false, rec.logs.contains("lock: phone unlocked"), "no unlock logged: " + rec.logs);
    }

    /** close() interrupts a read that honours interrupts (the device dumpsys path): not an unlock. */
    static void closeInterruptingReadIsNotAnUnlock() throws Exception {
        CountDownLatch inRead = new CountDownLatch(1);
        LockState lock = new LockState(() -> {
            inRead.countDown();
            try {
                new CountDownLatch(1).await();
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                throw new IOException("interrupted waiting for dumpsys trust");
            }
            return dump(1);
        }, s -> { });
        Rec rec = new Rec();
        List<String> held = Collections.synchronizedList(new ArrayList<>());
        ClipSync clip = heldClip(held);
        LockWatch w = rec.watch(lock);
        AtomicInteger unlockedRuns = new AtomicInteger();
        w.onUnlocked = () -> {
            unlockedRuns.incrementAndGet();
            clip.unlocked();
        };
        w.onClosed = clip::dropHeld;
        w.onLocked("open");
        eq(true, inRead.await(2, TimeUnit.SECONDS), "a read started");
        Thread poller = w.poller();
        w.close();
        poller.join(2000);
        eq(false, poller.isAlive(), "poller ended");
        eq(List.of("locked{reason=open}"), rec.sent, "no unlocked after close");
        eq(0, unlockedRuns.get(), "onUnlocked not run");
        clip.unlocked();
        eq(List.of(), held, "held copy never written");
    }

    /** Unknown reads (no current line, a failing dumpsys) mid-stretch keep polling. */
    static void unknownReadKeepsPolling() throws Exception {
        Deque<Object> script = new ArrayDeque<>(List.of(
            dump(1), "garbage\n", new IOException("dumpsys trust took over 3000 ms"),
            new IllegalStateException("boom"), dump(1), dump(0)));
        AtomicInteger reads = new AtomicInteger();
        LockState lock = new LockState(() -> {
            reads.incrementAndGet();
            Object o;
            synchronized (script) {
                o = script.isEmpty() ? dump(0) : script.poll();
            }
            if (o instanceof IOException) {
                throw (IOException) o;
            }
            if (o instanceof RuntimeException) {
                throw (RuntimeException) o;
            }
            return (String) o;
        }, s -> { });
        Rec rec = new Rec();
        List<String> held = Collections.synchronizedList(new ArrayList<>());
        ClipSync clip = heldClip(held);
        LockWatch w = rec.watch(lock);
        CountDownLatch unlocked = new CountDownLatch(1);
        w.onUnlocked = () -> {
            clip.unlocked();
            unlocked.countDown();
        };
        w.onLocked("clipboard");
        eq(true, unlocked.await(2, TimeUnit.SECONDS), "unlocked eventually");
        w.poller().join(2000);
        eq(6, reads.get(), "kept polling through the unknown reads, stopped at the first false");
        eq(List.of("locked{reason=clipboard}", "unlocked{}"), rec.sent, "one stretch, one unlocked");
        eq(List.of("pc copy"), held, "held copy written once, after the real unlock");
        w.close();
    }

    /** A read of unlocked ends the stretch exactly once; locks inside a stretch are deduped. */
    static void falseReadEndsTheStretchOnce() throws Exception {
        AtomicInteger reads = new AtomicInteger();
        LockState lock = new LockState(() -> {
            reads.incrementAndGet();
            return dump(0);
        }, s -> { });
        Rec rec = new Rec();
        LockWatch w = rec.watch(lock);
        AtomicInteger unlockedRuns = new AtomicInteger();
        w.onUnlocked = unlockedRuns::incrementAndGet;
        w.onLocked("clipboard");
        Thread p = w.poller();
        w.onLocked("open"); // same stretch: nothing sent
        p.join(2000);
        eq(false, p.isAlive(), "poller ended");
        Thread.sleep(10 * POLL_MS);
        eq(1, reads.get(), "polling stopped after the false read");
        eq(1, unlockedRuns.get(), "onUnlocked once");
        eq(List.of("locked{reason=clipboard}", "unlocked{}"), rec.sent, "locked then unlocked, once each");
        eq(true, rec.logs.contains("lock: phone unlocked"), "logged: " + rec.logs);
        // A later lock opens a new stretch.
        w.onLocked("open");
        w.poller().join(2000);
        eq(List.of("locked{reason=clipboard}", "unlocked{}", "locked{reason=open}", "unlocked{}"), rec.sent,
            "second stretch");
        w.close();
    }

    /**
     * A confirmed unlock (the Unlocker's) ends the running stretch at once: {@code unlocked} and
     * the held copy go out once, and the stretch's poller sends nothing more.
     */
    static void unlockConfirmedEndsTheStretchOnce() throws Exception {
        AtomicInteger reads = new AtomicInteger();
        LockState lock = new LockState(() -> {
            reads.incrementAndGet();
            return dump(reads.get() >= 3 ? 0 : 1); // the poller would see the unlock on its third read
        }, s -> { });
        Rec rec = new Rec();
        LockWatch w = new LockWatch(lock, m -> rec.sent.add(Rec.form(m)), rec.logs::add, 50);
        List<String> held = Collections.synchronizedList(new ArrayList<>());
        ClipSync clip = heldClip(held);
        w.onUnlocked = clip::unlocked;
        w.onLocked("open");
        Thread p = w.poller();
        w.unlockConfirmed();
        w.unlockConfirmed(); // a second confirmation inside no stretch: nothing more
        p.join(2000);
        eq(false, p.isAlive(), "the stretch's poller ended");
        Thread.sleep(200);
        eq(List.of("locked{reason=open}", "unlocked{}"), rec.sent, "unlocked once");
        eq(List.of("pc copy"), held, "held copy written once");
        // A later lock opens a new stretch as usual.
        w.onLocked("clipboard");
        eq(List.of("locked{reason=open}", "unlocked{}", "locked{reason=clipboard}"), rec.sent, "new stretch");
        w.close();
        w.unlockConfirmed(); // after close: never an unlock
        eq(3, rec.sent.size(), "nothing after close");
    }

    /**
     * Without a running stretch (its poller already ended it, or no locked was sent) a confirmed
     * unlock sends nothing: unlocked goes out once per stretch.
     */
    static void unlockConfirmedWithoutStretch() throws Exception {
        Rec rec = new Rec();
        LockWatch w = rec.watch(new LockState(() -> dump(0), s -> { }));
        AtomicInteger runs = new AtomicInteger();
        w.onUnlocked = runs::incrementAndGet;
        w.unlockConfirmed();
        eq(List.of(), rec.sent, "nothing without a stretch");
        w.onLocked("open");
        w.poller().join(2000); // the poller reads unlocked and ends the stretch first
        w.unlockConfirmed();
        eq(List.of("locked{reason=open}", "unlocked{}"), rec.sent, "unlocked once");
        eq(1, runs.get(), "onUnlocked once");
        w.close();
    }

    /** A sure read of locked at session-up opens one stretch; a second check inside it sends nothing. */
    static void checkNowLockedStartsAStretch() throws Exception {
        AtomicInteger reads = new AtomicInteger();
        LockState lock = new LockState(() -> {
            reads.incrementAndGet();
            return dump(1);
        }, s -> { });
        Rec rec = new Rec();
        LockWatch w = new LockWatch(lock, m -> rec.sent.add(Rec.form(m)), rec.logs::add, 60_000);
        w.checkNow("session");
        eq(1, reads.get(), "one read");
        eq(List.of("locked{reason=session}"), rec.sent, "locked{session} once");
        eq(true, rec.logs.contains("lock: phone locked (session)"), "logged: " + rec.logs);
        w.checkNow("session"); // inside the stretch: nothing more
        eq(List.of("locked{reason=session}"), rec.sent, "nothing more inside the stretch");
        w.close();
    }

    /** A read of unlocked, or an unknown read, sends nothing and starts no poller. */
    static void checkNowUnlockedOrUnknownSendsNothing() {
        for (String d : new String[] {dump(0), ""}) {
            Rec rec = new Rec();
            LockWatch w = rec.watch(new LockState(() -> d, s -> { }));
            w.checkNow("session");
            eq(List.of(), rec.sent, "nothing sent for " + d.trim());
            eq(null, w.poller(), "no stretch for " + d.trim());
            w.close();
        }
    }

    /** After close (session end) a check never reports a lock. */
    static void checkNowAfterCloseSendsNothing() {
        Rec rec = new Rec();
        LockWatch w = rec.watch(new LockState(() -> dump(1), s -> { }));
        w.close();
        w.checkNow("session");
        eq(List.of(), rec.sent, "nothing after close");
        eq(null, w.poller(), "no stretch after close");
    }

    /** query reads once; only a sure read of locked opens a stretch, with the caller's reason. */
    static void query_opens_a_stretch_only_on_a_sure_locked_read() throws Exception {
        AtomicInteger reads = new AtomicInteger();
        LockState lock = new LockState(() -> {
            reads.incrementAndGet();
            return dump(1);
        }, s -> { });
        Rec rec = new Rec();
        LockWatch w = new LockWatch(lock, m -> rec.sent.add(Rec.form(m)), rec.logs::add, 60_000);
        eq(Boolean.TRUE, w.query("agent"), "returns the read");
        eq(1, reads.get(), "one read");
        eq(List.of("locked{reason=agent}"), rec.sent, "one locked{agent}");
        Thread p = w.poller();
        eq(true, p != null && p.isAlive(), "a poller is running");
        w.close();
        for (String d : new String[] {dump(0), ""}) {
            Rec r2 = new Rec();
            LockWatch w2 = r2.watch(new LockState(() -> d, s -> { }));
            eq(d.isEmpty() ? null : Boolean.FALSE, w2.query("agent"), "returned as read for " + d.trim());
            eq(List.of(), r2.sent, "nothing sent for " + d.trim());
            eq(null, w2.poller(), "no stretch for " + d.trim());
            w2.close();
        }
    }

    /** A query reading locked inside a stretch opened by another reason sends no second locked. */
    static void query_inside_a_stretch_sends_nothing_more() throws Exception {
        Rec rec = new Rec();
        LockWatch w = new LockWatch(new LockState(() -> dump(1), s -> { }), m -> rec.sent.add(Rec.form(m)),
            rec.logs::add, 60_000);
        w.onLocked("clipboard");
        eq(Boolean.TRUE, w.query("agent"), "still reads locked");
        eq(List.of("locked{reason=clipboard}"), rec.sent, "no second locked");
        w.close();
    }

    static void query_after_close_sends_nothing() throws Exception {
        Rec rec = new Rec();
        LockWatch w = rec.watch(new LockState(() -> dump(1), s -> { }));
        w.close();
        eq(Boolean.TRUE, w.query("agent"), "the read is returned");
        eq(List.of(), rec.sent, "nothing after close");
        eq(null, w.poller(), "no stretch after close");
    }

    /** The stretch a query opened ends on the poll's read of unlocked, with unlocked once. */
    static void agent_stretch_ends_on_the_poll() throws Exception {
        AtomicInteger reads = new AtomicInteger();
        LockState lock = new LockState(() -> dump(reads.incrementAndGet() == 1 ? 1 : 0), s -> { });
        Rec rec = new Rec();
        LockWatch w = rec.watch(lock);
        AtomicInteger runs = new AtomicInteger();
        w.onUnlocked = runs::incrementAndGet;
        eq(Boolean.TRUE, w.query("agent"), "locked");
        Thread p = w.poller();
        p.join(2000);
        eq(false, p.isAlive(), "poller ended");
        eq(List.of("locked{reason=agent}", "unlocked{}"), rec.sent, "unlocked once");
        eq(1, runs.get(), "onUnlocked once");
        w.close();
    }

    static void readIsTriState() {
        eq(Boolean.TRUE, new LockState(() -> dump(1), s -> { }).read(), "locked");
        eq(Boolean.FALSE, new LockState(() -> dump(0), s -> { }).read(), "unlocked");
        eq(null, new LockState(() -> "", s -> { }).read(), "no current line");
        eq(null, new LockState(() -> {
            throw new IOException("x");
        }, s -> { }).read(), "failing source");
    }

    static void eq(Object want, Object got, String what) {
        if (want == null ? got != null : !want.equals(got)) {
            throw new AssertionError(what + ": want " + want + ", got " + got);
        }
    }

    interface Case {
        void run() throws Exception;
    }

    public static void main(String[] args) {
        Object[][] cases = {
            {"closeDuringReadIsNotAnUnlock", (Case) LockWatchTest::closeDuringReadIsNotAnUnlock},
            {"closeInterruptingReadIsNotAnUnlock", (Case) LockWatchTest::closeInterruptingReadIsNotAnUnlock},
            {"unknownReadKeepsPolling", (Case) LockWatchTest::unknownReadKeepsPolling},
            {"falseReadEndsTheStretchOnce", (Case) LockWatchTest::falseReadEndsTheStretchOnce},
            {"readIsTriState", (Case) LockWatchTest::readIsTriState},
            {"unlockConfirmedEndsTheStretchOnce", (Case) LockWatchTest::unlockConfirmedEndsTheStretchOnce},
            {"unlockConfirmedWithoutStretch", (Case) LockWatchTest::unlockConfirmedWithoutStretch},
            {"checkNowLockedStartsAStretch", (Case) LockWatchTest::checkNowLockedStartsAStretch},
            {"checkNowUnlockedOrUnknownSendsNothing", (Case) LockWatchTest::checkNowUnlockedOrUnknownSendsNothing},
            {"checkNowAfterCloseSendsNothing", (Case) LockWatchTest::checkNowAfterCloseSendsNothing},
            {"query_opens_a_stretch_only_on_a_sure_locked_read", (Case) LockWatchTest::query_opens_a_stretch_only_on_a_sure_locked_read},
            {"query_inside_a_stretch_sends_nothing_more", (Case) LockWatchTest::query_inside_a_stretch_sends_nothing_more},
            {"query_after_close_sends_nothing", (Case) LockWatchTest::query_after_close_sends_nothing},
            {"agent_stretch_ends_on_the_poll", (Case) LockWatchTest::agent_stretch_ends_on_the_poll},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   LockWatchTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL LockWatchTest." + c[0] + ": " + t);
            }
        }
        System.out.println("LockWatchTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
