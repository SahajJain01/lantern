package dev.lantern.helper;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** Host-JVM tests for {@link ClipSync}: echo, double-fire, sensitive, size and empty handling. Pure. */
public final class ClipSyncTest {
    static final class Rig {
        final List<String> toHost = new ArrayList<>();
        final List<String> toPhone = new ArrayList<>();
        final ClipSync sync = new ClipSync(toHost::add, toPhone::add);
    }

    static void sendsPhoneCopies() {
        Rig r = new Rig();
        r.sync.phoneChanged("hello", false, 1);
        eq(Arrays.asList("hello"), r.toHost, "phone copy reaches the host");
    }

    static void noEchoOfHostText() {
        Rig r = new Rig();
        r.sync.fromHost("from-pc");
        eq(Arrays.asList("from-pc"), r.toPhone, "host text written to the phone");
        // Writing the phone clipboard fires the listener with the same text: not sent back.
        r.sync.phoneChanged("from-pc", false, 10);
        eq(new ArrayList<String>(), r.toHost, "host text is not echoed back");
        r.sync.phoneChanged("from-pc", false, 10);
        eq(new ArrayList<String>(), r.toHost, "nor on a repeated listener callback");
        r.sync.phoneChanged("typed-on-phone", false, 11);
        eq(Arrays.asList("typed-on-phone"), r.toHost, "a different phone copy is sent");
        // After a phone copy, copying the host's old text again on the phone is a real change.
        r.sync.phoneChanged("from-pc", false, 12);
        eq(Arrays.asList("typed-on-phone", "from-pc"), r.toHost, "re-copying the older text is sent");
    }

    /** The phone fires its listener twice per copy (seen on the Xiaomi): same clip stamp, sent once. */
    static void doubleFireSentOnce() {
        Rig r = new Rig();
        r.sync.phoneChanged("copied", false, 5);
        r.sync.phoneChanged("copied", false, 5);
        eq(Arrays.asList("copied"), r.toHost, "one send per clip");
    }

    /** The phone's own sent text is not remembered: copying it again (new clip) is sent. */
    static void sameTextNewClipAfterChangeIsSent() {
        Rig r = new Rig();
        r.sync.phoneChanged("x", false, 1);
        r.sync.phoneChanged("y", false, 2);
        r.sync.phoneChanged("x", false, 3);
        eq(Arrays.asList("x", "y", "x"), r.toHost, "every new clip is sent");
        // A dropped send (lanternd or the PC clipboard unavailable) cannot poison a re-copy.
        r.sync.phoneChanged("x", false, 4);
        eq(Arrays.asList("x", "y", "x", "x"), r.toHost, "a new clip of the same text is sent");
    }

    /** PC X -> phone, then a sensitive phone clip, then the PC's X again: the phone gets X. */
    static void unsyncablePhoneChangeResetsEcho() {
        String[][] cases = {{"sensitive"}, {"empty"}, {"null"}, {"oversize"}};
        char[] big = new char[Proto.MAX_CLIP + 1];
        Arrays.fill(big, 'a');
        for (String[] c : cases) {
            Rig r = new Rig();
            r.sync.fromHost("x");
            r.sync.phoneChanged("x", false, 1); // echo of the write
            switch (c[0]) {
                case "sensitive": r.sync.phoneChanged("hunter2", true, 2); break;
                case "empty": r.sync.phoneChanged("", false, 2); break;
                case "null": r.sync.phoneChanged(null, false, 2); break;
                default: r.sync.phoneChanged(new String(big), false, 2); break;
            }
            eq(new ArrayList<String>(), r.toHost, c[0] + ": nothing sent yet");
            // The user copies X on the phone again: the PC must get it (it may hold something else).
            r.sync.phoneChanged("x", false, 3);
            eq(Arrays.asList("x"), r.toHost, c[0] + ": re-copy after an unsyncable change is sent");
        }
    }

    static void skipsSensitive() {
        Rig r = new Rig();
        r.sync.phoneChanged("hunter2", true, 1);
        eq(new ArrayList<String>(), r.toHost, "sensitive clip never leaves the phone");
    }

    static void skipsOversize() {
        Rig r = new Rig();
        char[] max = new char[Proto.MAX_CLIP];
        Arrays.fill(max, 'a');
        r.sync.phoneChanged(new String(max), false, 1);
        eq(1, r.toHost.size(), "exactly MAX_CLIP bytes is sent");
        // MAX_CLIP chars, one of them two UTF-8 bytes: one byte over.
        max[0] = '\u00e9';
        r.sync.phoneChanged(new String(max), false, 2);
        eq(1, r.toHost.size(), "one UTF-8 byte over MAX_CLIP is not sent");
    }

    static void skipsEmpty() {
        Rig r = new Rig();
        r.sync.phoneChanged(null, false, 1);
        r.sync.phoneChanged("", false, 2);
        eq(new ArrayList<String>(), r.toHost, "null/empty clips are not sent");
    }

