package dev.lantern.companion;

import android.app.Notification;
import android.os.Bundle;
import android.service.notification.NotificationListenerService;
import android.service.notification.StatusBarNotification;
import android.util.Log;

import dev.lantern.helper.Msg;

import java.security.SecureRandom;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;

/**
 * The notification listener (bound by the system only: the manifest requires
 * {@code BIND_NOTIFICATION_LISTENER_SERVICE}). It forwards a posted notification as {@code notif}
 * and its removal as {@code notif_removed}, only on the helper link whose {@code notif_sync}
 * opened {@link #GATE}, and only what {@link NotifRules#skip} lets through (spike S8).
 *
 * <p>Privacy: titles and texts are never logged; log lines carry counts, a package and a user at
 * most, and exceptions are logged by class name only. A {@code PendingIntent} is never sent from
 * here (S8: background-start rules block it silently); {@link NotifOpen} does that.
 */
public final class Notifs extends NotificationListenerService {
    static final String TAG = Link.TAG;

    /** The gate and the key table, kept in step and scoped to the current link (R10). */
    static final NotifBook<StatusBarNotification> BOOK = new NotifBook<>(NotifTable.CAP);
    /** Forwarding is allowed only on the current link after its {@code notif_sync}. */
    static final NotifGate GATE = BOOK.gate;
    /** Opaque key → the live notification, for what was forwarded on the current link. */
    static final NotifTable<StatusBarNotification> TABLE = BOOK.table;

    /** Per-process salt of the opaque keys (Decision 10). */
    private static final byte[] SALT = new byte[32];

    static {
        new SecureRandom().nextBytes(SALT);
    }

    /** Orders a gate check with the enqueue that depends on it (callbacks vs {@link #syncRequested}). */
    private static final Object LOCK = new Object();

    private static volatile boolean connected;
    private static volatile Notifs instance;

    // --- the sender: one thread for every link write, newest dropped when full ---

    static final int QUEUE = 64;

    /** A message bound to the link that was synced when it was queued. */
    private static final class Out {
        final Object link;
        final Msg msg;

        Out(Object link, Msg msg) {
            this.link = link;
            this.msg = msg;
        }
    }

    private static final BlockingQueue<Out> OUT = new ArrayBlockingQueue<>(QUEUE);
    private static boolean dropping; // guarded by LOCK: inside a stretch of dropped messages
    private static boolean senderStarted; // guarded by LOCK

    /** Queues {@code m} for {@code link}; it is written only if {@code link} is still the synced link then. */
    private static void enqueue(Object link, Msg m) {
        synchronized (LOCK) {
            if (!senderStarted) {
                Thread t = new Thread(Notifs::sendLoop, "lantern-notif");
                t.setDaemon(true);
                t.start();
                senderStarted = true;
            }
            if (OUT.offer(new Out(link, m))) {
                dropping = false;
            } else if (!dropping) {
                dropping = true; // one line per dropping stretch
                Log.w(TAG, "notif queue full (" + QUEUE + "); dropping the newest until it drains");
            }
        }
    }

    private static void sendLoop() {
        while (true) {
            Out o;
            try {
                o = OUT.take();
            } catch (InterruptedException e) {
                return;
            }
            try {
                Object link = GATE.syncedLink();
                if (link != o.link || !(link instanceof Link)) {
                    continue; // the link changed or closed since: nothing crosses to another link
                }
                ((Link) link).send(o.msg); // a write failure is logged by LinkClient (type only)
            } catch (RuntimeException e) {
                Log.w(TAG, "notif send failed: " + e.getClass().getSimpleName());
            }
        }
    }

    // --- the listener ---

    @Override
    public void onListenerConnected() {
        try {
            instance = this;
            Log.i(TAG, "notification listener connected");
            synchronized (LOCK) {
                connected = true;
                Object link = GATE.syncedLink();
                if (link != null) {
                    enqueue(link, NotifRules.ready(true));
                }
            }
        } catch (RuntimeException e) {
            Log.w(TAG, "listener connect: " + e.getClass().getSimpleName());
        }
    }

