package dev.lantern.companion;

/**
 * Decides when the listener may forward: only on the current helper link, and only after that
 * link's own {@code notif_sync}. Links are opaque objects ({@link Link} on the phone). A sync or a
 * link-down from a link that was already replaced changes nothing. Thread-safe.
 */
final class NotifGate {
    private Object current;
    private boolean synced;

    /** A new link is up (after its handshake): it replaces any other and starts unsynced. */
    synchronized void linkUp(Object link) {
        current = link;
        synced = false;
    }

    /** {@code notif_sync} arrived on {@code link}; ignored unless it is the current link. */
    synchronized void synced(Object link) {
        if (link != null && link == current) {
            synced = true;
        }
    }

    /** {@code link} ended; ignored unless it is the current link. Returns whether it was. */
    synchronized boolean linkDown(Object link) {
        if (link != null && link == current) {
            current = null;
            synced = false;
            return true;
        }
        return false;
    }

    synchronized boolean allowed() {
        return current != null && synced;
    }

    /** The link forwarding goes to: the current link once synced, else null. */
    synchronized Object syncedLink() {
        return synced ? current : null;
    }
}
