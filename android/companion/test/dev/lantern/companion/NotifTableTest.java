package dev.lantern.companion;

/** Host-JVM tests for {@link NotifTable}: bounded, newest-last, oldest dropped first. */
public final class NotifTableTest {
    static void evictsOldestPastCap() {
        NotifTable<String> t = new NotifTable<>(3);
        t.put("a", "A");
        t.put("b", "B");
        t.put("c", "C");
        eq(3, t.size(), "full");
        t.put("d", "D");
        eq(3, t.size(), "still at cap");
        check(!t.contains("a"), "the oldest went");
        eq(null, t.get("a"), "a is gone");
        eq("B", t.get("b"), "b stays");
        eq("D", t.get("d"), "d is in");
        eq(256, NotifTable.CAP, "CAP");
        NotifTable<Integer> big = new NotifTable<>(NotifTable.CAP);
        for (int i = 0; i < 300; i++) {
            big.put("k" + i, i);
        }
        eq(256, big.size(), "256 at most");
        check(!big.contains("k43") && big.contains("k44") && big.contains("k299"), "the 44 oldest dropped");
    }

    static void replaceKeepsOneEntryAndIsNewest() {
        NotifTable<String> t = new NotifTable<>(3);
        t.put("a", "A");
        t.put("b", "B");
        t.put("c", "C");
        t.put("a", "A2"); // a is now the newest
        eq(3, t.size(), "one entry per key");
        eq("A2", t.get("a"), "replaced value");
        t.put("d", "D"); // drops b, the oldest now
        check(t.contains("a"), "the replaced entry survived as newest");
        check(!t.contains("b"), "b was the oldest");
        check(t.contains("c") && t.contains("d"), "c and d stay");
    }

    static void removeForgets() {
        NotifTable<String> t = new NotifTable<>(3);
        t.put("a", "A");
        t.put("b", "B");
        eq("A", t.remove("a"), "remove returns the value");
        eq(null, t.remove("a"), "second remove: nothing");
        check(!t.contains("a"), "forgotten");
        eq(1, t.size(), "size");
        eq(null, t.remove("zz"), "unknown key");
        t.clear();
        eq(0, t.size(), "clear");
        check(!t.contains("b"), "cleared");
    }

    /** R10 M2: the put that goes past the cap names the one key it dropped (the oldest). */
    static void putReturnsTheEvictedKey() {
        NotifTable<Integer> t = new NotifTable<>(NotifTable.CAP);
        for (int i = 0; i < NotifTable.CAP; i++) {
            eq(null, t.put("k" + i, i), "no eviction below the cap (" + i + ")");
        }
        eq(null, t.put("k5", 5), "replacing a known key at the cap evicts nothing");
        eq("k0", t.put("k256", 256), "the 257th key evicts the oldest");
        eq(NotifTable.CAP, t.size(), "still at cap");
        eq("k1", t.put("k257", 257), "the next one evicts the next oldest");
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
            {"evictsOldestPastCap", (Case) NotifTableTest::evictsOldestPastCap},
            {"replaceKeepsOneEntryAndIsNewest", (Case) NotifTableTest::replaceKeepsOneEntryAndIsNewest},
            {"removeForgets", (Case) NotifTableTest::removeForgets},
            {"putReturnsTheEvictedKey", (Case) NotifTableTest::putReturnsTheEvictedKey},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   NotifTableTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL NotifTableTest." + c[0] + ": " + t);
            }
        }
        System.out.println("NotifTableTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
