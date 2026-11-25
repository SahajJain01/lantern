package dev.lantern.companion;

import dev.lantern.helper.Msg;

import java.util.ArrayList;
import java.util.List;

/**
 * Host-JVM tests for {@link NotifBook}: the key table lives only as long as the current link
 * (R10 M1), and a key evicted at the cap is removed on the PC too (R10 M2).
 */
public final class NotifBookTest {
    static String key(int i) {
        return String.format("%032x", i);
    }

    /** Records what the book sends, per link. */
    static final class Rec implements NotifBook.Sink {
        final List<Object> links = new ArrayList<>();
        final List<Msg> msgs = new ArrayList<>();

        @Override
        public void send(Object link, Msg m) {
            links.add(link);
            msgs.add(m);
        }
    }

    static void linkLossClearsTheTableAndOldKeysOpenNothing() {
        NotifBook<String> book = new NotifBook<>(NotifTable.CAP);
        Rec rec = new Rec();
        Object a = new Object();
        book.linkUp(a);
        book.gate.synced(a);
        book.track(a, key(1), "sbn-1", rec);
        book.track(a, key(2), "sbn-2", rec);
        eq("sbn-1", book.open(key(1)), "a tracked key opens while the link is synced");
        check(book.linkDown(a), "the current link's loss is reported");
        eq(0, book.table.size(), "the table is empty after link loss");
        eq(null, book.open(key(1)), "notif_open for an old key is ignored after link loss");
        Object b = new Object();
        book.linkUp(b);
        book.gate.synced(b);
        eq(null, book.open(key(2)), "an old key opens nothing on the next link either");
        eq(0, rec.msgs.size(), "nothing sent");
    }

    static void staleLinkDownKeepsTheCurrentTable() {
        NotifBook<String> book = new NotifBook<>(NotifTable.CAP);
        Rec rec = new Rec();
        Object a = new Object();
        Object b = new Object();
        book.linkUp(a);
        book.gate.synced(a);
        book.linkUp(b); // b replaces a before a's finally runs
        book.gate.synced(b);
        book.track(b, key(7), "sbn-7", rec);
        check(!book.linkDown(a), "the replaced link's loss is not the current one");
        eq(1, book.table.size(), "the current link's table stays");
        eq("sbn-7", book.open(key(7)), "and its key still opens");
    }

    static void the257thNotificationRemovesExactlyTheOldest() {
        NotifBook<String> book = new NotifBook<>(NotifTable.CAP);
        Rec rec = new Rec();
        Object a = new Object();
        book.linkUp(a);
        book.gate.synced(a);
        for (int i = 0; i < NotifTable.CAP; i++) {
            check(!book.track(a, key(i), "sbn", rec), "new key " + i);
        }
        eq(0, rec.msgs.size(), "nothing evicted up to the cap");
        check(book.track(a, key(3), "sbn-3b", rec), "an update reports the key as tracked");
        eq(0, rec.msgs.size(), "an update evicts nothing");
        book.track(a, key(NotifTable.CAP), "sbn-257", rec);
        eq(1, rec.msgs.size(), "exactly one notif_removed for the 257th");
        Msg m = rec.msgs.get(0);
        eq("notif_removed", m.t, "type");
        eq(key(0), m.fields().get("key"), "for the oldest key");
        eq(a, rec.links.get(0), "on the current link");
        eq(NotifTable.CAP, book.table.size(), "still at the cap");
    }

    /**
     * F2: the listener's loss mid-session empties the table (texts and PendingIntents with it)
     * and tells the synced link {@code notif_ready{ok:false}}; old keys then open nothing.
     */
    static void listenerLossClearsTheTableAndSaysNotReady() throws Exception {
        NotifBook<String> book = new NotifBook<>(NotifTable.CAP);
        Rec rec = new Rec();
        Object a = new Object();
        book.linkUp(a);
        book.gate.synced(a);
        book.track(a, key(1), "sbn-1", rec);
        book.track(a, key(2), "sbn-2", rec);
        check(book.listenerLost(rec), "a synced link was told");
        eq(0, book.table.size(), "the table is empty after the listener's loss");
        eq(null, book.open(key(1)), "an old key opens nothing");
        eq(1, rec.msgs.size(), "one message");
        Msg m = rec.msgs.get(0);
        eq("notif_ready", m.t, "the existing message");
        eq(Boolean.FALSE, m.fields().get("ok"), "not ready");
        eq(NotifRules.NOT_GRANTED, m.str("msg"), "the existing reason");
        eq(a, rec.links.get(0), "on the synced link");
        // The listener back: forwarding goes on on the same link with an empty table.
        check(book.gate.allowed(), "the gate stays open for the reconnect's ready");
        check(!book.track(a, key(1), "sbn-1b", rec), "a key after the gap is new");
    }

    /** F2: a loss with no synced link sends nothing (there is nobody to tell). */
    static void listenerLossWithoutASyncedLinkSendsNothing() {
        NotifBook<String> book = new NotifBook<>(NotifTable.CAP);
        Rec rec = new Rec();
        check(!book.listenerLost(rec), "no link");
        Object a = new Object();
        book.linkUp(a); // not synced yet
        check(!book.listenerLost(rec), "an unsynced link");
        eq(0, rec.msgs.size(), "nothing sent");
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
            {"linkLossClearsTheTableAndOldKeysOpenNothing",
                (Case) NotifBookTest::linkLossClearsTheTableAndOldKeysOpenNothing},
            {"staleLinkDownKeepsTheCurrentTable", (Case) NotifBookTest::staleLinkDownKeepsTheCurrentTable},
            {"the257thNotificationRemovesExactlyTheOldest",
                (Case) NotifBookTest::the257thNotificationRemovesExactlyTheOldest},
            {"listenerLossClearsTheTableAndSaysNotReady",
                (Case) NotifBookTest::listenerLossClearsTheTableAndSaysNotReady},
            {"listenerLossWithoutASyncedLinkSendsNothing",
                (Case) NotifBookTest::listenerLossWithoutASyncedLinkSendsNothing},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   NotifBookTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL NotifBookTest." + c[0] + ": " + t);
            }
        }
        System.out.println("NotifBookTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
