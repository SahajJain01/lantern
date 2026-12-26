package dev.lantern.helper;

import java.io.IOException;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;

/**
 * One control message (docs/protocol.md): the {@code "t"} tag plus flat fields whose values are
 * {@link String}, {@link Long} or {@link Boolean}. Pure Java, so {@link Router} can be tested on the host JVM; the
 * JSON lives in a {@link ControlCodec} ({@link Control} on the device).
 */
public final class Msg {
    /**
     * Every {@code t} protocol v1 defines between the helper and lanternd (the host-only
     * {@code status}/{@code status_report} never reach the helper).
     */
    public static final Set<String> TYPES = Collections.unmodifiableSet(new HashSet<>(Arrays.asList(
        "hello", "open", "opened", "resize", "resized", "focus", "close", "closed", "error", "bye",
        "app", "apps_end", "app_removed", "companion", "clip", "ime",
        "locked", "unlocked", "unlock", "unlock_result",
        "notif", "notif_removed", "notif_open", "notif_state",
        "ui_tree", "ui_tree_result", "ui_type", "ui_type_result",
        "lock_query", "lock_state", "clip_read", "clip_write", "clip_result",
        "audio_state", "recording")));

    /**
     * Link-only types: they travel between the helper and the companion, never to lanternd
     * (docs/protocol.md, "Companion link"). The host-only {@code blur} is in neither set.
     */
    public static final Set<String> LINK_ONLY = Collections.unmodifiableSet(new HashSet<>(Arrays.asList(
        "ime_prev", "sync", "notif_sync", "notif_ready")));

    /** Every {@code t} on the companion link: {@link #TYPES} plus {@link #LINK_ONLY}. */
    public static final Set<String> LINK_TYPES;

    static {
        Set<String> s = new HashSet<>(TYPES);
        s.addAll(LINK_ONLY);
        LINK_TYPES = Collections.unmodifiableSet(s);
    }

    public final String t;
    private final Map<String, Object> fields = new LinkedHashMap<>();

    private Msg(String t) {
        this.t = t;
    }

    public static Msg of(String t) {
        if (t == null) {
            throw new IllegalArgumentException("null t");
        }
        return new Msg(t);
    }

    /** {@code v} must be a String, a Boolean or an integral Number (stored as Long). */
    public Msg put(String key, Object v) {
        if (key.equals("t")) {
            throw new IllegalArgumentException("t is the tag");
        }
        if (v instanceof Integer || v instanceof Short || v instanceof Byte) {
            v = ((Number) v).longValue();
        }
        if (!(v instanceof String) && !(v instanceof Long) && !(v instanceof Boolean)) {
            throw new IllegalArgumentException(key + ": unsupported value type "
                + (v == null ? "null" : v.getClass().getSimpleName()));
        }
        fields.put(key, v);
        return this;
    }

    /** Insertion-ordered, read-only. */
    public Map<String, Object> fields() {
        return Collections.unmodifiableMap(fields);
    }

    /** The string field {@code key}; the error names what was found by type and size, never by value. */
    public String str(String key) throws IOException {
        Object v = fields.get(key);
        if (!(v instanceof String)) {
            throw new IOException(t + "." + key + ": want string, got " + kind(v));
        }
        return (String) v;
    }

    /** The integer field {@code key}; the error names what was found by type and size, never by value. */
    public long num(String key) throws IOException {
        Object v = fields.get(key);
        if (!(v instanceof Long)) {
            throw new IOException(t + "." + key + ": want integer, got " + kind(v));
        }
        return (Long) v;
    }

    /** {@code v} described without its value: a string by its length, a number or boolean by its type. */
    private static String kind(Object v) {
        if (v == null) {
            return "nothing";
        }
        if (v instanceof String) {
            return "a string of " + ((String) v).length() + " chars";
        }
        return v instanceof Boolean ? "a boolean" : "a number";
    }

    /**
     * The type plus each field's name and size, never a value ({@code notif{key=<32 chars>,
     * when=<number>, silent=<boolean>}}): a {@code notif}'s title and text, typed or clipboard
     * text, and PINs must not reach a log or an error through a printed Msg.
     */
    @Override
    public String toString() {
        StringBuilder b = new StringBuilder(t).append('{');
        boolean first = true;
        for (Map.Entry<String, Object> e : fields.entrySet()) {
            if (!first) {
                b.append(", ");
            }
            first = false;
            Object v = e.getValue();
            b.append(e.getKey()).append('=');
            if (v instanceof String) {
                b.append('<').append(((String) v).length()).append(" chars>");
            } else {
                b.append(v instanceof Boolean ? "<boolean>" : "<number>");
            }
        }
        return b.append('}').toString();
    }
}
