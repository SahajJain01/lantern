package dev.lantern.helper;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Host-JVM tests for {@link AgentClip}: an agent's fresh clipboard read and write (Plan 8b Task 2).
 * A fake {@link AgentClip.Board}, a {@link LockState} over a scripted {@code dumpsys trust} text,
 * an injected clock; {@code onLocked}, sends and logs recorded. Pure, no device.
 */
public final class AgentClipTest {
    static final String SECRET = "zq7-agent-secret-5813";

    /** The rig: a scripted lock ({@code 1}, {@code 0}, or anything else = unknown) and a fake board. */
    static final class Rig {
        volatile String lockDump = dump(0);
        final List<String> events = Collections.synchronizedList(new ArrayList<>());
        final List<String> onLocked = Collections.synchronizedList(new ArrayList<>());
        final List<Msg> sent = Collections.synchronizedList(new ArrayList<>());
        final List<String> logs = Collections.synchronizedList(new ArrayList<>());
        final List<String> toHost = new ArrayList<>();
        final List<String> heldWrites = new ArrayList<>();
        final AtomicLong now = new AtomicLong(1_000_000);
        AgentClip.Snapshot snapshot;
        Exception readThrows;
        Exception setThrows;
        /** Moved onto {@link #now} by each lock read (a slow {@code dumpsys}). */
        volatile long lockReadMs;
        final LockState lock = new LockState(() -> {
            now.addAndGet(lockReadMs);
            return lockDump;
        }, s -> { });
        final ClipSync sync = new ClipSync(toHost::add, t -> events.add("phone write"), heldWrites::add, lock,
            r -> { });
        final AgentClip.Board board = new AgentClip.Board() {
            @Override
            public AgentClip.Snapshot read() throws Exception {
                events.add("read");
                if (readThrows != null) {
                    throw readThrows;
                }
                return snapshot;
            }

            @Override
            public void set(String text) throws Exception {
                events.add("set " + text.length());
                if (setThrows != null) {
                    throw setThrows;
                }
            }
        };
        final AgentClip clip = new AgentClip(board, lock, onLocked::add, sync, sent::add, logs::add, now::get);

        Msg only() {
            eq(1, sent.size(), "exactly one reply: " + sent);
            Msg m = sent.get(0);
            eq("clip_result", m.t, "t");
            return m;
        }
    }

    static String dump(int locked) {
        return " User \"Owner\" (id=0) (current): deviceLocked=" + locked + "\n";
    }

    static void read_returns_text_and_id() throws Exception {
        Rig r = new Rig();
        r.snapshot = new AgentClip.Snapshot("Lantern test \u2713", false);
        r.clip.read(52);
        Msg m = r.only();
        eq(52L, m.num("id"), "id");
        check("Lantern test \u2713".equals(m.str("text")), "the text");
        eq(false, m.fields().containsKey("sensitive"), "no sensitive key");
        eq(false, m.fields().containsKey("code"), "no code");
        eq(2, m.fields().size(), "id and text only");
    }

    static void read_marks_sensitive() throws Exception {
        Rig r = new Rig();
        r.snapshot = new AgentClip.Snapshot("hunter2", true);
        r.clip.read(5);
        Msg m = r.only();
        check(AgentClip.RETURN_SENSITIVE, "this build returns sensitive text");
        eq(Boolean.TRUE, m.fields().get("sensitive"), "sensitive: true");
        check("hunter2".equals(m.str("text")), "and the text");
        check(r.logs.contains("clip: agent read: 7 chars, sensitive"), "logged: " + r.logs);
    }

    static void read_empty_non_text_and_oversize() throws Exception {
        Rig r = new Rig();
        r.clip.read(1);
        Msg m = r.only();
        eq(false, m.fields().containsKey("text"), "no snapshot: no text");
        eq(false, m.fields().containsKey("code"), "no snapshot: no code");
        check(r.logs.contains("clip: agent read: empty"), "logged: " + r.logs);

        r = new Rig();
        r.snapshot = new AgentClip.Snapshot(null, false);
        r.clip.read(2);
        m = r.only();
        eq(false, m.fields().containsKey("text"), "null text: no text");
        eq(false, m.fields().containsKey("code"), "null text: no code");
        check(r.logs.contains("clip: agent read: no text"), "logged: " + r.logs);

        r = new Rig();
        char[] big = new char[Proto.MAX_CLIP / 2 + 1];
        Arrays.fill(big, '\u00e9'); // two UTF-8 bytes each: MAX_CLIP + 2 bytes
        r.snapshot = new AgentClip.Snapshot(new String(big), false);
        r.clip.read(3);
        m = r.only();
        eq("too_large", m.str("code"), "oversize code");
        eq("the phone's clipboard holds more than 1 MiB of text", m.str("error"), "oversize error");
        eq(false, m.fields().containsKey("text"), "oversize: no text");
        check(r.logs.contains("clip: agent read: too large"), "logged: " + r.logs);
    }

