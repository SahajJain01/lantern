package dev.lantern.helper;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.Arrays;

/**
 * Host-JVM tests for {@link Proto}. Uses only java.*; Android classes must never be loaded here.
 * Golden vectors are produced by the Rust side (host/proto/tests/golden.rs).
 */
public final class ProtoTest {
    private static Path golden(String name) {
        String dir = System.getProperty("lantern.golden", "host/proto/golden");
        return Paths.get(dir, name + ".bin");
    }

    private static Proto.Frame readOnly(String name) throws IOException {
        byte[] bytes = Files.readAllBytes(golden(name));
        DataInputStream in = new DataInputStream(new ByteArrayInputStream(bytes));
        Proto.Frame f = Proto.read(in);
        check(f != null, name + ": expected a frame");
        check(Proto.read(in) == null, name + ": expected clean EOF after one frame");
        return f;
    }

    static void goldenControlOpenMatchesRust() throws IOException {
        Proto.Frame f = readOnly("control_open");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        // org.json is not on the host JVM, so check the exact JSON text the Rust side produced.
        String json = new String(f.payload, StandardCharsets.UTF_8);
        eq("{\"t\":\"open\",\"pkg\":\"com.android.settings\",\"user\":0,\"w\":1280,\"h\":800,\"dpi\":160}", json, "json");
        check(json.contains("\"t\":\"open\""), "t");
        check(json.contains("\"pkg\":\"com.android.settings\""), "pkg");
        check(json.contains("\"w\":1280"), "w");
    }

    /** The optional host-only activation_token must not break the helper's Open parsing. */
    static void goldenControlOpenWithTokenParses() throws Exception {
        Proto.Frame f = readOnly("control_open_token");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        Msg m = new TestCodec().decode(f.payload);
        eq("open", m.t, "t");
        eq("com.android.settings", m.str("pkg"), "pkg");
        eq(0L, m.num("user"), "user");
        eq(1280L, m.num("w"), "w");
        eq(800L, m.num("h"), "h");
        eq(160L, m.num("dpi"), "dpi");
        eq("lantern-xdg-token-1", m.str("activation_token"), "activation_token");
    }