    @Override
    public void onListenerDisconnected() {
        try {
            synchronized (LOCK) {
                connected = false;
                if (instance == this) {
                    instance = null;
                }
                // F2: nothing forwarded so far can be removed or opened through this listener
                // any more: forget it and tell the synced link (lanternd closes what it showed).
                boolean told = BOOK.listenerLost(Notifs::enqueue);
                Log.i(TAG, "notification listener disconnected: key table cleared"
                    + (told ? ", link told not ready" : ""));
            }
        } catch (RuntimeException e) {
            Log.w(TAG, "listener disconnect: " + e.getClass().getSimpleName());
        }
    }

    @Override
    public void onNotificationPosted(StatusBarNotification sbn, RankingMap rankingMap) {
        try {
            posted(sbn, rankingMap);
        } catch (RuntimeException e) {
            Log.w(TAG, "notification posted: " + e.getClass().getSimpleName());
        }
    }

    private void posted(StatusBarNotification sbn, RankingMap rankingMap) {
        if (!GATE.allowed()) {
            return;
        }
        Notification n = sbn.getNotification();
        NotifRules.Facts f = facts(sbn, n, rankingMap);
        boolean testScreen = NotifRules.OWN_PKG.equals(f.pkg) && LinkReceiver.testScreenEnabled(this);
        String key = NotifRules.opaqueKey(SALT, sbn.getKey());
        synchronized (LOCK) {
            Object link = GATE.syncedLink();
            if (link == null) {
                return;
            }
            if (NotifRules.skip(f, testScreen)) {
                if (TABLE.remove(key) != null) {
                    enqueue(link, NotifRules.removed(key));
                    Log.i(TAG, "notif now filtered, removed: pkg=" + f.pkg + " user=" + f.user);
                }
                return;
            }
            // A key evicted at the cap is removed on the PC too (R10 M2).
            boolean tracked = BOOK.track(link, key, sbn, Notifs::enqueue);
            Bundle ex = n.extras;
            String title = ex == null ? null : str(ex.getCharSequence(Notification.EXTRA_TITLE));
            String text = ex == null ? null : str(ex.getCharSequence(Notification.EXTRA_TEXT));
            if ((text == null || text.isEmpty()) && ex != null) {
                text = str(ex.getCharSequence(Notification.EXTRA_BIG_TEXT));
            }
            boolean silent = tracked && (n.flags & Notification.FLAG_ONLY_ALERT_ONCE) != 0;
            enqueue(link, NotifRules.notif(key, f.pkg, f.user, title, text, n.when, silent));
            Log.i(TAG, "notif " + (tracked ? "updated" : "posted") + ": pkg=" + f.pkg + " user=" + f.user
                + " title_len=" + len(title) + " text_len=" + len(text) + (silent ? " silent" : "")
                + " tracked=" + TABLE.size());
        }
    }

    /** The filter's fields. A notification without a ranking fails the filter (not forwarded). */
    private static NotifRules.Facts facts(StatusBarNotification sbn, Notification n, RankingMap rankingMap) {
        NotifRules.Facts f = new NotifRules.Facts();
        f.ongoing = sbn.isOngoing();
        f.groupSummary = (n.flags & Notification.FLAG_GROUP_SUMMARY) != 0;
        f.localOnly = (n.flags & Notification.FLAG_LOCAL_ONLY) != 0;
        Bundle ex = n.extras;
        if (ex != null) {
            f.progressMax = ex.getInt(Notification.EXTRA_PROGRESS_MAX, 0);
            f.progressIndeterminate = ex.getBoolean(Notification.EXTRA_PROGRESS_INDETERMINATE, false);
        }
        Ranking r = new Ranking();
        if (rankingMap != null && rankingMap.getRanking(sbn.getKey(), r)) {
            f.importance = r.getImportance();
            f.suspended = r.isSuspended();
            f.matchesFilter = r.matchesInterruptionFilter();
        } else {
            f.matchesFilter = false;
        }
        // UserHandle.getIdentifier() is absent from the SDK stubs; hashCode() is the same id (S8).
        f.user = sbn.getUser().hashCode();
        f.pkg = sbn.getPackageName();
        f.channel = n.getChannelId();
        return f;
    }