    static void read_while_locked_reports_the_lock() throws Exception {
        Rig r = new Rig();
        r.lockDump = dump(1);
        r.snapshot = new AgentClip.Snapshot(SECRET, false);
        r.clip.read(9);
        Msg m = r.only();
        eq(Arrays.asList("clipboard"), r.onLocked, "onLocked got clipboard once");
        eq(9L, m.num("id"), "id");
        eq("locked", m.str("code"), "code");
        eq("phone locked", m.str("error"), "error");
        eq(false, m.fields().containsKey("text"), "no text");
        eq(Collections.emptyList(), r.events, "the board was never read");
        check(r.logs.contains("clip: agent read: locked"), "logged: " + r.logs);
    }

    static void read_null_with_unknown_lock_is_unavailable() throws Exception {
        Rig r = new Rig();
        r.lockDump = "no current user line\n";
        r.clip.read(4);
        Msg m = r.only();
        eq("clip_unavailable", m.str("code"), "code");
        eq("the phone's clipboard could not be read (lock state unknown)", m.str("error"), "error");
        eq(Collections.emptyList(), r.onLocked, "no lock reported");
        // Unknown lock but a real text: the text is returned.
        r = new Rig();
        r.lockDump = "";
        r.snapshot = new AgentClip.Snapshot("x", false);
        r.clip.read(4);
        eq("x", r.only().str("text"), "a real read is returned with the lock unknown");
    }

    static void read_throw_names_the_class_only() throws Exception {
        Rig r = new Rig();
        r.readThrows = new IllegalStateException(SECRET);
        r.clip.read(6);
        Msg m = r.only();
        eq("clip_unavailable", m.str("code"), "code");
        eq("the phone's clipboard could not be read (java.lang.IllegalStateException)", m.str("error"), "error");
        check(!m.str("error").contains("5813"), "the error carries the message");
        noSecretIn(r);
        check(r.logs.contains("clip: agent read: failed (java.lang.IllegalStateException)"), "logged: " + r.logs);
    }

    static void write_arms_the_echo_then_sets() throws Exception {
        Rig r = new Rig();
        r.clip.write(53, "x");
        Msg m = r.only();
        eq(53L, m.num("id"), "id");
        eq(1, m.fields().size(), "the reply has only the id");
        eq(Arrays.asList("set 1"), r.events, "set once");
        // The echo was armed before the set: the listener's fire for the agent's text is not sent.
        r.sync.phoneChanged("x", false, 7);
        eq(Collections.emptyList(), r.toHost, "the agent's own write is not sent to the PC");
        check(r.logs.contains("clip: agent write (1 chars) set on the phone"), "logged: " + r.logs);
        // Order: agentWrites must come before set (a listener on another thread may fire at once).
        Rig o = new Rig();
        List<String> order = new ArrayList<>();
        ClipSync s = new ClipSync(t -> order.add("toHost"), t -> { });
        AgentClip.Board b = new AgentClip.Board() {
            @Override
            public AgentClip.Snapshot read() {
                return null;
            }

            @Override
            public void set(String text) {
                order.add("set");
                s.phoneChanged(text, false, 11); // the listener fires inside set
            }
        };
        new AgentClip(b, o.lock, o.onLocked::add, s, o.sent::add, o.logs::add, o.now::get).write(1, "y");
        eq(Arrays.asList("set"), order, "echo armed before set: nothing reached the host");
    }

    static void write_while_locked_writes_and_holds_nothing() throws Exception {
        Rig r = new Rig();
        r.lockDump = dump(1);
        r.clip.write(8, SECRET);
        Msg m = r.only();
        eq("locked", m.str("code"), "code");
        eq("phone locked", m.str("error"), "error");
        eq(Arrays.asList("clipboard"), r.onLocked, "onLocked got clipboard once");
        eq(Collections.emptyList(), r.events, "nothing set");
        r.lockDump = dump(0);
        r.sync.unlocked();
        eq(Collections.emptyList(), r.heldWrites, "nothing held for the unlock");
        eq(Collections.emptyList(), r.events, "nothing written after the unlock");
        noSecretIn(r);
    }

    static void write_throw_clears_the_echo() throws Exception {
        Rig r = new Rig();
        r.setThrows = new IllegalStateException(SECRET);
        r.clip.write(10, "x");
        Msg m = r.only();
        eq("clip_unavailable", m.str("code"), "code");
        eq("the phone's clipboard could not be set (java.lang.IllegalStateException)", m.str("error"), "error");
        noSecretIn(r);
        // The echo was cleared: the user copying "x" on the phone is sent.
        r.sync.phoneChanged("x", false, 12);
        eq(Arrays.asList("x"), r.toHost, "a real copy after the failed write is sent");
    }