    /** The helper's opened with the optional moved flag encodes exactly as the Rust side expects. */
    static void goldenControlOpenedMovedMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_opened_moved");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(2, f.stream, "stream");
        Msg m = Msg.of("opened").put("display", 19).put("task", 18475).put("codec", "h264").put("w", 1280)
            .put("h", 800).put("moved", Boolean.TRUE);
        eq(new String(f.payload, StandardCharsets.UTF_8), new String(new TestCodec().encode(m), StandardCharsets.UTF_8),
            "json");
        eq(Boolean.TRUE, new TestCodec().decode(f.payload).fields().get("moved"), "moved");
    }

    /** {"t":"focus"} stays the v1 bytes now that Focus carries an optional activation_token. */
    static void goldenControlFocusMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_focus");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(1, f.stream, "stream");
        eq("{\"t\":\"focus\"}", new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("focus", m.t, "t");
        check(m.fields().isEmpty(), "no fields");
    }

    /** ime{op,text} from a window: raw UTF-8 text ("việ"), decoded with op and text intact. */
    static void goldenImeMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_ime");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(1, f.stream, "stream");
        Msg m = new TestCodec().decode(f.payload);
        eq("ime", m.t, "t");
        check(Msg.TYPES.contains(m.t), "ime is a known type");
        eq("compose", m.str("op"), "op");
        eq("vi\u1ec7", m.str("text"), "text");
        eq(new String(f.payload, StandardCharsets.UTF_8), new String(new TestCodec().encode(
            Msg.of("ime").put("op", "compose").put("text", "vi\u1ec7")), StandardCharsets.UTF_8), "json");
    }

    /** The helper's app message (Task 5 builds it) encodes exactly as the Rust side expects. */
    static void goldenAppMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_app");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        Msg m = Msg.of("app").put("pkg", "com.android.settings").put("user", 10).put("label", "Settings")
            .put("work", Boolean.TRUE).put("icon", "iVBORw0KGgo=");
        eq(new String(f.payload, StandardCharsets.UTF_8), new String(new TestCodec().encode(m), StandardCharsets.UTF_8),
            "json");
        check(Msg.TYPES.contains("app"), "app is a known type");
    }

    /** hello with keyboard:false (the Lantern keyboard is off): the Rust bytes, read as a boolean. */
    static void goldenHelloKeyboardOff() throws Exception {
        Proto.Frame f = readOnly("control_hello_keyboard_off");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"hello\",\"version\":1,\"token\":\"t\",\"keyboard\":false}",
            new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("hello", m.t, "t");
        eq(1L, m.num("version"), "version");
        eq("t", m.str("token"), "token");
        eq(Boolean.FALSE, m.fields().get("keyboard"), "keyboard");
    }

    /** hello with screen_off:false (the default setting: the phone's screen stays on). */
    static void goldenHelloScreenOn() throws Exception {
        Proto.Frame f = readOnly("control_hello_screen_on");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"hello\",\"version\":1,\"token\":\"t\",\"screen_off\":false}",
            new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("hello", m.t, "t");
        eq(1L, m.num("version"), "version");
        eq("t", m.str("token"), "token");
        eq(Boolean.FALSE, m.fields().get("screen_off"), "screen_off");
        check(!m.fields().containsKey("keyboard"), "keyboard absent (true)");
    }

    /** locked{reason:"clipboard"} as the helper builds it is the Rust bytes. */
    static void goldenLockedMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_locked");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"locked\",\"reason\":\"clipboard\"}", new String(f.payload, StandardCharsets.UTF_8), "json");
        eq(new String(f.payload, StandardCharsets.UTF_8), new String(new TestCodec().encode(
            Msg.of("locked").put("reason", "clipboard")), StandardCharsets.UTF_8), "helper encoding");
    }

    /** locked{reason:"session"} (the lock read at session-up) as the helper builds it is the Rust bytes. */
    static void goldenLockedSessionMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_locked_session");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"locked\",\"reason\":\"session\"}", new String(f.payload, StandardCharsets.UTF_8), "json");
        eq("session", new TestCodec().decode(f.payload).str("reason"), "reason");
        eq(new String(f.payload, StandardCharsets.UTF_8), new String(new TestCodec().encode(
            Msg.of("locked").put("reason", "session")), StandardCharsets.UTF_8), "helper encoding");
    }

    /** unlock_result{ok:false, reason} as the helper builds it is the Rust bytes. */
    static void goldenUnlockResultMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_unlock_result");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"unlock_result\",\"ok\":false,\"reason\":\"lock screen not reached\"}",
            new String(f.payload, StandardCharsets.UTF_8), "json");
        eq(new String(f.payload, StandardCharsets.UTF_8), new String(new TestCodec().encode(
            Msg.of("unlock_result").put("ok", Boolean.FALSE).put("reason", "lock screen not reached")),
            StandardCharsets.UTF_8), "helper encoding");
        check(!Files.exists(golden("control_unlock")), "never a golden for unlock (it carries the PIN)");
    }

    private static final String K = "0123456789abcdef0123456789abcdef";

    /** The helper's notif relay (Task 3) encodes exactly as the Rust side expects, raw UTF-8 text intact. */
    static void goldenNotifMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_notif");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        String text = "Synthetic text \u2713 <b>&";
        eq("{\"t\":\"notif\",\"key\":\"" + K + "\",\"pkg\":\"com.example.chat\",\"user\":0,\"title\":\"Synthetic title\","
            + "\"text\":\"" + text + "\",\"when\":1794960000000}", new String(f.payload, StandardCharsets.UTF_8), "json");
        check(new String(f.payload, StandardCharsets.UTF_8).contains("\u2713"), "raw UTF-8, no \\u escape");
        Msg m = new TestCodec().decode(f.payload);
        eq("notif", m.t, "t");
        check(Msg.TYPES.contains(m.t), "notif is a known type");
        eq(K, m.str("key"), "key");
        eq("com.example.chat", m.str("pkg"), "pkg");
        eq(0L, m.num("user"), "user");
        check("Synthetic title".equals(m.str("title")), "title");
        check(text.equals(m.str("text")), "text");
        eq(1794960000000L, m.num("when"), "when");
        check(!m.fields().containsKey("silent"), "silent absent (false)");
        Msg built = Msg.of("notif").put("key", K).put("pkg", "com.example.chat").put("user", 0)
            .put("title", "Synthetic title").put("text", text).put("when", 1794960000000L);
        check(Arrays.equals(Files.readAllBytes(golden("control_notif")),
            frameBytes(Proto.KIND_CONTROL, 0, new TestCodec().encode(built))), "frame bytes");
    }

    /** lanternd's {@code ui_tree} request decodes on the helper (Task 1's golden). */
    static void goldenUiTreeMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_ui_tree");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        Msg m = new TestCodec().decode(f.payload);
        eq("ui_tree", m.t, "t");
        check(Msg.TYPES.contains(m.t), "ui_tree is a known type");
        check(Msg.TYPES.contains("ui_tree_result"), "ui_tree_result is a known type");
        eq(41L, m.num("id"), "id");
        eq(3L, m.num("win"), "win");
        eq(2, m.fields().size(), "id and win only");
    }

    /**
     * A JSON object writer that escapes strings as the platform org.json does for the characters in
     * the golden ({@code "} and {@code \}); TestCodec writes strings raw, which the escaped node
     * list cannot survive.
     */
    private static byte[] encodeEscaped(Msg m) {
        StringBuilder b = new StringBuilder("{");
        UiTree.Writer.quote(b, "t");
        b.append(':');
        UiTree.Writer.quote(b, m.t);
        for (java.util.Map.Entry<String, Object> e : m.fields().entrySet()) {
            b.append(',');
            UiTree.Writer.quote(b, e.getKey());
            b.append(':');
            if (e.getValue() instanceof String) {
                UiTree.Writer.quote(b, (String) e.getValue());
            } else {
                b.append(e.getValue());
            }
        }
        return b.append('}').toString().getBytes(StandardCharsets.UTF_8);
    }

    /** The helper's ui_tree_result (node list built by UiTree.Writer) is byte-identical to Rust's. */
    static void goldenUiTreeResultMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_ui_tree_result");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        StringBuilder nodes = new StringBuilder("[");
        UiTree.Writer.node(nodes, 0, -1, "android.widget.FrameLayout", null, null, null, new int[] {0, 0, 720, 1440}, "n");
        nodes.append(',');
        UiTree.Writer.node(nodes, 1, 0, "android.widget.TextView", "Lantern test \u2713 \"q\"", null, null,
            new int[] {24, 96, 696, 160}, "cn");
        nodes.append(']');
        eq("[{\"i\":0,\"p\":-1,\"c\":\"android.widget.FrameLayout\",\"b\":[0,0,720,1440],\"f\":\"n\"},"
            + "{\"i\":1,\"p\":0,\"c\":\"android.widget.TextView\",\"t\":\"Lantern test \u2713 \\\"q\\\"\",\"b\":[24,96,696,160],\"f\":\"cn\"}]",
            nodes.toString(), "node list");
        Msg built = Msg.of("ui_tree_result").put("id", 41L).put("win", 3).put("w", 720).put("h", 1440)
            .put("nodes", nodes.toString()).put("truncated", Boolean.TRUE);
        check(Arrays.equals(Files.readAllBytes(golden("control_ui_tree_result")),
            frameBytes(Proto.KIND_CONTROL, 0, encodeEscaped(built))), "frame bytes");
    }

    /** lanternd's {@code ui_type} request decodes on the helper (design amendment 21). */
    static void goldenUiTypeMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_ui_type");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        Msg m = new TestCodec().decode(f.payload);
        eq("ui_type", m.t, "t");
        check(Msg.TYPES.contains(m.t), "ui_type is a known type");
        check(Msg.TYPES.contains("ui_type_result"), "ui_type_result is a known type");
        eq(43L, m.num("id"), "id");
        eq(3L, m.num("win"), "win");
        eq("vi\u1ec7 \u2713", m.str("text"), "text");
        eq(3, m.fields().size(), "id, win and text only");
    }

    /** The helper's ui_type_result (as UiTree builds it) is byte-identical to Rust's. */
    static void goldenUiTypeResultMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_ui_type_result");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        Msg built = Msg.of("ui_type_result").put("id", 43L).put("win", 3)
            .put("error", "the field did not take the text").put("code", "not_applied");
        check(Arrays.equals(Files.readAllBytes(golden("control_ui_type_result")),
            frameBytes(Proto.KIND_CONTROL, 0, encodeEscaped(built))), "frame bytes");
    }

    /** locked{reason:"agent"} (an agent's lock_query read the phone locked) as the helper builds it is the Rust bytes. */
    static void goldenLockedAgentMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_locked_agent");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"locked\",\"reason\":\"agent\"}", new String(f.payload, StandardCharsets.UTF_8), "json");
        check(Arrays.equals(Files.readAllBytes(golden("control_locked_agent")),
            frameBytes(Proto.KIND_CONTROL, 0, new TestCodec().encode(Msg.of("locked").put("reason", "agent")))),
            "frame bytes");
    }

    /** lanternd's lock_query decodes on the helper. */
    static void goldenLockQueryMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_lock_query");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        Msg m = new TestCodec().decode(f.payload);
        eq("lock_query", m.t, "t");
        check(Msg.TYPES.contains(m.t), "lock_query is a known type");
        eq(51L, m.num("id"), "id");
        eq(1, m.fields().size(), "id only");
        Msg r = new TestCodec().decode(readOnly("control_clip_read").payload);
        eq("clip_read", r.t, "clip_read t");
        check(Msg.TYPES.contains(r.t), "clip_read is a known type");
        eq(52L, r.num("id"), "clip_read id");
    }

    /** The helper's lock_state as Main builds it is the Rust bytes. */
    static void goldenLockStateMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_lock_state");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        check(Msg.TYPES.contains("lock_state"), "lock_state is a known type");
        Msg built = Msg.of("lock_state").put("id", 51L).put("state", "locked");
        check(Arrays.equals(Files.readAllBytes(golden("control_lock_state")),
            frameBytes(Proto.KIND_CONTROL, 0, new TestCodec().encode(built))), "frame bytes");
    }

    /** The helper's clip_result (a read with sensitive text; a locked refusal) is byte-identical to Rust's. */
    static void goldenClipResultMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_clip_result");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        check(Msg.TYPES.contains("clip_result"), "clip_result is a known type");
        check(new String(f.payload, StandardCharsets.UTF_8).contains("\u2713"), "raw UTF-8, no \\u escape");
        Msg built = Msg.of("clip_result").put("id", 52L).put("text", "Lantern test \u2713 \"q\"").put("sensitive", Boolean.TRUE);
        check(Arrays.equals(Files.readAllBytes(golden("control_clip_result")),
            frameBytes(Proto.KIND_CONTROL, 0, encodeEscaped(built))), "frame bytes");
        Msg err = Msg.of("clip_result").put("id", 53L).put("code", "locked").put("error", "phone locked");
        check(Arrays.equals(Files.readAllBytes(golden("control_clip_result_err")),
            frameBytes(Proto.KIND_CONTROL, 0, new TestCodec().encode(err))), "error frame bytes");
    }

    /** lanternd's clip_write decodes on the helper, escaped quotes and raw UTF-8 intact. */
    static void goldenClipWriteMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_clip_write");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        Msg m = decodeEscaped(f.payload);
        eq("clip_write", m.t, "t");
        check(Msg.TYPES.contains(m.t), "clip_write is a known type");
        eq(53L, m.num("id"), "id");
        check("Lantern test \u2713 \"q\"".equals(m.str("text")), "text");
        eq(2, m.fields().size(), "id and text only");
    }

    /**
     * A flat JSON object reader that understands the {@code \"} and {@code \\} escapes in the
     * golden, as the platform org.json does; TestCodec reads strings raw and stops at an escaped
     * quote.
     */
    private static Msg decodeEscaped(byte[] payload) throws IOException {
        String s = new String(payload, StandardCharsets.UTF_8);
        java.util.LinkedHashMap<String, Object> fields = new java.util.LinkedHashMap<>();
        int i = s.indexOf('{') + 1;
        while (true) {
            while (s.charAt(i) == ',' || s.charAt(i) == ' ') {
                i++;
            }
            if (s.charAt(i) == '}') {
                break;
            }
            StringBuilder key = new StringBuilder();
            i = readString(s, i, key);
            i = s.indexOf(':', i) + 1;
            if (s.charAt(i) == '"') {
                StringBuilder v = new StringBuilder();
                i = readString(s, i, v);
                fields.put(key.toString(), v.toString());
            } else {
                int end = i;
                while (s.charAt(end) != ',' && s.charAt(end) != '}') {
                    end++;
                }
                String raw = s.substring(i, end).trim();
                fields.put(key.toString(), raw.equals("true") || raw.equals("false") ? (Object) Boolean.valueOf(raw)
                    : (Object) Long.parseLong(raw));
                i = end;
            }
        }
        Msg m = Msg.of((String) fields.remove("t"));
        for (java.util.Map.Entry<String, Object> e : fields.entrySet()) {
            m.put(e.getKey(), e.getValue());
        }
        return m;
    }

    /** Reads the JSON string starting at the quote at {@code i} into {@code out}; returns the index after it. */
    private static int readString(String s, int i, StringBuilder out) throws IOException {
        if (s.charAt(i) != '"') {
            throw new IOException("want a string at " + i);
        }
        for (i++; s.charAt(i) != '"'; i++) {
            char c = s.charAt(i);
            if (c == '\\') {
                char n = s.charAt(++i);
                if (n != '"' && n != '\\') {
                    throw new IOException("unexpected escape at " + i);
                }
                c = n;
            }
            out.append(c);
        }
        return i + 1;
    }

    static void goldenNotifRemovedMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_notif_removed");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"notif_removed\",\"key\":\"" + K + "\"}", new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("notif_removed", m.t, "t");
        check(Msg.TYPES.contains(m.t), "notif_removed is a known type");
        eq(K, m.str("key"), "key");
        check(Arrays.equals(Files.readAllBytes(golden("control_notif_removed")),
            frameBytes(Proto.KIND_CONTROL, 0, new TestCodec().encode(Msg.of("notif_removed").put("key", K)))),
            "frame bytes");
    }

    static void goldenNotifOpenMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_notif_open");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"notif_open\",\"key\":\"" + K + "\",\"win\":3}", new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("notif_open", m.t, "t");
        check(Msg.TYPES.contains(m.t), "notif_open is a known type");
        eq(K, m.str("key"), "key");
        eq(3L, m.num("win"), "win");
        check(Arrays.equals(Files.readAllBytes(golden("control_notif_open")),
            frameBytes(Proto.KIND_CONTROL, 0, new TestCodec().encode(Msg.of("notif_open").put("key", K).put("win", 3)))),
            "frame bytes");
    }

    static void goldenNotifStateMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_notif_state");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"notif_state\",\"state\":\"unavailable\",\"msg\":\"notification access not granted\"}",
            new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("notif_state", m.t, "t");
        check(Msg.TYPES.contains(m.t), "notif_state is a known type");
        eq("unavailable", m.str("state"), "state");
        eq("notification access not granted", m.str("msg"), "msg");
        Msg built = Msg.of("notif_state").put("state", "unavailable").put("msg", "notification access not granted");
        check(Arrays.equals(Files.readAllBytes(golden("control_notif_state")),
            frameBytes(Proto.KIND_CONTROL, 0, new TestCodec().encode(built))), "frame bytes");
    }

    /** hello with notifications:false (switched off in Lantern's settings), read as a boolean. */
    static void goldenHelloNotificationsOff() throws Exception {
        Proto.Frame f = readOnly("control_hello_notifications_off");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(0, f.stream, "stream");
        eq("{\"t\":\"hello\",\"version\":1,\"token\":\"t\",\"notifications\":false}",
            new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("hello", m.t, "t");
        eq(1L, m.num("version"), "version");
        eq("t", m.str("token"), "token");
        eq(Boolean.FALSE, m.fields().get("notifications"), "notifications");
        check(!m.fields().containsKey("keyboard"), "keyboard absent (true)");
        check(!m.fields().containsKey("screen_off"), "screen_off absent (true)");
    }

    /** blur is host-only (window -> lanternd): it decodes as JSON, but the helper never accepts it. */
    static void goldenBlurIsHostOnly() throws Exception {
        Proto.Frame f = readOnly("control_blur");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(1, f.stream, "stream");
        eq("{\"t\":\"blur\"}", new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("blur", m.t, "t");
        check(m.fields().isEmpty(), "no fields");
        check(!Msg.TYPES.contains("blur"), "blur is never a helper type");
        check(!Msg.LINK_TYPES.contains("blur"), "blur is never a link type");
    }

    /** The same cases as the Rust valid_notif_key_accepts_32_lower_hex_only. */
    static void validNotifKeyMatchesRust() {
        eq(32, Proto.NOTIF_KEY_LEN, "NOTIF_KEY_LEN");
        eq(1 << 10, Proto.MAX_NOTIF_TITLE, "MAX_NOTIF_TITLE");
        eq(1 << 12, Proto.MAX_NOTIF_TEXT, "MAX_NOTIF_TEXT");
        check(Proto.validNotifKey(K), "K");
        check(!Proto.validNotifKey(K.substring(0, 31)), "31 chars");
        check(!Proto.validNotifKey(K + "0"), "33 chars");
        check(!Proto.validNotifKey(K.toUpperCase(java.util.Locale.ROOT)), "uppercase");
        check(!Proto.validNotifKey("g" + K.substring(1)), "g");
        check(!Proto.validNotifKey(""), "empty");
        check(!Proto.validNotifKey(null), "null");
    }

    static void linkTypesAddLinkOnly() {
        for (String t : new String[] {"notif_sync", "notif_ready", "ime_prev", "sync"}) {
            check(Msg.LINK_ONLY.contains(t), t + " is link-only");
            check(Msg.LINK_TYPES.contains(t), t + " is a link type");
            check(!Msg.TYPES.contains(t), t + " is never a daemon type");
        }
        eq(4, Msg.LINK_ONLY.size(), "exactly four link-only types");
        check(Msg.LINK_TYPES.containsAll(Msg.TYPES), "link types include every v1 type");
        eq(Msg.TYPES.size() + Msg.LINK_ONLY.size(), Msg.LINK_TYPES.size(), "TYPES + LINK_ONLY");
        for (String t : new String[] {"notif", "notif_removed", "notif_open", "notif_state"}) {
            check(Msg.TYPES.contains(t), t + " in Msg.TYPES");
        }
    }

    static void newTypesAndLimits() {
        for (String t : new String[] {"locked", "unlocked", "unlock", "unlock_result"}) {
            check(Msg.TYPES.contains(t), t + " in Msg.TYPES");
        }
        for (String t : new String[] {"app", "apps_end", "app_removed", "companion", "clip", "ime"}) {
            check(Msg.TYPES.contains(t), t + " in Msg.TYPES");
        }
        check(!Msg.TYPES.contains("ime_prev"), "ime_prev is link-only (Task 3)");
        eq(1 << 20, Proto.MAX_CLIP, "MAX_CLIP");
        eq(1 << 16, Proto.MAX_IME_TEXT, "MAX_IME_TEXT");
        eq(1 << 20, Proto.MAX_ICON, "MAX_ICON");
    }

    /** Window audio (frame kind 4): the Rust block decodes, and the helper's encoding is its bytes. */
    static void goldenAudioBlockMatchesRust() throws Exception {
        Proto.Frame f = readOnly("audio_block");
        eq(Proto.KIND_AUDIO, f.kind, "kind");
        eq(3, f.stream, "stream");
        AudioBlock b = AudioBlock.decode(f.payload);
        eq(1000000L, b.ptsUs, "pts_us");
        eq(AudioBlock.FORMAT, b.format, "format");
        byte[] samples = {1, 0, 2, 0, (byte) 255, (byte) 255, 0, (byte) 128};
        check(Arrays.equals(samples, b.samples), "samples");
        check(Arrays.equals(AudioBlock.encode(1000000L, samples, 0, samples.length), f.payload), "helper encoding");
        check(Arrays.equals(Files.readAllBytes(golden("audio_block")), frameBytes(Proto.KIND_AUDIO, 3, f.payload)),
            "frame bytes");
    }

    static void goldenAudioStateMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_audio_state");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(3, f.stream, "stream");
        eq("{\"t\":\"audio_state\",\"sound\":\"on\",\"mic\":\"unavailable\",\"mic_msg\":\"the phone's limit of audio rules is reached\"}",
            new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("audio_state", m.t, "t");
        check(Msg.TYPES.contains(m.t), "audio_state is a known type");
        eq(WindowAudio.MSG_LIMIT, m.str("mic_msg"), "the helper's own limit text");
        Msg built = Msg.of("audio_state").put("sound", "on").put("mic", "unavailable").put("mic_msg", WindowAudio.MSG_LIMIT);
        check(Arrays.equals(Files.readAllBytes(golden("control_audio_state")),
            frameBytes(Proto.KIND_CONTROL, 3, new TestCodec().encode(built))), "frame bytes");
    }

    static void goldenRecordingMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_recording");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(3, f.stream, "stream");
        eq("{\"t\":\"recording\",\"on\":true}", new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("recording", m.t, "t");
        check(Msg.TYPES.contains(m.t), "recording is a known type");
        eq(Boolean.TRUE, m.fields().get("on"), "on");
        check(Arrays.equals(Files.readAllBytes(golden("control_recording")),
            frameBytes(Proto.KIND_CONTROL, 3, new TestCodec().encode(Msg.of("recording").put("on", Boolean.TRUE)))),
            "frame bytes");
    }

    static void goldenOpenAudioOffMatchesRust() throws Exception {
        Proto.Frame f = readOnly("control_open_audio_off");
        eq(Proto.KIND_CONTROL, f.kind, "kind");
        eq(3, f.stream, "stream");
        eq("{\"t\":\"open\",\"pkg\":\"com.android.settings\",\"user\":0,\"w\":1280,\"h\":800,\"dpi\":160,"
            + "\"sound\":false,\"mic\":false}", new String(f.payload, StandardCharsets.UTF_8), "json");
        Msg m = new TestCodec().decode(f.payload);
        eq("open", m.t, "t");
        eq("com.android.settings", m.str("pkg"), "pkg");
        eq(Boolean.FALSE, m.fields().get("sound"), "sound");
        eq(Boolean.FALSE, m.fields().get("mic"), "mic");
    }

    static void kind_4_is_accepted() throws IOException {
        eq(4, Proto.KIND_AUDIO, "KIND_AUDIO");
        ByteArrayOutputStream buf = new ByteArrayOutputStream();
        byte[] p = AudioBlock.encode(5L, new byte[] {1, 2, 3, 4}, 0, 4);
        Proto.write(new DataOutputStream(buf), Proto.KIND_AUDIO, 7, p);
        Proto.Frame f = Proto.read(new DataInputStream(new ByteArrayInputStream(buf.toByteArray())));
        eq(Proto.KIND_AUDIO, f.kind, "kind");
        eq(7, f.stream, "stream");
        check(Arrays.equals(p, f.payload), "payload");
        expectInvalid(new byte[] {0, 0, 0, 5, 5, 0, 0, 0, 0}, "kind 5 still refused");
        boolean threw = false;
        try {
            Proto.write(new DataOutputStream(new ByteArrayOutputStream()), 5, 1, new byte[0]);
        } catch (IOException e) {
            threw = true;
        }
        check(threw, "kind 5 write refused");
    }

    static void goldenInputPointerMatchesRust() throws IOException {
        Proto.Frame f = readOnly("input_pointer");
        eq(Proto.KIND_INPUT, f.kind, "kind");
        eq(1, f.stream, "stream");
        Proto.InputEvent ev = Proto.decodeInput(f.payload);
        check(ev instanceof Proto.Pointer, "pointer type");
        Proto.Pointer p = (Proto.Pointer) ev;
        eq(Proto.POINTER_MOVE, p.action, "action");
        eq(7L, p.id, "id");
        eq(0.25f, p.x, "x");
        eq(0.75f, p.y, "y");
        eq(1, p.buttons, "buttons");
        eq(0.5f, p.pressure, "pressure");
    }

    static void goldenInputKeyMatchesRust() throws IOException {
        Proto.Frame f = readOnly("input_key");
        eq(Proto.KIND_INPUT, f.kind, "kind");
        eq(1, f.stream, "stream");
        Proto.Key k = (Proto.Key) Proto.decodeInput(f.payload);
        eq(Proto.KEY_DOWN, k.action, "action");
        eq(29, k.keycode, "keycode");
        eq(1, k.meta, "meta");
        eq(0, k.repeat, "repeat");
    }

    static void goldenVideoKeyMatchesRust() throws IOException {
        Proto.Frame f = readOnly("video_key");
        eq(Proto.KIND_VIDEO, f.kind, "kind");
        eq(1, f.stream, "stream");
        byte[] want = Proto.encodeVideo(1_000_000L, false, true, new byte[] {0, 0, 0, 1, 0x65, (byte) 0x88, (byte) 0x84, 0});
        check(Arrays.equals(want, f.payload), "video payload bytes");
        eq(0x02, f.payload[8] & 0xff, "flags byte");
        // And the whole frame re-encodes byte-identically.
        check(Arrays.equals(Files.readAllBytes(golden("video_key")), frameBytes(f.kind, f.stream, f.payload)), "frame bytes");
    }

    static void writeThenReadRoundTrip() throws IOException {
        int[][] hdr = {{Proto.KIND_CONTROL, 0}, {Proto.KIND_VIDEO, 7}, {Proto.KIND_INPUT, 0xdeadbeef}};
        byte[][] payloads = {"{\"t\":\"bye\"}".getBytes(StandardCharsets.UTF_8), {1, 2, 3, 4, 5, 6, 7, 8, 9, 10}, {}};
        ByteArrayOutputStream buf = new ByteArrayOutputStream();
        DataOutputStream out = new DataOutputStream(buf);
        for (int i = 0; i < hdr.length; i++) {
            Proto.write(out, hdr[i][0], hdr[i][1], payloads[i]);
        }
        DataInputStream in = new DataInputStream(new ByteArrayInputStream(buf.toByteArray()));
        for (int i = 0; i < hdr.length; i++) {
            Proto.Frame f = Proto.read(in);
            eq(hdr[i][0], f.kind, "kind " + i);
            eq(hdr[i][1], f.stream, "stream " + i);
            check(Arrays.equals(payloads[i], f.payload), "payload " + i);
        }
        check(Proto.read(in) == null, "clean EOF at end");
        // Header layout matches the Rust frame_header_layout test.
        byte[] b = frameBytes(Proto.KIND_VIDEO, 0x01020304, new byte[] {(byte) 0xaa, (byte) 0xbb});
        check(Arrays.equals(new byte[] {0, 0, 0, 7, 2, 1, 2, 3, 4, (byte) 0xaa, (byte) 0xbb}, b), "header layout");
    }

    static void cleanEofReturnsNull() throws IOException {
        check(Proto.read(new DataInputStream(new ByteArrayInputStream(new byte[0]))) == null, "empty stream");
    }

    static void midFrameEofThrows() throws IOException {
        expectEof(new byte[] {0, 0}, "inside len");
        expectEof(new byte[] {0, 0, 0, 10, 1, 0, 0}, "inside header");
        expectEof(new byte[] {0, 0, 0, 10, 1, 0, 0, 0, 0, 1}, "inside payload");
    }

    static void invalidFramesRejected() throws IOException {
        expectInvalid(new byte[] {0, 0, 0, 4, 1, 0, 0, 0}, "short len");
        expectInvalid(new byte[] {0, 0, 0, 5, 9, 0, 0, 0, 0}, "bad kind");
        int over = Proto.MAX_PAYLOAD + 6;
        expectInvalid(new byte[] {(byte) (over >>> 24), (byte) (over >>> 16), (byte) (over >>> 8), (byte) over, 1, 0, 0, 0, 0},
                "oversize");
        DataOutputStream sink = new DataOutputStream(new ByteArrayOutputStream());
        boolean threw = false;
        try {
            Proto.write(sink, Proto.KIND_VIDEO, 1, new byte[Proto.MAX_PAYLOAD + 1]);
        } catch (IOException e) {
            threw = true;
        }
        check(threw, "oversize write rejected");
    }

    static void inputDecodeMirrorsRust() throws IOException {
        // Layout from Rust input_layout_and_errors.
        Proto.Key k = (Proto.Key) Proto.decodeInput(new byte[] {3, 0, 0, 0, 0, 29, 0, 0, 0, 1, 0, 0, 0, 0});
        eq(29, k.keycode, "keycode");
        Proto.Scroll s = (Proto.Scroll) Proto.decodeInput(new byte[] {
                2, 0x3f, 0, 0, 0, 0x3e, 0, 0, 0, (byte) 0xbf, (byte) 0x80, 0, 0, 0x40, 0x20, 0, 0});
        eq(0.5f, s.x, "scroll x");
        eq(0.125f, s.y, "scroll y");
        eq(-1.0f, s.h, "scroll h");
        eq(2.5f, s.v, "scroll v");
        expectBadInput(new byte[] {}, "empty");
        expectBadInput(new byte[] {9}, "unknown type");
        expectBadInput(new byte[] {3, 0, 0}, "short key");
        expectBadInput(new byte[] {3, 2, 0, 0, 0, 29, 0, 0, 0, 1, 0, 0, 0, 0}, "bad key action");
        expectBadInput(new byte[26], "type 0");
        byte[] badPointerAction = new byte[26];
        badPointerAction[0] = 1;
        badPointerAction[1] = 5;
        expectBadInput(badPointerAction, "bad pointer action");
        expectBadInput(new byte[] {3, 0, 0, 0, 0, 29, 0, 0, 0, 1, 0, 0, 0, 0, 0}, "trailing byte");
    }

    // ---------------------------------------------------------------------------------------------

    private static byte[] frameBytes(int kind, int stream, byte[] payload) throws IOException {
        ByteArrayOutputStream buf = new ByteArrayOutputStream();
        Proto.write(new DataOutputStream(buf), kind, stream, payload);
        return buf.toByteArray();
    }

    private static void expectEof(byte[] bytes, String what) throws IOException {
        try {
            Proto.read(new DataInputStream(new ByteArrayInputStream(bytes)));
        } catch (EOFException e) {
            return;
        }
        throw new AssertionError(what + ": expected EOFException");
    }

    private static void expectInvalid(byte[] bytes, String what) {
        try {
            Proto.read(new DataInputStream(new ByteArrayInputStream(bytes)));
        } catch (EOFException e) {
            throw new AssertionError(what + ": expected invalid-data IOException, got EOF");
        } catch (IOException e) {
            return;
        }
        throw new AssertionError(what + ": expected IOException");
    }

    private static void expectBadInput(byte[] bytes, String what) {
        try {
            Proto.decodeInput(bytes);
        } catch (IOException e) {
            return;
        }
        throw new AssertionError(what + ": expected IOException");
    }

    private static void check(boolean ok, String what) {
        if (!ok) {
            throw new AssertionError(what);
        }
    }

    private static void eq(Object want, Object got, String what) {
        if (!want.equals(got)) {
            throw new AssertionError(what + ": want " + want + ", got " + got);
        }
    }

    interface Case {
        void run() throws Exception;
    }

    public static void main(String[] args) {
        Object[][] cases = {
            {"goldenControlOpenMatchesRust", (Case) ProtoTest::goldenControlOpenMatchesRust},
            {"goldenControlOpenWithTokenParses", (Case) ProtoTest::goldenControlOpenWithTokenParses},
            {"goldenControlOpenedMovedMatchesRust", (Case) ProtoTest::goldenControlOpenedMovedMatchesRust},
            {"goldenControlFocusMatchesRust", (Case) ProtoTest::goldenControlFocusMatchesRust},
            {"goldenImeMatchesRust", (Case) ProtoTest::goldenImeMatchesRust},
            {"goldenAppMatchesRust", (Case) ProtoTest::goldenAppMatchesRust},
            {"goldenHelloKeyboardOff", (Case) ProtoTest::goldenHelloKeyboardOff},
            {"goldenHelloScreenOn", (Case) ProtoTest::goldenHelloScreenOn},
            {"goldenLockedMatchesRust", (Case) ProtoTest::goldenLockedMatchesRust},
            {"goldenLockedSessionMatchesRust", (Case) ProtoTest::goldenLockedSessionMatchesRust},
            {"goldenLockedAgentMatchesRust", (Case) ProtoTest::goldenLockedAgentMatchesRust},
            {"goldenLockQueryMatchesRust", (Case) ProtoTest::goldenLockQueryMatchesRust},
            {"goldenLockStateMatchesRust", (Case) ProtoTest::goldenLockStateMatchesRust},
            {"goldenClipResultMatchesRust", (Case) ProtoTest::goldenClipResultMatchesRust},
            {"goldenClipWriteMatchesRust", (Case) ProtoTest::goldenClipWriteMatchesRust},
            {"goldenUnlockResultMatchesRust", (Case) ProtoTest::goldenUnlockResultMatchesRust},
            {"goldenNotifMatchesRust", (Case) ProtoTest::goldenNotifMatchesRust},
            {"goldenNotifRemovedMatchesRust", (Case) ProtoTest::goldenNotifRemovedMatchesRust},
            {"goldenNotifOpenMatchesRust", (Case) ProtoTest::goldenNotifOpenMatchesRust},
            {"goldenNotifStateMatchesRust", (Case) ProtoTest::goldenNotifStateMatchesRust},
            {"goldenHelloNotificationsOff", (Case) ProtoTest::goldenHelloNotificationsOff},
            {"goldenBlurIsHostOnly", (Case) ProtoTest::goldenBlurIsHostOnly},
            {"goldenUiTreeMatchesRust", (Case) ProtoTest::goldenUiTreeMatchesRust},
            {"goldenUiTreeResultMatchesRust", (Case) ProtoTest::goldenUiTreeResultMatchesRust},
            {"goldenUiTypeMatchesRust", (Case) ProtoTest::goldenUiTypeMatchesRust},
            {"goldenUiTypeResultMatchesRust", (Case) ProtoTest::goldenUiTypeResultMatchesRust},
            {"validNotifKeyMatchesRust", (Case) ProtoTest::validNotifKeyMatchesRust},
            {"linkTypesAddLinkOnly", (Case) ProtoTest::linkTypesAddLinkOnly},
            {"newTypesAndLimits", (Case) ProtoTest::newTypesAndLimits},
            {"goldenAudioBlockMatchesRust", (Case) ProtoTest::goldenAudioBlockMatchesRust},
            {"goldenAudioStateMatchesRust", (Case) ProtoTest::goldenAudioStateMatchesRust},
            {"goldenRecordingMatchesRust", (Case) ProtoTest::goldenRecordingMatchesRust},
            {"goldenOpenAudioOffMatchesRust", (Case) ProtoTest::goldenOpenAudioOffMatchesRust},
            {"kind_4_is_accepted", (Case) ProtoTest::kind_4_is_accepted},
            {"goldenInputPointerMatchesRust", (Case) ProtoTest::goldenInputPointerMatchesRust},
            {"goldenInputKeyMatchesRust", (Case) ProtoTest::goldenInputKeyMatchesRust},
            {"goldenVideoKeyMatchesRust", (Case) ProtoTest::goldenVideoKeyMatchesRust},
            {"writeThenReadRoundTrip", (Case) ProtoTest::writeThenReadRoundTrip},
            {"cleanEofReturnsNull", (Case) ProtoTest::cleanEofReturnsNull},
            {"midFrameEofThrows", (Case) ProtoTest::midFrameEofThrows},
            {"invalidFramesRejected", (Case) ProtoTest::invalidFramesRejected},
            {"inputDecodeMirrorsRust", (Case) ProtoTest::inputDecodeMirrorsRust},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   ProtoTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL ProtoTest." + c[0] + ": " + t);
            }
        }
        System.out.println("ProtoTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
