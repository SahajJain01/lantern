package dev.lantern.companion;

/**
 * Host-JVM tests for {@link NotifGate}: forwarding is allowed only on the current link, and only
 * after that link's own {@code notif_sync}.
 */
public final class NotifGateTest {
    static void dropsUntilSyncedForThisLink() {
        NotifGate g = new NotifGate();
        check(!g.allowed(), "no link: closed");
        eq(null, g.syncedLink(), "no synced link");
        Object a = new Object();
        g.synced(a); // a sync for a link that isn't up does nothing
        check(!g.allowed(), "sync before the link is up: closed");
        g.linkUp(a);
        check(!g.allowed(), "link up but unsynced: closed");
        g.synced(new Object());
        check(!g.allowed(), "another link's sync: closed");
        g.synced(a);
        check(g.allowed(), "this link synced: open");
        eq(a, g.syncedLink(), "the synced link");
        g.linkDown(a);
        check(!g.allowed(), "link down: closed");
        eq(null, g.syncedLink(), "nothing after link down");
    }

    static void newLinkNeedsItsOwnSync() {
        NotifGate g = new NotifGate();
        Object a = new Object();
        Object b = new Object();
        g.linkUp(a);
        g.synced(a);
        check(g.allowed(), "a synced");
        g.linkUp(b); // b replaces a before a's finally runs
        check(!g.allowed(), "b is unsynced: closed");
        eq(null, g.syncedLink(), "a's sync does not carry over");
        g.synced(a);
        check(!g.allowed(), "a late sync from the old link: still closed");
        g.synced(b);
        check(g.allowed(), "b synced");
        eq(b, g.syncedLink(), "b is the target");
    }

    static void oldLinkDownDoesNotCloseTheNewOne() {
        NotifGate g = new NotifGate();
        Object a = new Object();
        Object b = new Object();
        g.linkUp(a);
        g.synced(a);
        g.linkUp(b);
        g.synced(b);
        g.linkDown(a); // the replaced link's finally runs late
        check(g.allowed(), "b stays open");
        eq(b, g.syncedLink(), "b stays the target");
        g.linkDown(b);
        check(!g.allowed(), "b down: closed");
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
            {"dropsUntilSyncedForThisLink", (Case) NotifGateTest::dropsUntilSyncedForThisLink},
            {"newLinkNeedsItsOwnSync", (Case) NotifGateTest::newLinkNeedsItsOwnSync},
            {"oldLinkDownDoesNotCloseTheNewOne", (Case) NotifGateTest::oldLinkDownDoesNotCloseTheNewOne},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   NotifGateTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL NotifGateTest." + c[0] + ": " + t);
            }
        }
        System.out.println("NotifGateTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