    /** A ClipSync whose phone reads as locked while {@link #locked} is true. */
    static final class LockRig {
        volatile boolean locked = true;
        final List<String> toHost = new ArrayList<>();
        final List<String> toPhone = new ArrayList<>();
        final List<String> heldWrites = new ArrayList<>();
        final List<String> onLocked = new ArrayList<>();
        final LockState lock = new LockState(() -> " User \"Owner\" (id=0) (current): deviceLocked="
            + (locked ? 1 : 0) + "\n", s -> { });
        final ClipSync sync = new ClipSync(toHost::add, toPhone::add, heldWrites::add, lock, onLocked::add);
    }

    static void lockedHoldsLatestAndWritesOnUnlock() {
        LockRig r = new LockRig();
        r.sync.fromHost("first");
        r.sync.fromHost("second");
        eq(new ArrayList<String>(), r.toPhone, "nothing written while locked");
        eq(new ArrayList<String>(), r.heldWrites, "nothing held-written while locked");
        eq(Arrays.asList("clipboard", "clipboard"), r.onLocked, "onLocked once per call");
        r.locked = false;
        r.sync.unlocked();
        eq(Arrays.asList("second"), r.heldWrites, "only the latest PC copy is written on unlock");
        eq(new ArrayList<String>(), r.toPhone, "via the held writer");
        // Its write fires the phone listener: that echo is not sent back to the PC.
        r.sync.phoneChanged("second", false, 7);
        eq(new ArrayList<String>(), r.toHost, "held copy not echoed");
        r.sync.unlocked();
        eq(Arrays.asList("second"), r.heldWrites, "held copy cleared after the write");
        r.sync.fromHost("third");
        eq(Arrays.asList("third"), r.toPhone, "unlocked: written at once");
        eq(2, r.onLocked.size(), "no onLocked while unlocked");
    }

    /** A phone copy read after a held PC copy is newer: unlock must not overwrite it. */
    static void phoneCopyAfterHoldDropsTheHeldCopy() {
        LockRig r = new LockRig();
        r.sync.fromHost("old-pc");
        r.locked = false; // unlocked by hand, before the poll notices
        r.sync.phoneChanged("new-phone", false, 3);
        eq(Arrays.asList("new-phone"), r.toHost, "phone copy sent");
        r.sync.unlocked();
        eq(new ArrayList<String>(), r.heldWrites, "the older PC copy is not written over it");
    }

    static void lockedNullPhoneReadReportsLocked() {
        LockRig r = new LockRig();
        r.sync.phoneChanged(null, false, 0);
        eq(Arrays.asList("clipboard"), r.onLocked, "null read while locked reports the lock");
        eq(new ArrayList<String>(), r.toHost, "nothing sent");
        r.sync.phoneChanged("text", false, 1);
        eq(Arrays.asList("clipboard"), r.onLocked, "a real read does not report");
        r.locked = false;
        r.sync.phoneChanged(null, false, 0);
        eq(Arrays.asList("clipboard"), r.onLocked, "null read while unlocked does not report");
        r.sync.unlocked();
        eq(new ArrayList<String>(), r.heldWrites, "nothing held, nothing written");
    }

    /** The agent's write fires the phone listener (twice on some phones): neither is sent. */
    static void agent_echo_is_skipped_once() {
        Rig r = new Rig();
        r.sync.agentWrites("x");
        r.sync.phoneChanged("x", false, 7);
        eq(new ArrayList<String>(), r.toHost, "the agent's write is not sent");
        r.sync.phoneChanged("x", false, 7);
        eq(new ArrayList<String>(), r.toHost, "nor the listener's second fire");
    }

    /** Only once: the user copying the same text again (a new clip) is sent. */
    static void recopy_after_agent_write_is_sent() {
        Rig r = new Rig();
        r.sync.agentWrites("x");
        r.sync.phoneChanged("x", false, 7);
        r.sync.phoneChanged("x", false, 8);
        eq(Arrays.asList("x"), r.toHost, "the re-copy is sent once");
    }

    /**
     * An unstamped clip (stamp 0) is never deduped by stamp: every fire of the agent's text is
     * skipped until a change with other text arrives; after that the same text is sent again.
     */
    static void stamp_zero_double_fire_does_not_send_agent_text() {
        Rig r = new Rig();
        r.sync.agentWrites("agent");
        r.sync.phoneChanged("agent", false, 0);
        r.sync.phoneChanged("agent", false, 0);
        eq(new ArrayList<String>(), r.toHost, "no fire of the agent's text is sent");
        r.sync.phoneChanged("y", false, 0);
        eq(Arrays.asList("y"), r.toHost, "a change with other text is sent");
        r.sync.phoneChanged("agent", false, 0);
        eq(Arrays.asList("y", "agent"), r.toHost, "the skip is gone: his copy of the text is sent");
    }