    /** Ruling P1: a write that would start more than 5 s after its receipt sets nothing. */
    static void late_clip_write_is_stale_and_sets_nothing() throws Exception {
        Rig r = new Rig();
        long at = r.now.get();
        r.now.addAndGet(AgentClip.WRITE_STALE_MS + 1);
        r.clip.write(11, SECRET, at);
        Msg m = r.only();
        eq(11L, m.num("id"), "id");
        eq("stale", m.str("code"), "code");
        eq(AgentClip.STALE_WRITE, m.str("error"), "error");
        eq(3, m.fields().size(), "id, code and error only");
        eq(Collections.emptyList(), r.events, "nothing set");
        eq(Collections.emptyList(), r.onLocked, "no lock read");
        // No echo armed: the user copying the same text on the phone is sent.
        r.sync.phoneChanged(SECRET, false, 13);
        eq(Arrays.asList(SECRET), r.toHost, "no echo armed by a stale write");
        r.toHost.clear();
        noSecretIn(r);
        check(r.logs.contains("clip: agent write stale after waiting 5001 ms"), "logged: " + r.logs);
        // Exactly at the limit it still runs.
        Rig ok = new Rig();
        long at2 = ok.now.get();
        ok.now.addAndGet(AgentClip.WRITE_STALE_MS);
        ok.clip.write(12, "x", at2);
        eq(1, ok.only().fields().size(), "a write at 5000 ms is set");
        eq(Arrays.asList("set 1"), ok.events, "set");
    }

    /** A PC copy held while locked never lands on top of a later agent write after the unlock. */
    static void held_pc_copy_does_not_overwrite_agent_write() throws Exception {
        Rig r = new Rig();
        r.lockDump = dump(1);
        r.sync.fromHost("old pc copy"); // held: the phone is locked
        r.lockDump = dump(0); // unlocked by hand; the poll has not noticed yet
        r.clip.write(14, "agent text");
        eq(1, r.only().fields().size(), "the write is set");
        r.sync.phoneChanged("agent text", false, 21); // its listener fire: the echo
        r.sync.unlocked(); // the poll notices the unlock
        eq(Collections.emptyList(), r.heldWrites, "the older PC copy is not written over the agent's text");
        eq(Collections.emptyList(), r.toHost, "nothing sent to the PC");
    }

    /** P1: a write that crosses the stale limit during its lock read sets nothing. */
    static void stale_after_lock_read_sets_nothing() throws Exception {
        Rig r = new Rig();
        long at = r.now.get();
        r.now.addAndGet(AgentClip.WRITE_STALE_MS - 1000); // fresh at the start
        r.lockReadMs = 1001; // the dumpsys read takes it past the limit
        r.clip.write(15, SECRET, at);
        Msg m = r.only();
        eq("stale", m.str("code"), "code");
        eq(AgentClip.STALE_WRITE, m.str("error"), "error");
        eq(Collections.emptyList(), r.events, "nothing set");
        r.sync.phoneChanged(SECRET, false, 22);
        eq(Arrays.asList(SECRET), r.toHost, "no echo armed by the stale write");
        r.toHost.clear();
        noSecretIn(r);
        check(r.logs.contains("clip: agent write stale after waiting 5001 ms"), "logged: " + r.logs);
        // Landing exactly on the limit after the read still sets.
        Rig ok = new Rig();
        long at2 = ok.now.get();
        ok.now.addAndGet(AgentClip.WRITE_STALE_MS - 1000);
        ok.lockReadMs = 1000;
        ok.clip.write(16, "x", at2);
        eq(Arrays.asList("set 1"), ok.events, "set at exactly 5000 ms");
    }

    static void agent_clip_logs_sizes_only() throws Exception {
        Rig r = new Rig();
        r.snapshot = new AgentClip.Snapshot(SECRET, false);
        r.clip.read(1);
        r.clip.write(2, SECRET);
        r.snapshot = new AgentClip.Snapshot(SECRET, true);
        r.clip.read(3);
        check(r.logs.contains("clip: agent read: " + SECRET.length() + " chars"), "read logged: " + r.logs);
        check(r.logs.contains("clip: agent write (" + SECRET.length() + " chars) set on the phone"),
            "write logged: " + r.logs);
        eq(3, r.logs.size(), "one line each: " + r.logs);
        synchronized (r.logs) {
            for (String l : r.logs) {
                check(!l.contains("5813") && !l.contains("zq7"), "a log line carries the text: " + l);
            }
        }
    }

