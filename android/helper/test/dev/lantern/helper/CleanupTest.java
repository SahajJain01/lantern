package dev.lantern.helper;

import java.io.File;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;

/** Host-JVM tests for {@link Cleanup}'s undo-setup ({@code --forget}). */
public final class CleanupTest {
    /** A failed restore throws and deletes nothing, so a retry still has the journal and the jar. */
    static void forgetKeepsFilesWhenRestoreThrows() throws Exception {
        File dir = JournalStoreTest.tempDir();
        JournalStore st = JournalStoreTest.store(dir, new ArrayList<>());
        st.save(JournalStoreTest.stayOn("15"));
        File jar = new File(dir, "lantern-helper-x.jar");
        Files.write(jar.toPath(), new byte[] {1});
        SessionTest.FakeSettings s = new SessionTest.FakeSettings() {
            @Override
            public void put(String ns, String key, String v) {
                throw new IllegalStateException("settings put failed");
            }
        };
        s.values.put("global/stay_on_while_plugged_in", "7");
        try {
            Cleanup.forget(st, s, dir, msg -> { });
            throw new AssertionError("forget swallowed the failed restore");
        } catch (IllegalStateException expected) {
            eq("settings put failed", expected.getMessage(), "the restore's failure");
        }
        check(jar.exists(), "the helper jar survives");
        check(new File(dir, "lantern-session.json").exists(), "the journal survives");
        check(st.load() != null, "and still loads");
    }

    /** The pseudo-keyboard hands the role back during Cleanup's restore: it is selected again. */
    static void cleanupSelectsAgainAfterAHandBack() throws Exception {
        File dir = JournalStoreTest.tempDir();
        JournalStore st = JournalStoreTest.store(dir, new ArrayList<>());
        Journal j = JournalTest.two("p/.Pseudo:v/.Voice:g/.G");
        st.save(j);
        SessionTest.FakeSettings s = new SessionTest.FakeSettings();
        JournalTest.phone(s, "p/.Pseudo:v/.Voice:g/.G");
        JournalTest.handBack(s);
        List<String> log = new ArrayList<>();
        Cleanup.apply(j, s, new SessionTest.FakePower(), st, log::add);
        eq("p/.Pseudo", s.get("secure", "default_input_method"), "default");
        eq(null, st.load(), "store cleared");
        check(log.contains("cleanup: journal restored"), "log: " + log);
    }

    /** A persistent Lantern selection must not acknowledge or discard the recovery journal. */
    static void cleanupKeepsStoreWhenLanternStaysSelected() throws Exception {
        File dir = JournalStoreTest.tempDir();
        JournalStore st = JournalStoreTest.store(dir, new ArrayList<>());
        Journal j = JournalTest.two("p/.Pseudo:g/.G");
        st.save(j);
        SessionTest.FakeSettings s = new SessionTest.FakeSettings() {
            @Override
            public void delete(String ns, String key) {
                if (ns.equals("secure") && key.equals("default_input_method")) {
                    writes.add("delete secure/default_input_method");
                    return; // Android refuses the last-resort removal.
                }
                super.delete(ns, key);
            }
        };
        JournalTest.phone(s, "p/.Pseudo:g/.G");
        s.onSelect = id -> null;
        List<String> log = new ArrayList<>();
        try {
            Cleanup.apply(j, s, new SessionTest.FakePower(), st, log::add);
            throw new AssertionError("cleanup returned with Lantern's keyboard selected");
        } catch (IllegalStateException expected) {
            check(String.valueOf(expected.getMessage()).contains("the Lantern keyboard is still selected"),
                "message: " + expected.getMessage());
        }
        eq(JournalTest.ID, s.get("secure", "default_input_method"), "persistent selected Lantern");
        eq("p/.Pseudo:g/.G", s.get("secure", "enabled_input_methods"), "enabled list restored");
        Journal retained = st.load();
        check(retained != null, "store retained for retry");
        eq(j.entries(), retained.entries(), "complete journal retained");
        check(!log.contains("cleanup: journal restored"), "no false success: " + log);

        // A subsequent cleanup can recover the interrupted state and only then clear the store.
        s.onSelect = null;
        Cleanup.apply(retained, s, new SessionTest.FakePower(), st, log::add);
        eq("p/.Pseudo", s.get("secure", "default_input_method"), "retry restores keyboard");
        eq(null, st.load(), "successful retry clears store");
        check(log.contains("cleanup: journal restored"), "retry logged success: " + log);
    }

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
            {"forgetKeepsFilesWhenRestoreThrows", (Case) CleanupTest::forgetKeepsFilesWhenRestoreThrows},
            {"cleanupSelectsAgainAfterAHandBack", (Case) CleanupTest::cleanupSelectsAgainAfterAHandBack},
            {"cleanupKeepsStoreWhenLanternStaysSelected", (Case) CleanupTest::cleanupKeepsStoreWhenLanternStaysSelected},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   CleanupTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL CleanupTest." + c[0] + ": " + t);
            }
        }
        System.out.println("CleanupTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
