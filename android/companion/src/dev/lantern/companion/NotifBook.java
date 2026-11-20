package dev.lantern.companion;

import dev.lantern.helper.Msg;

/**
 * The link-scoped state behind forwarding: the {@link NotifGate} and the key table, kept in step.
 * The table (titles, texts and PendingIntents of what was forwarded) lives only as long as the
 * current link: a new link starts empty and the current link's loss empties it (R10 M1). A key
 * evicted at the cap is removed on the PC too (R10 M2). Pure (host-JVM tested); thread-safe.
 */
final class NotifBook<T> {
    /** Where a message for a link goes ({@link Notifs}' sender queue on the phone). */
    interface Sink {
        void send(Object link, Msg m);
    }

    final NotifGate gate = new NotifGate();
    final NotifTable<T> table;

    NotifBook(int cap) {
        table = new NotifTable<>(cap);
    }

    /** A new link is up (after its handshake): an empty table, the gate on it, unsynced. */
    synchronized void linkUp(Object link) {
        table.clear();
        gate.linkUp(link);
    }

    /**
     * {@code link} ended. If it was the current link, the gate closes and every key is forgotten
     * (returns true); a replaced link's late loss changes nothing (false).
     */
    synchronized boolean linkDown(Object link) {
        if (!gate.linkDown(link)) {
            return false;
        }
        table.clear();
        return true;
    }

    /**
     * The notification listener disconnected (access removed on the phone, or the system
     * unbound it). Android replays nothing across a rebind, so every key is forgotten now
     * (titles, texts and PendingIntents with it), and a synced link is told
     * {@code notif_ready{ok:false}} through {@code sink} (lanternd then closes what it showed).
     * The gate stays as it is: the listener's reconnect says ready again on the same link.
     * Returns whether a synced link was told.
     */
    synchronized boolean listenerLost(Sink sink) {
        table.clear();
        Object link = gate.syncedLink();
        if (link == null) {
            return false;
        }
        sink.send(link, NotifRules.ready(false));
        return true;
    }

    /**
     * Tracks {@code v} under {@code key} for {@code link}. A key evicted at the cap gets its
     * {@code notif_removed} on {@code link} through {@code sink}. Returns whether {@code key} was
     * already tracked (an update).
     */
    synchronized boolean track(Object link, String key, T v, Sink sink) {
        boolean tracked = table.contains(key);
        String evicted = table.put(key, v);
        if (evicted != null) {
            sink.send(link, NotifRules.removed(evicted));
        }
        return tracked;
    }

    /** What a {@code notif_open} for {@code key} reaches: the tracked value while a synced link exists, else null. */
    synchronized T open(String key) {
        return key != null && gate.allowed() ? table.get(key) : null;
    }
}
