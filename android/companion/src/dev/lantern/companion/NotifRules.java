package dev.lantern.companion;

import dev.lantern.helper.Msg;
import dev.lantern.helper.Proto;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;

/**
 * The pure rules of the notification listener ({@link Notifs}): which notifications are
 * forwarded (spike S8's predicate plus the design's extra cases), the text caps, the opaque key and
 * the link messages. No Android type, so it runs in the host-JVM tests.
 */
final class NotifRules {
    /** The companion's own test channel ({@code TEST_NOTIFY}), forwarded only while the test screen is on. */
    static final String TEST_CHANNEL = "lantern-test";
    /** {@code notif_ready.msg} when the listener isn't connected. */
    static final String NOT_GRANTED = "notification access not granted";
    /** {@code NotificationManager.IMPORTANCE_UNSPECIFIED}. */
    static final int IMPORTANCE_UNSPECIFIED = -1000;
    /** {@code NotificationManager.IMPORTANCE_DEFAULT}. */
    static final int IMPORTANCE_DEFAULT = 3;
    static final String OWN_PKG = "dev.lantern.companion";

    private static final char[] HEX = "0123456789abcdef".toCharArray();

    private NotifRules() {
    }

    /**
     * Whether the click trampoline may act on {@code display}: only on a Lantern window's
     * display, never on the phone's own screen ({@code Display.DEFAULT_DISPLAY}, 0) or an invalid
     * id. Refused, it fires nothing and cancels nothing (F3).
     */
    static boolean openOnDisplay(int display) {
        return display > 0;
    }

    /** What the filter reads from a posted notification and its ranking. */
    static final class Facts {
        boolean ongoing;
        boolean groupSummary;
        /** {@code FLAG_LOCAL_ONLY}. */
        boolean localOnly;
        int progressMax;
        boolean progressIndeterminate;
        /** The ranking's importance, {@link #IMPORTANCE_UNSPECIFIED} when it has none. */
        int importance = IMPORTANCE_UNSPECIFIED;
        boolean suspended;
        boolean matchesFilter;
        /** {@code sbn.getUser().hashCode()}: -1 for the system's USER_ALL notifications. */
        int user;
        String pkg;
        String channel;
    }

    /** True when the notification is not forwarded. */
    static boolean skip(Facts f, boolean testScreenEnabled) {
        // Spike S8's predicate, field for field.
        if (f.ongoing || f.groupSummary || f.progressMax > 0 || f.progressIndeterminate
            || (f.importance != IMPORTANCE_UNSPECIFIED && f.importance < IMPORTANCE_DEFAULT)
            || f.suspended || !f.matchesFilter) {
            return true;
        }
        // The design's additions: local-only, no real user, and the companion's own.
        if (f.localOnly || f.user < 0) {
            return true;
        }
        return OWN_PKG.equals(f.pkg) && !(testScreenEnabled && TEST_CHANNEL.equals(f.channel));
    }

    /**
     * The longest prefix of {@code s} whose UTF-8 is at most {@code maxBytes}, never splitting a
     * code point ({@code null}: {@code ""}). A lone surrogate (not encodable) becomes U+FFFD.
     */
    static String cut(String s, int maxBytes) {
        if (s == null) {
            return "";
        }
        StringBuilder b = new StringBuilder(Math.min(s.length(), maxBytes));
        int bytes = 0;
        for (int i = 0; i < s.length(); ) {
            int cp = s.codePointAt(i);
            int n = Character.charCount(cp);
            if (Character.isSurrogate((char) cp) && n == 1) {
                cp = 0xFFFD; // a lone surrogate
            }
            int len = cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
            if (bytes + len > maxBytes) {
                break;
            }
            bytes += len;
            b.appendCodePoint(cp);
            i += n;
        }
        return b.toString();
    }

    /**
     * The opaque key of an Android notification key (Decision 10): the first 16 bytes of
     * SHA-256(salt ‖ UTF-8 key) as 32 lowercase hex. The per-process salt keeps a low-entropy tag
     * from being guessed back from the key.
     */
    static String opaqueKey(byte[] salt, String androidKey) {
        MessageDigest d;
        try {
            d = MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException("no SHA-256", e);
        }
        d.update(salt);
        byte[] h = d.digest(androidKey.getBytes(StandardCharsets.UTF_8));
        char[] out = new char[Proto.NOTIF_KEY_LEN];
        for (int i = 0; i < Proto.NOTIF_KEY_LEN / 2; i++) {
            out[2 * i] = HEX[(h[i] >> 4) & 0xf];
            out[2 * i + 1] = HEX[h[i] & 0xf];
        }
        return new String(out);
    }

    /**
     * {@code notif{key, pkg, user, title, text, when, silent?}}: title and text cut to the caps,
     * {@code when} clamped to ≥ 0, {@code silent} only when true. Never log the result whole.
     */
    static Msg notif(String key, String pkg, int user, String title, String text, long when, boolean silent) {
        Msg m = Msg.of("notif").put("key", key).put("pkg", pkg).put("user", user)
            .put("title", cut(title, Proto.MAX_NOTIF_TITLE)).put("text", cut(text, Proto.MAX_NOTIF_TEXT))
            .put("when", Math.max(0L, when));
        if (silent) {
            m.put("silent", Boolean.TRUE);
        }
        return m;
    }

    /** {@code notif_ready{ok}}, plus {@code msg:} {@link #NOT_GRANTED} when the listener isn't connected. */
    static Msg ready(boolean connected) {
        Msg m = Msg.of("notif_ready").put("ok", connected);
        if (!connected) {
            m.put("msg", NOT_GRANTED);
        }
        return m;
    }

    /** {@code notif_removed{key}}. */
    static Msg removed(String key) {
        return Msg.of("notif_removed").put("key", key);
    }

    /**
     * Whether {@code TEST_NOTIFY} may run {@code op}: {@code cancel} always (it touches only the
     * companion's own {@link #TEST_CHANNEL} tag, so a run killed after the test screen was reset
     * can still clean up), {@code post} only while the test screen is enabled.
     */
    static boolean testNotifyAllowed(String op, boolean testScreenEnabled) {
        return "cancel".equals(op) || ("post".equals(op) && testScreenEnabled);
    }

    /** {@code TEST_NOTIFY}'s {@code id}: 1 to 6 ASCII digits, else null (malformed). */
    static Integer testId(String s) {
        if (s == null || s.isEmpty() || s.length() > 6) {
            return null;
        }
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c < '0' || c > '9') {
                return null;
            }
        }
        return Integer.valueOf(s);
    }

    /** {@code TEST_NOTIFY}'s {@code marker}: 1 to 64 of {@code [A-Za-z0-9._-]} (it is logged). */
    static boolean validMarker(String s) {
        return s != null && s.matches("[A-Za-z0-9._-]{1,64}");
    }
}
