package dev.lantern.helper;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.UnaryOperator;

/**
 * Host-JVM tests for {@link Session} and {@link Cleanup}'s journal logic. Uses fake settings and
 * power backends; Android classes must never be loaded here.
 */
public final class SessionTest {
    private static final String NS = "global";
    private static final String KEY = "stay_on_while_plugged_in";

    /** In-memory settings; absent keys are simply missing from the map. Records every write. */
    static class FakeSettings implements SettingsBackend {
        final Map<String, String> values = new HashMap<>();
        final List<String> writes = new ArrayList<>();
        /** Every {@link #settle} wait asked for; recorded only (no sleep, not a write). */
        final List<Long> settles = new ArrayList<>();
        /**
         * Null: a select lands as asked. Else the id that becomes the default for the asked one
         * ({@code null}: no change), e.g. a keyboard that hands the role back.
         */
        UnaryOperator<String> onSelect;

        @Override
        public String get(String ns, String key) {
            return values.get(ns + "/" + key);
        }

        @Override
        public void put(String ns, String key, String v) {
            writes.add("put " + ns + "/" + key + "=" + v);
            values.put(ns + "/" + key, v);
        }

        @Override
        public void delete(String ns, String key) {
            writes.add("delete " + ns + "/" + key);
            values.remove(ns + "/" + key);
        }

        @Override
        public void selectIme(String id) {
            writes.add("selectIme " + id);
            String now = onSelect == null ? id : onSelect.apply(id);
            if (now != null) {
                values.put("secure/default_input_method", now);
            }
        }

        @Override
        public void settle(long ms) {
            settles.add(ms);
        }

        /** What {@code ime reset} selects (null: nothing). */
        String resetPicks = "l/.Default";

        @Override
        public void resetIme() {
            writes.add("resetIme");
            if (resetPicks == null) {
                values.remove("secure/default_input_method");
            } else {
                values.put("secure/default_input_method", resetPicks);
            }
        }
    }

    static final class FakePower implements Power {
        final List<String> calls = new ArrayList<>();

        @Override
        public void wake() {
            calls.add("wake");
        }

        @Override
        public void setPanel(boolean on) {
            calls.add("panel(" + on + ")");
        }
    }

    /** Calls the production default, not FakeSettings' recording override. */
    static void settlePreservesInterruptStatus() {
        SettingsBackend s = new SettingsBackend() {
            @Override
            public String get(String ns, String key) { throw new AssertionError("unexpected get"); }
            @Override
            public void put(String ns, String key, String v) { throw new AssertionError("unexpected put"); }
            @Override
            public void delete(String ns, String key) { throw new AssertionError("unexpected delete"); }
            @Override
            public void selectIme(String id) { throw new AssertionError("unexpected selectIme"); }
            @Override
            public void resetIme() { throw new AssertionError("unexpected resetIme"); }
        };
        try {
            Thread.currentThread().interrupt();
            s.settle(500); // Pre-interrupted: Thread.sleep throws without a timed wait.
            check(Thread.currentThread().isInterrupted(), "settle must restore the interrupt flag");
        } finally {
            Thread.interrupted(); // Never leak an interrupt into later plain-main cases.
        }
    }

    /** Sleeping would consume the flag; the fake must record without waiting or writing. */
    static void fakeSettleRecordsWithoutSleepingOrWriting() {
        FakeSettings s = new FakeSettings();
        try {
            Thread.currentThread().interrupt();
            s.settle(500);
            eq(java.util.Arrays.asList(500L), s.settles, "settle recorded");
            eq(java.util.Collections.emptyList(), s.writes, "settle is not a settings write");
            check(s.values.isEmpty(), "settle changes no settings");
            check(Thread.currentThread().isInterrupted(), "fake must not consume interrupt by sleeping");
        } finally {
            Thread.interrupted();
        }
    }