    static String stripComments(String src) {
        String s = src.replaceAll("(?s)/\\*.*?\\*/", "");
        return s.replaceAll("//[^\n]*", "");
    }

    static void agent_clip_never_touches_settings() throws Exception {
        for (String f : new String[] {"AgentClip.java", "ClipSync.java", "LockWatch.java", "PhoneClipboard.java"}) {
            String src = new String(Files.readAllBytes(Paths.get("android/helper/src/dev/lantern/helper", f)),
                StandardCharsets.UTF_8);
            String code = stripComments(src);
            for (String bad : new String[] {"Settings", "ShellSettings", "settings put"}) {
                check(!code.contains(bad), f + " contains " + bad);
            }
        }
        check(!stripComments("a /* Settings */ b // settings put\nc").contains("ettings"), "strip works");
    }

    /**
     * F5: PhoneClipboard's catch-all around lantern-clip tasks (agent reads and writes run there)
     * logs the exception's class only: never its message, neither by getMessage() nor by
     * concatenating the exception (its toString carries the message).
     */
    static void clip_task_failure_logs_the_class_only() throws Exception {
        String src = new String(Files.readAllBytes(Paths.get("android/helper/src/dev/lantern/helper",
            "PhoneClipboard.java")), StandardCharsets.UTF_8);
        String line = null;
        for (String l : stripComments(src).split("\n")) {
            if (l.contains("clip: task failed")) {
                check(line == null, "one catch-all log line");
                line = l;
            }
        }
        check(line != null, "the catch-all log line exists");
        check(line.contains("getClass().getName()"), "it logs the class name: " + line.trim());
        check(!line.contains("getMessage") && !line.contains("getLocalizedMessage"),
            "it logs no message: " + line.trim());
        check(!line.matches(".*\\+\\s*e\\s*\\).*") && !line.contains("String.valueOf(e)"),
            "it does not concatenate the exception: " + line.trim());
    }

    /** No reply field and no log line holds the synthetic secret. */
    static void noSecretIn(Rig r) {
        synchronized (r.sent) {
            for (Msg m : r.sent) {
                for (Object v : m.fields().values()) {
                    check(!String.valueOf(v).contains("5813"), "a reply field carries the secret");
                }
            }
        }
        synchronized (r.logs) {
            for (String l : r.logs) {
                check(!l.contains("5813"), "a log line carries the secret");
            }
        }
    }

    static void eq(Object want, Object got, String what) {
        if (want == null ? got != null : !want.equals(got)) {
            String w = String.valueOf(want);
            String g = String.valueOf(got);
            throw new AssertionError(what + ": want " + (w.length() > 200 ? w.length() + " chars" : w)
                + ", got " + (g.length() > 200 ? g.length() + " chars" : g));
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
            {"read_returns_text_and_id", (Case) AgentClipTest::read_returns_text_and_id},
            {"read_marks_sensitive", (Case) AgentClipTest::read_marks_sensitive},
            {"read_empty_non_text_and_oversize", (Case) AgentClipTest::read_empty_non_text_and_oversize},
            {"read_while_locked_reports_the_lock", (Case) AgentClipTest::read_while_locked_reports_the_lock},
            {"read_null_with_unknown_lock_is_unavailable", (Case) AgentClipTest::read_null_with_unknown_lock_is_unavailable},
            {"read_throw_names_the_class_only", (Case) AgentClipTest::read_throw_names_the_class_only},
            {"write_arms_the_echo_then_sets", (Case) AgentClipTest::write_arms_the_echo_then_sets},
            {"write_while_locked_writes_and_holds_nothing", (Case) AgentClipTest::write_while_locked_writes_and_holds_nothing},
            {"write_throw_clears_the_echo", (Case) AgentClipTest::write_throw_clears_the_echo},
            {"late_clip_write_is_stale_and_sets_nothing", (Case) AgentClipTest::late_clip_write_is_stale_and_sets_nothing},
            {"held_pc_copy_does_not_overwrite_agent_write", (Case) AgentClipTest::held_pc_copy_does_not_overwrite_agent_write},
            {"stale_after_lock_read_sets_nothing", (Case) AgentClipTest::stale_after_lock_read_sets_nothing},
            {"agent_clip_logs_sizes_only", (Case) AgentClipTest::agent_clip_logs_sizes_only},
            {"agent_clip_never_touches_settings", (Case) AgentClipTest::agent_clip_never_touches_settings},
            {"clip_task_failure_logs_the_class_only", (Case) AgentClipTest::clip_task_failure_logs_the_class_only},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   AgentClipTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL AgentClipTest." + c[0] + ": " + t);
            }
        }
        System.out.println("AgentClipTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
