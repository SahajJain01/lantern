package dev.lantern.companion;

import java.util.Iterator;
import java.util.LinkedHashMap;

/**
 * Opaque key → value, at most {@code cap} entries, oldest dropped first. A {@link #put} of a known
 * key keeps one entry and makes it the newest. Thread-safe (the listener's callbacks, the link
 * thread and {@link NotifOpen} all use it).
 */
final class NotifTable<T> {
    /** Keys per link (Global Constraints: 256, oldest dropped first). */
    static final int CAP = 256;

    private final int cap;
    private final LinkedHashMap<String, T> map = new LinkedHashMap<>();

    NotifTable(int cap) {
        if (cap < 1) {
            throw new IllegalArgumentException("cap " + cap);
        }
        this.cap = cap;
    }

    /** Returns the key dropped to stay within the cap (the oldest), or null. */
    synchronized String put(String key, T v) {
        map.remove(key);
        map.put(key, v);
        String evicted = null;
        Iterator<String> it = map.keySet().iterator();
        while (map.size() > cap) { // at most once: one entry was added
            evicted = it.next();
            it.remove();
        }
        return evicted;
    }

    synchronized T get(String key) {
        return map.get(key);
    }

    synchronized T remove(String key) {
        return map.remove(key);
    }

    synchronized boolean contains(String key) {
        return map.containsKey(key);
    }

    synchronized void clear() {
        map.clear();
    }

    synchronized int size() {
        return map.size();
    }
}