    /**
     * F1: a null or empty read between two listener fires of one agent write (the phone locked
     * and unlocked in between) is not other text: it neither spends nor clears the echo skip and
     * leaves the last stamp, so the repeat fire of the agent's text is not sent. Stamped and
     * stamp-0 fires; the lock is still reported.
     */
    static void null_read_between_fires_keeps_the_skip() {
        for (String blank : new String[] {null, ""}) {
            String what = blank == null ? "null" : "empty";
            LockRig r = new LockRig();
            r.locked = false;
            r.sync.agentWrites("agent");
            r.sync.phoneChanged("agent", false, 500);
            r.locked = blank == null;
            r.sync.phoneChanged(blank, false, 0);
            r.locked = false;
            r.sync.phoneChanged("agent", false, 500);
            eq(new ArrayList<String>(), r.toHost, what + ", stamped: the repeat fire is not sent");
            eq(blank == null ? Arrays.asList("clipboard") : new ArrayList<String>(), r.onLocked,
                what + ": a locked null read is still reported");
            r.sync.phoneChanged("agent", false, 501);
            eq(Arrays.asList("agent"), r.toHost, what + ", stamped: his later copy is sent");

            Rig z = new Rig();
            z.sync.agentWrites("agent");
            z.sync.phoneChanged("agent", false, 0);
            z.sync.phoneChanged(blank, false, 0);
            z.sync.phoneChanged("agent", false, 0);
            eq(new ArrayList<String>(), z.toHost, what + ", stamp 0: the repeat fire is not sent");
            z.sync.phoneChanged("y", false, 0);
            eq(Arrays.asList("y"), z.toHost, what + ", stamp 0: other text is sent");
        }
    }

    static void other_change_clears_the_agent_echo() {
        Rig r = new Rig();
        r.sync.agentWrites("x");
        r.sync.phoneChanged("y", false, 3);
        eq(Arrays.asList("y"), r.toHost, "another change is sent");
        r.sync.phoneChanged("x", false, 4);
        eq(Arrays.asList("y", "x"), r.toHost, "the echo is gone: x is sent");
    }

    static void failed_agent_write_clears_the_echo() {
        Rig r = new Rig();
        r.sync.agentWrites("x");
        r.sync.agentWriteFailed();
        r.sync.phoneChanged("x", false, 5);
        eq(Arrays.asList("x"), r.toHost, "the user's own copy of x is sent");
    }

    /** The agent's write replaces the PC's text on the phone: the PC's echo is forgotten. */
    static void agent_write_forgets_the_pc_echo() {
        Rig r = new Rig();
        r.sync.fromHost("p");
        r.sync.agentWrites("x");
        r.sync.phoneChanged("x", false, 6);
        eq(new ArrayList<String>(), r.toHost, "the agent's echo is skipped");
        r.sync.phoneChanged("p", false, 7);
        eq(Arrays.asList("p"), r.toHost, "p copied on the phone is sent");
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
            {"sendsPhoneCopies", (Case) ClipSyncTest::sendsPhoneCopies},
            {"noEchoOfHostText", (Case) ClipSyncTest::noEchoOfHostText},
            {"doubleFireSentOnce", (Case) ClipSyncTest::doubleFireSentOnce},
            {"sameTextNewClipAfterChangeIsSent", (Case) ClipSyncTest::sameTextNewClipAfterChangeIsSent},
            {"unsyncablePhoneChangeResetsEcho", (Case) ClipSyncTest::unsyncablePhoneChangeResetsEcho},
            {"skipsSensitive", (Case) ClipSyncTest::skipsSensitive},
            {"skipsOversize", (Case) ClipSyncTest::skipsOversize},
            {"skipsEmpty", (Case) ClipSyncTest::skipsEmpty},
            {"lockedHoldsLatestAndWritesOnUnlock", (Case) ClipSyncTest::lockedHoldsLatestAndWritesOnUnlock},
            {"lockedNullPhoneReadReportsLocked", (Case) ClipSyncTest::lockedNullPhoneReadReportsLocked},
            {"phoneCopyAfterHoldDropsTheHeldCopy", (Case) ClipSyncTest::phoneCopyAfterHoldDropsTheHeldCopy},
            {"agent_echo_is_skipped_once", (Case) ClipSyncTest::agent_echo_is_skipped_once},
            {"recopy_after_agent_write_is_sent", (Case) ClipSyncTest::recopy_after_agent_write_is_sent},
            {"stamp_zero_double_fire_does_not_send_agent_text",
                (Case) ClipSyncTest::stamp_zero_double_fire_does_not_send_agent_text},
            {"null_read_between_fires_keeps_the_skip", (Case) ClipSyncTest::null_read_between_fires_keeps_the_skip},
            {"other_change_clears_the_agent_echo", (Case) ClipSyncTest::other_change_clears_the_agent_echo},
            {"failed_agent_write_clears_the_echo", (Case) ClipSyncTest::failed_agent_write_clears_the_echo},
            {"agent_write_forgets_the_pc_echo", (Case) ClipSyncTest::agent_write_forgets_the_pc_echo},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   ClipSyncTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL ClipSyncTest." + c[0] + ": " + t);
            }
        }
        System.out.println("ClipSyncTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