    static void restoresExistingValue() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "15");
        FakePower p = new FakePower();
        Session session = Session.start(s, p);
        eq("7", s.get(NS, KEY), "value during session");
        session.close();
        eq("15", s.get(NS, KEY), "value after close");
    }

    static void deletesOriginallyAbsentKey() throws Exception {
        FakeSettings s = new FakeSettings();
        FakePower p = new FakePower();
        Session session = Session.start(s, p);
        eq("7", s.get(NS, KEY), "value during session");
        session.close();
        check(!s.values.containsKey(NS + "/" + KEY), "key absent after close, got " + s.values);
        for (String w : s.writes) {
            check(!w.endsWith("=null"), "wrote literal null: " + w);
        }
        check(s.writes.contains("delete " + NS + "/" + KEY), "deleted, writes=" + s.writes);
    }

    static void closeIsIdempotent() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "15");
        FakePower p = new FakePower();
        Session session = Session.start(s, p);
        session.close();
        int writes = s.writes.size();
        int calls = p.calls.size();
        s.values.put(NS + "/" + KEY, "3"); // changed by someone else after close
        session.close();
        eq(writes, s.writes.size(), "no settings writes on second close");
        eq(calls, p.calls.size(), "no power calls on second close");
        eq("3", s.get(NS, KEY), "second close leaves value alone");
    }

    static void panelTurnedOnAtClose() throws Exception {
        FakeSettings s = new FakeSettings();
        FakePower p = new FakePower();
        Session session = Session.start(s, p);
        eq("[wake, panel(false)]", p.calls.toString(), "power calls after start");
        session.close();
        eq("[wake, panel(false), panel(true)]", p.calls.toString(), "power calls after close");
    }

    static void panelLeftOnWithoutScreenOff() throws Exception {
        FakeSettings s = new FakeSettings();
        FakePower p = new FakePower();
        Session.Guard noGuard = new Session.Guard() {
            @Override
            public void arm(String journalJson) {
            }

            @Override
            public void disarm() {
            }
        };
        Session session = Session.start(s, p, noGuard, JournalStore.none(),
            java.util.Collections.singletonList(Session.STAY_ON), false);
        eq("[wake]", p.calls.toString(), "woken, panel untouched");
        eq("7", s.get(NS, KEY), "stay-awake still set");
        eq(false, session.panelOff(), "panel not held off");
        session.panelOffAgain();
        eq("[wake]", p.calls.toString(), "the unlock never turns it off");
        session.close();
        eq("[wake]", p.calls.toString(), "close touches no panel it never turned off");
    }

    /** The unlock's panel-off goes through the live session only: never after close's panel-on. */
    static void panelOffAgainOnlyWhileLive() throws Exception {
        FakeSettings s = new FakeSettings();
        FakePower p = new FakePower();
        Session session = Session.start(s, p);
        eq(true, session.panelOff(), "panel held off while live");
        session.panelOffAgain();
        eq("[wake, panel(false), panel(false)]", p.calls.toString(), "back off while live");
        session.close();
        eq(false, session.panelOff(), "not after close");
        session.panelOffAgain();
        eq("[wake, panel(false), panel(false), panel(true)]", p.calls.toString(), "close's panel-on stands");
    }

    static void journalJsonRoundTrip() throws Exception {
        for (String orig : new String[] {"15", null, "a \"quoted\" \\ value"}) {
            FakeSettings s = new FakeSettings();
            if (orig != null) {
                s.values.put(NS + "/" + KEY, orig);
            }
            List<String> armed = new ArrayList<>();
            Session session = Session.start(s, new FakePower(), new Session.Guard() {
                @Override
                public void arm(String journalJson) {
                    armed.add(journalJson);
                }

                @Override
                public void disarm() {
                    armed.add("disarm");
                }
            });
            eq(1, armed.size(), "guard armed once before close");
            Journal j = Journal.parse(armed.get(0));
            eq(1, j.entries().size(), "one entry");
            Journal.Entry entry = j.entries().get(0);
            eq(NS, entry.ns, "ns");
            eq(KEY, entry.key, "key");
            eq(orig, entry.orig, "orig");
            eq("7", entry.set, "set");
            eq(session.journal().toJson(), armed.get(0), "journal json");

            // Cleanup applying that journal (parent died) restores the original and the panel.
            FakePower cp = new FakePower();
            Cleanup.apply(j, s, cp, msg -> { });
            eq(orig, s.get(NS, KEY), "cleanup restored orig");
            eq("[panel(true)]", cp.calls.toString(), "cleanup panel");
            session.close();
            eq("disarm", armed.get(armed.size() - 1), "guard disarmed on close");
        }
    }

    static void guardArmedBeforeAnyChange() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "15");
        FakePower p = new FakePower();
        List<String> seen = new ArrayList<>();
        Session.start(s, p, new Session.Guard() {
            @Override
            public void arm(String journalJson) {
                seen.add(s.get(NS, KEY) + " " + p.calls);
            }

            @Override
            public void disarm() {
            }
        }).close();
        eq("[15 []]", seen.toString(), "state when guard armed");
    }

    /**
     * A session with screen_off=false never turned the panel off, so its Cleanup (helper death)
     * must not turn it on: the guard tells the child, and the child's restore leaves the panel.
     */
    static void cleanupLeavesPanelTheSessionLeftOn() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "15");
        FakePower p = new FakePower();
        FakeChild child = new FakeChild();
        child.say("ready\n");
        Session session = Session.start(s, p, fakeGuard(child, 3000, false), JournalStore.none(),
            java.util.Collections.singletonList(Session.STAY_ON), false);
        eq(5, child.command.size(), "journal plus the leave-panel flag: " + child.command);
        eq(session.journal().toJson(), child.command.get(3), "journal passed as arg");
        eq(Cleanup.LEAVE_PANEL, child.command.get(4), "leave-panel flag");
        eq(Boolean.FALSE, Cleanup.restoresPanel(child.command.subList(3, 5).toArray(new String[0])),
            "the child reads it as: leave the panel");

        // The helper dies: Cleanup restores the setting and makes no power call.
        FakePower cp = new FakePower();
        Cleanup.apply(session.journal(), s, cp, JournalStore.none(), msg -> { }, false);
        eq("15", s.get(NS, KEY), "setting restored");
        eq("[]", cp.calls.toString(), "panel left alone");
        session.close();
    }

    /** The default guard (screen_off=true) keeps the old command line, and Cleanup turns the panel on. */
    static void cleanupRestoresPanelTheSessionTurnedOff() throws Exception {
        FakeChild child = new FakeChild();
        child.say("ready\n");
        FakeSettings s = new FakeSettings();
        Session session = Session.start(s, new FakePower(), fakeGuard(child, 3000, true));
        eq(4, child.command.size(), "no flag: " + child.command);
        eq(Boolean.TRUE, Cleanup.restoresPanel(new String[] {child.command.get(3)}), "panel restored");
        FakePower cp = new FakePower();
        Cleanup.apply(session.journal(), s, cp, JournalStore.none(), msg -> { }, true);
        eq("[panel(true)]", cp.calls.toString(), "panel on");
        session.close();
        eq(null, Cleanup.restoresPanel(new String[0]), "no journal: usage");
        eq(null, Cleanup.restoresPanel(new String[] {"{}", "--bogus"}), "unknown flag: usage");
        eq(null, Cleanup.restoresPanel(new String[] {"{}", Cleanup.LEAVE_PANEL, "x"}), "extra arg: usage");
    }

    static void cleanupSkipsAfterDone() throws Exception {
        eq(true, Cleanup.shouldRestore(new java.io.ByteArrayInputStream(new byte[0])), "EOF restores");
        eq(true, Cleanup.shouldRestore(new java.io.ByteArrayInputStream("noise\n".getBytes())), "garbage restores");
        eq(false, Cleanup.shouldRestore(new java.io.ByteArrayInputStream("done\n".getBytes())), "done skips");
    }

    /** Stand-in for the Cleanup child: stdout is whatever the test feeds it; records stdin. */
    static final class FakeChild extends Process {
        final java.io.PipedOutputStream stdoutFeed = new java.io.PipedOutputStream();
        final java.io.PipedInputStream stdout;
        final java.io.ByteArrayOutputStream stdin = new java.io.ByteArrayOutputStream();
        volatile boolean destroyed;
        final List<String> command = new ArrayList<>();

        FakeChild() throws java.io.IOException {
            stdout = new java.io.PipedInputStream(stdoutFeed);
        }

        void say(String s) throws java.io.IOException {
            stdoutFeed.write(s.getBytes(java.nio.charset.StandardCharsets.UTF_8));
            stdoutFeed.flush();
        }

        @Override
        public java.io.OutputStream getOutputStream() {
            return stdin;
        }

        @Override
        public java.io.InputStream getInputStream() {
            return stdout;
        }

        @Override
        public java.io.InputStream getErrorStream() {
            return new java.io.ByteArrayInputStream(new byte[0]);
        }

        @Override
        public int waitFor() {
            return 0;
        }

        @Override
        public int exitValue() {
            return 0;
        }

        @Override
        public void destroy() {
            destroyed = true;
            try {
                stdoutFeed.close();
            } catch (java.io.IOException ignored) {
            }
        }

        @Override
        public Process destroyForcibly() {
            destroy();
            return this;
        }

        @Override
        public boolean isAlive() {
            return !destroyed;
        }
    }

    static Cleanup.ProcessGuard fakeGuard(FakeChild child, long timeoutMs) {
        return fakeGuard(child, timeoutMs, true);
    }

    static Cleanup.ProcessGuard fakeGuard(FakeChild child, long timeoutMs, boolean restorePanel) {
        return new Cleanup.ProcessGuard((cmd, cp) -> {
            child.command.addAll(cmd);
            return child;
        }, "/data/local/tmp/x.jar", timeoutMs, restorePanel, msg -> { });
    }

    static void armFailsWithoutReady() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "15");
        FakePower p = new FakePower();
        FakeChild child = new FakeChild(); // never says ready
        long t0 = System.nanoTime();
        Throwable thrown = null;
        try {
            Session.start(s, p, fakeGuard(child, 300));
        } catch (RuntimeException e) {
            thrown = e;
        }
        long ms = (System.nanoTime() - t0) / 1_000_000;
        check(thrown != null, "start must throw when Cleanup never says ready");
        check(ms >= 250 && ms < 2000, "threw after the timeout, took " + ms + " ms");
        check(child.destroyed, "silent child killed");
        eq("15", s.get(NS, KEY), "value untouched");
        eq("[]", s.writes.toString(), "no settings writes");
        eq("[]", p.calls.toString(), "no power calls");
    }

    static void armFailsWhenChildDiesBeforeReady() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "15");
        FakePower p = new FakePower();
        FakeChild child = new FakeChild();
        child.stdoutFeed.close(); // died during startup: EOF, no ready
        long t0 = System.nanoTime();
        Throwable thrown = null;
        try {
            Session.start(s, p, fakeGuard(child, 3000));
        } catch (RuntimeException e) {
            thrown = e;
        }
        long ms = (System.nanoTime() - t0) / 1_000_000;
        check(thrown != null, "start must throw when Cleanup exits before ready");
        check(ms < 1000, "EOF fails fast, took " + ms + " ms");
        eq("[]", s.writes.toString(), "no settings writes");
        eq("[]", p.calls.toString(), "no power calls");
    }

    static void armProceedsAfterReady() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "15");
        FakePower p = new FakePower();
        FakeChild child = new FakeChild();
        child.say("ready\n");
        Session session = Session.start(s, p, fakeGuard(child, 3000));
        eq("7", s.get(NS, KEY), "value during session");
        check(!child.destroyed, "ready child left running");
        eq("app_process", child.command.get(0), "launches app_process");
        eq(Cleanup.class.getName(), child.command.get(2), "launches Cleanup");
        eq(session.journal().toJson(), child.command.get(3), "journal passed as arg");
        session.close();
        eq("done\n", child.stdin.toString("UTF-8"), "disarm writes done");
        eq("15", s.get(NS, KEY), "value after close");
    }


    /** Several changes: journal (all entries) armed before the first apply, then list order, wake, panel. */
    static void changesAppliedInOrderAfterArm() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "15");
        s.values.put("secure/default_input_method", "latin/.Ime");
        FakePower p = new FakePower();
        List<String> order = new ArrayList<>();
        Session session = Session.start(s, new Power() {
            @Override
            public void wake() {
                order.add("wake writes=" + s.writes.size());
            }

            @Override
            public void setPanel(boolean on) {
                order.add("panel(" + on + ")");
            }
        }, new Session.Guard() {
            @Override
            public void arm(String journalJson) {
                order.add("arm writes=" + s.writes.size() + " " + journalJson);
            }

            @Override
            public void disarm() {
                order.add("disarm");
            }
        }, JournalStore.none(), java.util.Arrays.asList(Session.STAY_ON,
            Change.setting("global", "absent_key", cur -> cur == null ? "1" : cur + "1"),
            Change.ime("lantern/.Ime")));
        eq("[put global/stay_on_while_plugged_in=7, put global/absent_key=1, selectIme lantern/.Ime]",
            s.writes.toString(), "applied in list order, IME via selectIme");
        eq("arm writes=0 {\"v\":2,\"entries\":["
            + "{\"ns\":\"global\",\"key\":\"stay_on_while_plugged_in\",\"orig\":\"15\",\"set\":\"7\"},"
            + "{\"ns\":\"global\",\"key\":\"absent_key\",\"orig\":null,\"set\":\"1\"},"
            + "{\"ns\":\"secure\",\"key\":\"default_input_method\",\"orig\":\"latin/.Ime\","
            + "\"set\":\"lantern/.Ime\"}]}", order.get(0), "whole journal armed before any write");
        eq("wake writes=3", order.get(1), "wake after every change");
        eq("panel(false)", order.get(2), "panel off last");
        session.close();
        eq("[put global/stay_on_while_plugged_in=7, put global/absent_key=1, selectIme lantern/.Ime,"
            + " selectIme latin/.Ime, delete global/absent_key, put global/stay_on_while_plugged_in=15]",
            s.writes.toString(), "restored in reverse order");
        eq("disarm", order.get(order.size() - 1), "disarmed");
    }

    /** The user changed a setting during the session: close leaves it, still disarms cleanly. */
    static void closeLeavesValueChangedDuringSession() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "15");
        Session session = Session.start(s, new FakePower());
        s.values.put(NS + "/" + KEY, "3");
        session.close();
        eq("3", s.get(NS, KEY), "user's value kept");
    }

    static final String ID = "dev.lantern.companion/.LanternIme";
    static final String ENABLED = "secure/enabled_input_methods";
    static final String DEFAULT_IME = "secure/default_input_method";

    /**
     * A phone left with the Lantern keyboard enabled and selected (an unrestored older session):
     * neither becomes the journaled original, so close never puts it back.
     */
    static void poisonedOriginalsAreCleanedWhenJournaled() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(ENABLED, "l/.Latin:" + ID);
        s.values.put(DEFAULT_IME, ID);
        Session session = Session.start(s, new FakePower(), NO_GUARD_T, JournalStore.none(), ImeSetup.changes());
        Journal j = session.journal();
        eq(new Journal.Entry("secure", "enabled_input_methods", "l/.Latin", "l/.Latin:" + ID),
            j.find("secure", "enabled_input_methods"), "enabled entry");
        eq(new Journal.Entry("secure", "default_input_method", "l/.Latin", ID),
            j.find("secure", "default_input_method"), "IME entry");
        session.close();
        eq("l/.Latin", s.get("secure", "enabled_input_methods"), "enabled list without Lantern");
        eq("l/.Latin", s.get("secure", "default_input_method"), "a real keyboard selected");
        check(s.writes.contains("selectIme l/.Latin"), "selected via selectIme: " + s.writes);
    }

    /** Lantern left as the only keyboard: the IME original is journaled absent, restore deletes it. */
    static void onlyLanternEnabledJournalsAbsentIme() throws Exception {
        FakeSettings s = new FakeSettings();
        s.values.put(ENABLED, ID);
        s.values.put(DEFAULT_IME, ID);
        Session session = Session.start(s, new FakePower(), NO_GUARD_T, JournalStore.none(), ImeSetup.changes());
        Journal j = session.journal();
        eq(new Journal.Entry("secure", "enabled_input_methods", null, ID),
            j.find("secure", "enabled_input_methods"), "enabled entry");
        eq(new Journal.Entry("secure", "default_input_method", null, ID),
            j.find("secure", "default_input_method"), "IME entry: absent");
        eq("", ImeSetup.prevIme(j), "no watchdog target");
        int mark = s.writes.size();
        session.close();
        check(!s.values.containsKey(ENABLED), "enabled deleted: " + s.values);
        List<String> restore = s.writes.subList(mark, s.writes.size());
        check(restore.contains("delete " + DEFAULT_IME), "ime deleted: " + s.writes);
        eq("resetIme", restore.get(restore.size() - 1), "ime reset last, so Android picks a keyboard now");
        eq("l/.Default", s.values.get(DEFAULT_IME), "Android's pick");
        check(!restore.contains("selectIme " + ID), "the restore never selects Lantern: " + s.writes);
    }

    /** A persisted journal from an older helper, holding Lantern's IME as orig, is cleaned on recovery. */
    static void recoveredPoisonedJournalIsCleaned() throws Exception {
        java.io.File dir = JournalStoreTest.tempDir();
        JournalStore st = JournalStoreTest.store(dir, new ArrayList<>());
        st.save(new Journal(java.util.Arrays.asList(
            new Journal.Entry(NS, KEY, "15", "7"),
            new Journal.Entry("secure", "enabled_input_methods", "l/.L:" + ID, "l/.L:" + ID),
            new Journal.Entry("secure", "default_input_method", ID, ID))));
        FakeSettings s = new FakeSettings();
        s.values.put(NS + "/" + KEY, "7");
        s.values.put(ENABLED, "l/.L:" + ID);
        s.values.put(DEFAULT_IME, ID);
        List<Change> changes = new ArrayList<>();
        changes.add(Session.STAY_ON);
        changes.addAll(ImeSetup.changes());
        Session session = Session.start(s, new FakePower(), NO_GUARD_T, st, changes);
        Journal j = session.journal();
        eq("15", j.find(NS, KEY).orig, "stay-awake original carried over");
        eq("l/.L", j.find("secure", "enabled_input_methods").orig, "enabled original cleaned");
        eq("l/.L", j.find("secure", "default_input_method").orig, "IME original cleaned");
        eq(j.entries(), st.load().entries(), "the persisted journal is the cleaned one");
        session.close();
        eq("l/.L", s.get("secure", "enabled_input_methods"), "enabled restored without Lantern");
        eq("l/.L", s.get("secure", "default_input_method"), "keyboard restored");
        eq("15", s.get(NS, KEY), "stay-awake restored");
    }

    static final Session.Guard NO_GUARD_T = new Session.Guard() {
        @Override
        public void arm(String journalJson) {
        }

        @Override
        public void disarm() {
        }
    };

    private static void check(boolean ok, String what) {
        if (!ok) {
            throw new AssertionError(what);
        }
    }

    private static void eq(Object want, Object got, String what) {
        if (want == null ? got != null : !want.equals(got)) {
            throw new AssertionError(what + ": want " + want + ", got " + got);
        }
    }

    interface Case {
        void run() throws Exception;
    }

    public static void main(String[] args) {
        Object[][] cases = {
            {"settlePreservesInterruptStatus", (Case) SessionTest::settlePreservesInterruptStatus},
            {"fakeSettleRecordsWithoutSleepingOrWriting", (Case) SessionTest::fakeSettleRecordsWithoutSleepingOrWriting},
            {"restoresExistingValue", (Case) SessionTest::restoresExistingValue},
            {"deletesOriginallyAbsentKey", (Case) SessionTest::deletesOriginallyAbsentKey},
            {"closeIsIdempotent", (Case) SessionTest::closeIsIdempotent},
            {"panelTurnedOnAtClose", (Case) SessionTest::panelTurnedOnAtClose},
            {"panelOffAgainOnlyWhileLive", (Case) SessionTest::panelOffAgainOnlyWhileLive},
            {"panelLeftOnWithoutScreenOff", (Case) SessionTest::panelLeftOnWithoutScreenOff},
            {"journalJsonRoundTrip", (Case) SessionTest::journalJsonRoundTrip},
            {"guardArmedBeforeAnyChange", (Case) SessionTest::guardArmedBeforeAnyChange},
            {"cleanupSkipsAfterDone", (Case) SessionTest::cleanupSkipsAfterDone},
            {"armFailsWithoutReady", (Case) SessionTest::armFailsWithoutReady},
            {"armFailsWhenChildDiesBeforeReady", (Case) SessionTest::armFailsWhenChildDiesBeforeReady},
            {"armProceedsAfterReady", (Case) SessionTest::armProceedsAfterReady},
            {"cleanupLeavesPanelTheSessionLeftOn", (Case) SessionTest::cleanupLeavesPanelTheSessionLeftOn},
            {"cleanupRestoresPanelTheSessionTurnedOff", (Case) SessionTest::cleanupRestoresPanelTheSessionTurnedOff},
            {"changesAppliedInOrderAfterArm", (Case) SessionTest::changesAppliedInOrderAfterArm},
            {"closeLeavesValueChangedDuringSession", (Case) SessionTest::closeLeavesValueChangedDuringSession},
            {"poisonedOriginalsAreCleanedWhenJournaled", (Case) SessionTest::poisonedOriginalsAreCleanedWhenJournaled},
            {"recoveredPoisonedJournalIsCleaned", (Case) SessionTest::recoveredPoisonedJournalIsCleaned},
            {"onlyLanternEnabledJournalsAbsentIme", (Case) SessionTest::onlyLanternEnabledJournalsAbsentIme},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   SessionTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL SessionTest." + c[0] + ": " + t);
            }
        }
        System.out.println("SessionTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
