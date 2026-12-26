package dev.lantern.helper;

import java.io.File;
import java.nio.file.Files;
import java.util.ArrayList;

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