    @Override
    public void onNotificationRemoved(StatusBarNotification sbn) {
        try {
            String key = NotifRules.opaqueKey(SALT, sbn.getKey());
            synchronized (LOCK) {
                if (TABLE.remove(key) == null) {
                    return;
                }
                Object link = GATE.syncedLink();
                if (link != null) {
                    enqueue(link, NotifRules.removed(key));
                }
                Log.i(TAG, "notif removed: pkg=" + sbn.getPackageName() + " tracked=" + TABLE.size());
            }
        } catch (RuntimeException e) {
            Log.w(TAG, "notification removed: " + e.getClass().getSimpleName());
        }
    }

    // --- entry points for Link and NotifOpen ---

    /** A new link is up after its handshake: an empty table, the gate on it (unsynced). */
    static void linkUp(Object link) {
        synchronized (LOCK) {
            BOOK.linkUp(link);
        }
    }

    /**
     * {@code link} ended. If it was the current link, the gate closes and the key table (titles,
     * texts, PendingIntents) is dropped at once, not kept until the next handshake (R10 M1).
     */
    static void linkDown(Object link) {
        synchronized (LOCK) {
            if (BOOK.linkDown(link)) {
                Log.i(TAG, "notif link down: key table cleared");
            }
        }
    }

    /**
     * {@code notif_sync} on {@code link}: open the gate for it with an empty table, and answer
     * {@code notif_ready{ok}} ({@code msg:} {@link NotifRules#NOT_GRANTED} when the listener isn't
     * connected). Called on the link thread.
     */
    static void syncRequested(Object link) {
        synchronized (LOCK) {
            GATE.synced(link);
            if (GATE.syncedLink() != link) {
                // Never clear the current link's table for a replaced link's late sync.
                Log.w(TAG, "notif_sync from a link that is no longer current, ignored");
                return;
            }
            TABLE.clear();
            boolean ok = connected;
            enqueue(link, NotifRules.ready(ok));
            Log.i(TAG, "notif_sync: listener " + (ok ? "connected" : "not connected"));
        }
    }

    /** The live notification forwarded under opaque {@code key}, or null. */
    static StatusBarNotification lookup(String key) {
        return key == null ? null : TABLE.get(key);
    }

    /** What a {@code notif_open} for {@code key} reaches: null unless a synced link tracks it. */
    static StatusBarNotification openable(String key) {
        return BOOK.open(key);
    }

    /**
     * Cancels the phone notification behind {@code key} (after a click: Android doesn't
     * auto-cancel a notification whose intent the companion sent), then forgets it and sends
     * {@code notif_removed}. Called on the main thread by {@link NotifOpen}.
     */
    static void cancel(String key) {
        StatusBarNotification sbn = lookup(key);
        if (sbn == null) {
            return;
        }
        Notifs live = instance;
        if (live != null) {
            try {
                live.cancelNotification(sbn.getKey());
            } catch (RuntimeException e) {
                Log.w(TAG, "notif cancel failed: " + e.getClass().getSimpleName());
            }
        } else {
            Log.w(TAG, "notif cancel: listener not connected");
        }
        synchronized (LOCK) {
            if (TABLE.remove(key) == null) {
                return; // onNotificationRemoved got there first
            }
            Object link = GATE.syncedLink();
            if (link != null) {
                enqueue(link, NotifRules.removed(key));
            }
        }
    }

    private static String str(CharSequence s) {
        return s == null ? null : s.toString();
    }

    private static int len(String s) {
        return s == null ? 0 : s.length();
    }
}
