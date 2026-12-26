package dev.lantern.helper;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.function.Consumer;

/**
 * Every phone setting a session changes: for each, the original ({@code orig}, null = the key was
 * absent) and the value Lantern wrote ({@code set}). Persisted by {@link JournalStore} and handed to
 * {@link Cleanup} before anything is changed. {@link #restore} puts an original back only while the
 * setting still holds the value Lantern wrote, so a change the user made since is never undone.
 *
 * <p>JSON: {@code {"v":2,"entries":[{"ns":..,"key":..,"orig":..|null,"set":..},...]}}. The Plan 1
 * flat form {@code {"ns","key","orig"}} is read as one entry with {@code set "7"}. Plain Java.
 */
public final class Journal {
    static final String IME_NS = "secure";
    static final String IME_KEY = "default_input_method";
    /** {@code secure/enabled_input_methods}: the Lantern keyboard is stripped from whatever is restored. */
    static final String ENABLED_KEY = "enabled_input_methods";
    /** What a Plan 1 (flat) journal's session wrote: stay-awake on every power source. */
    static final String LEGACY_SET = "7";
    /** How long a keyboard select may take to settle before the restore reads it again. */
    static final long SETTLE_MS = 500;
    /** Selects the end check tries (the restore's target again, then other enabled keyboards). */
    static final int MAX_KEYBOARD_TRIES = 3;

    /** One changed setting. {@code orig == null}: absent before. {@code set}: what Lantern wrote. */
    public static final class Entry {
        public final String ns;
        public final String key;
        public final String orig;
        public final String set;

        public Entry(String ns, String key, String orig, String set) {
            this.ns = Objects.requireNonNull(ns, "ns");
            this.key = Objects.requireNonNull(key, "key");
            this.orig = orig;
            this.set = set;
        }

        boolean isIme() {
            return IME_NS.equals(ns) && IME_KEY.equals(key);
        }

        boolean isEnabledImes() {
            return IME_NS.equals(ns) && ENABLED_KEY.equals(key);
        }

        @Override
        public boolean equals(Object o) {
            if (!(o instanceof Entry)) {
                return false;
            }
            Entry e = (Entry) o;
            return ns.equals(e.ns) && key.equals(e.key) && Objects.equals(orig, e.orig) && Objects.equals(set, e.set);
        }

        @Override
        public int hashCode() {
            return Objects.hash(ns, key, orig, set);
        }

        @Override
        public String toString() {
            return ns + "/" + key + "{orig=" + orig + ", set=" + set + "}";
        }
    }

    private final List<Entry> entries;

    public Journal(List<Entry> entries) {
        this.entries = Collections.unmodifiableList(new ArrayList<>(entries));
    }

    public List<Entry> entries() {
        return entries;
    }

    /** The entry for {@code ns/key}, or null. */
    public Entry find(String ns, String key) {
        for (Entry e : entries) {
            if (e.ns.equals(ns) && e.key.equals(key)) {
                return e;
            }
        }
        return null;
    }

    /**
     * Newest change first. An entry whose setting still holds {@code set} gets its original back
     * (the IME through {@link SettingsBackend#selectIme}; an absent original is deleted, never
     * written as "null"); any other value was changed since the session started and is left. Every
     * entry is attempted; the first failure is rethrown after the last one.
     *
     * <p>The Lantern keyboard is never a restore target, even in a journal an older helper wrote:
     * {@code enabled_input_methods} is restored without it (deleted when nothing else is left), a
     * changed list that still holds it loses only that entry, and an IME original that is the
     * Lantern keyboard becomes the first other enabled keyboard, or is deleted when there is none
     * ({@link ImeSetup#cleanImeOrig}). When {@code default_input_method} was deleted, a keyboard is
     * selected after the last entry (the first other enabled one, else {@code ime reset}), never
     * the Lantern one ({@link #resetIme}).
     *
     * <p>When this restore selected or deleted the keyboard, it ends with a keyboard check
     * ({@link #settleKeyboard}): a select that did not hold (a keyboard handing the role back to
     * Lantern's) is tried again, then the other enabled keyboards, and at last the key is deleted.
     * It returns normally only when Lantern's keyboard is not the selected one.
     */
    public void restore(SettingsBackend s, Consumer<String> log) {
        RuntimeException first = null;
        boolean imeDeleted = false;
        boolean imeTouched = false;
        String imeTarget = null;
        for (int i = entries.size() - 1; i >= 0; i--) {
            Entry e = entries.get(i);
            try {
                String now = s.get(e.ns, e.key);
                if (!Objects.equals(now, e.set)) {
                    String stripped = e.isEnabledImes() ? ImeSetup.withoutEnabled(now, ImeSetup.ID) : now;
                    if (!Objects.equals(stripped, now)) {
                        if (stripped == null) {
                            s.delete(e.ns, e.key);
                        } else {
                            s.put(e.ns, e.key, stripped);
                        }
                        log.accept("journal: removed the Lantern keyboard from " + e.ns + "/" + e.key
                            + " (changed since the session started)");
                        continue;
                    }
                    log.accept("journal: " + e.ns + "/" + e.key + " changed since the session started (now " + now
                        + "); left as is");
                    continue;
                }
                String target = e.orig;
                if (e.isEnabledImes()) {
                    target = ImeSetup.withoutEnabled(e.orig, ImeSetup.ID);
                } else if (e.isIme() && ImeSetup.ID.equals(e.orig)) {
                    Entry enabled = find(IME_NS, ENABLED_KEY);
                    String list = enabled != null && enabled.orig != null ? enabled.orig : s.get(IME_NS, ENABLED_KEY);
                    target = ImeSetup.cleanImeOrig(e.orig, list);
                }
                if (e.isIme()) {
                    imeTouched = true;
                    imeTarget = target;
                }
                if (target == null) {
                    s.delete(e.ns, e.key);
                    imeDeleted |= e.isIme();
                } else if (e.isIme()) {
                    s.selectIme(target);
                } else {
                    s.put(e.ns, e.key, target);
                }
                log.accept("journal: restored " + e.ns + "/" + e.key + " to " + (target == null ? "<absent>" : target));
            } catch (RuntimeException ex) {
                log.accept("journal: restoring " + e.ns + "/" + e.key + " failed: " + ex);
                if (first == null) {
                    first = ex;
                }
            }
        }
        if (imeDeleted) {
            resetIme(s, log);
        }
        if (imeTouched) {
            try {
                settleKeyboard(s, log, imeTarget);
            } catch (RuntimeException ex) {
                if (first == null) {
                    first = ex;
                }
            }
        }
        if (first != null) {
            throw first;
        }
    }

    /**
     * The restore's last step when it selected ({@code target}) or deleted ({@code null}) the
     * keyboard: after {@link #SETTLE_MS}, while Lantern's keyboard is the selected one, select
     * {@code target} again once, then each other enabled keyboard in list order, up to
     * {@link #MAX_KEYBOARD_TRIES} selects with a settle after each. If none holds, the key is
     * deleted (never {@code ime reset}, which would also reset the enabled list); if Lantern's is
     * selected even then, this throws so the journal is kept for the next try.
     */
    private static void settleKeyboard(SettingsBackend s, Consumer<String> log, String target) {
        List<String> tried = new ArrayList<>();
        boolean targetAgain = target != null;
        for (int n = 0; n <= MAX_KEYBOARD_TRIES; n++) {
            s.settle(SETTLE_MS);
            if (!ImeSetup.ID.equals(s.get(IME_NS, IME_KEY))) {
                return;
            }
            if (n == MAX_KEYBOARD_TRIES) {
                break;
            }
            String pick = targetAgain ? target : nextEnabled(s.get(IME_NS, ENABLED_KEY), target, tried);
            targetAgain = false;
            if (pick == null) {
                break;
            }
            tried.add(pick);
            log.accept("journal: the Lantern keyboard is selected again after the restore; selecting " + pick);
            try {
                s.selectIme(pick);
            } catch (RuntimeException e) {
                log.accept("journal: selecting " + pick + " failed: " + e);
            }
        }
        s.delete(IME_NS, IME_KEY);
        log.accept("journal: no keyboard held after the restore; default_input_method removed");
        if (ImeSetup.ID.equals(s.get(IME_NS, IME_KEY))) {
            throw new IllegalStateException("the Lantern keyboard is still selected after the restore");
        }
    }

    /**
     * The component of the first entry of the enabled {@code list} that is not Lantern's, not
     * {@code target} and not in {@code tried}; null when there is none.
     */
    static String nextEnabled(String list, String target, List<String> tried) {
        String others = ImeSetup.withoutEnabled(list, ImeSetup.ID);
        if (others == null) {
            return null;
        }
        for (String entry : others.split(":")) {
            int semi = entry.indexOf(';');
            String id = semi < 0 ? entry : entry.substring(0, semi);
            if (!id.isEmpty() && !id.equals(target) && !tried.contains(id)) {
                return id;
            }
        }
        return null;
    }

    /**
     * After the restore deleted {@code default_input_method} (Lantern was the only keyboard, or
     * none was selected before), once every entry is back, so Android has a keyboard now instead
     * of at the next boot. If another keyboard is enabled (e.g. one the user enabled mid-session),
     * it is selected: {@code ime reset} would also reset the enabled list to the system defaults
     * and drop it. Only when the enabled list holds nothing but the Lantern keyboard (or is absent)
     * does {@code ime reset} run; should it pick the Lantern keyboard, that pick is deleted again.
     * Best effort: a failure is logged, the restore itself stands.
     */
    private static void resetIme(SettingsBackend s, Consumer<String> log) {
        try {
            String list = s.get(IME_NS, ENABLED_KEY);
            if (ImeSetup.withoutEnabled(list, ImeSetup.ID) != null) {
                String pick = ImeSetup.cleanImeOrig(null, list);
                s.selectIme(pick);
                log.accept("journal: no keyboard to restore; selected " + pick + " (enabled)");
                return;
            }
            s.resetIme();
            String now = s.get(IME_NS, IME_KEY);
            if (ImeSetup.ID.equals(now)) {
                s.delete(IME_NS, IME_KEY);
                log.accept("journal: ime reset selected the Lantern keyboard; removed");
            } else {
                log.accept("journal: ime reset; keyboard now " + (now == null ? "<none>" : now));
            }
        } catch (RuntimeException ex) {
            log.accept("journal: selecting a keyboard after the restore failed: " + ex);
        }
    }

    public String toJson() {
        StringBuilder b = new StringBuilder("{\"v\":2,\"entries\":[");
        for (int i = 0; i < entries.size(); i++) {
            Entry e = entries.get(i);
            if (i > 0) {
                b.append(',');
            }
            b.append("{\"ns\":").append(quote(e.ns)).append(",\"key\":").append(quote(e.key))
                .append(",\"orig\":").append(quote(e.orig)).append(",\"set\":").append(quote(e.set)).append('}');
        }
        return b.append("]}").toString();
    }

    /** Parses the v2 form, or the Plan 1 flat form as a single stay-awake entry. */
    public static Journal parse(String json) {
        Parser p = new Parser(json);
        p.ws();
        p.expect('{');
        Map<String, Object> top = p.objectBody(true);
        p.ws();
        if (!p.atEnd()) {
            throw new IllegalArgumentException("trailing json: " + json);
        }
        if (!top.containsKey("v")) {
            Map<String, String> flat = strings(top, json);
            return new Journal(Collections.singletonList(entry(flat, false, json)));
        }
        if (!"2".equals(top.get("v")) || !(top.get("entries") instanceof List)) {
            throw new IllegalArgumentException("unsupported journal: " + json);
        }
        List<Entry> out = new ArrayList<>();
        for (Object o : (List<?>) top.get("entries")) {
            out.add(entry(strings(asMap(o, json), json), true, json));
        }
        return new Journal(out);
    }

    private static Entry entry(Map<String, String> m, boolean v2, String json) {
        String[] keys = v2 ? new String[] {"ns", "key", "orig", "set"} : new String[] {"ns", "key", "orig"};
        for (String k : keys) {
            if (!m.containsKey(k)) {
                throw new IllegalArgumentException("journal entry missing " + k + ": " + json);
            }
        }
        if (m.get("ns") == null || m.get("key") == null) {
            throw new IllegalArgumentException("journal ns/key null: " + json);
        }
        return new Entry(m.get("ns"), m.get("key"), m.get("orig"), v2 ? m.get("set") : LEGACY_SET);
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Object> asMap(Object o, String json) {
        if (!(o instanceof Map)) {
            throw new IllegalArgumentException("journal entry not an object: " + json);
        }
        return (Map<String, Object>) o;
    }

    private static Map<String, String> strings(Map<String, Object> m, String json) {
        Map<String, String> out = new HashMap<>();
        for (Map.Entry<String, Object> e : m.entrySet()) {
            if (e.getValue() != null && !(e.getValue() instanceof String)) {
                throw new IllegalArgumentException("journal value of " + e.getKey() + " not a string: " + json);
            }
            out.put(e.getKey(), (String) e.getValue());
        }
        return out;
    }

    // --- minimal JSON: an object of string/null/integer values, and (top level only) one array of
    // such flat objects ---

    static String quote(String s) {
        if (s == null) {
            return "null";
        }
        StringBuilder b = new StringBuilder("\"");
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '"':
                    b.append("\\\"");
                    break;
                case '\\':
                    b.append("\\\\");
                    break;
                case '\n':
                    b.append("\\n");
                    break;
                case '\r':
                    b.append("\\r");
                    break;
                case '\t':
                    b.append("\\t");
                    break;
                default:
                    if (c < 0x20) {
                        b.append(String.format("\\u%04x", (int) c));
                    } else {
                        b.append(c);
                    }
            }
        }
        return b.append('"').toString();
    }

    private static final class Parser {
        private final String s;
        private int pos;

        Parser(String s) {
            this.s = s;
        }

        boolean atEnd() {
            return pos == s.length();
        }

        /** After '{'. Values: string, null, a non-negative integer (as its text), or, if {@code nested}, an array of flat objects. */
        Map<String, Object> objectBody(boolean nested) {
            Map<String, Object> m = new HashMap<>();
            ws();
            if (peek() == '}') {
                pos++;
                return m;
            }
            while (true) {
                ws();
                String k = string();
                ws();
                expect(':');
                ws();
                Object v;
                char c = peek();
                if (s.startsWith("null", pos)) {
                    pos += 4;
                    v = null;
                } else if (c == '"') {
                    v = string();
                } else if (c >= '0' && c <= '9') {
                    int start = pos;
                    while (pos < s.length() && Character.isDigit(s.charAt(pos))) {
                        pos++;
                    }
                    v = s.substring(start, pos);
                } else if (c == '[' && nested) {
                    pos++;
                    v = array();
                } else {
                    throw new IllegalArgumentException("bad json value at " + pos + ": " + s);
                }
                if (m.containsKey(k)) {
                    throw new IllegalArgumentException("duplicate key " + k + ": " + s);
                }
                m.put(k, v);
                ws();
                c = peek();
                pos++;
                if (c == '}') {
                    return m;
                }
                if (c != ',') {
                    throw new IllegalArgumentException("bad json at " + (pos - 1) + ": " + s);
                }
            }
        }

        /** After '['. Flat objects only. */
        List<Object> array() {
            List<Object> out = new ArrayList<>();
            ws();
            if (peek() == ']') {
                pos++;
                return out;
            }
            while (true) {
                ws();
                expect('{');
                out.add(objectBody(false));
                ws();
                char c = peek();
                pos++;
                if (c == ']') {
                    return out;
                }
                if (c != ',') {
                    throw new IllegalArgumentException("bad json at " + (pos - 1) + ": " + s);
                }
            }
        }

        String string() {
            expect('"');
            StringBuilder b = new StringBuilder();
            while (true) {
                char c = peek();
                pos++;
                if (c == '"') {
                    return b.toString();
                }
                if (c != '\\') {
                    b.append(c);
                    continue;
                }
                char e = peek();
                pos++;
                switch (e) {
                    case '"':
                    case '\\':
                    case '/':
                        b.append(e);
                        break;
                    case 'n':
                        b.append('\n');
                        break;
                    case 'r':
                        b.append('\r');
                        break;
                    case 't':
                        b.append('\t');
                        break;
                    case 'b':
                        b.append('\b');
                        break;
                    case 'f':
                        b.append('\f');
                        break;
                    case 'u':
                        if (pos + 4 > s.length()) {
                            throw new IllegalArgumentException("bad \\u escape: " + s);
                        }
                        try {
                            b.append((char) Integer.parseInt(s.substring(pos, pos + 4), 16));
                        } catch (NumberFormatException ex) {
                            throw new IllegalArgumentException("bad \\u escape: " + s, ex);
                        }
                        pos += 4;
                        break;
                    default:
                        throw new IllegalArgumentException("bad escape \\" + e + ": " + s);
                }
            }
        }

        char peek() {
            if (pos >= s.length()) {
                throw new IllegalArgumentException("truncated json: " + s);
            }
            return s.charAt(pos);
        }

        void expect(char c) {
            if (peek() != c) {
                throw new IllegalArgumentException("expected '" + c + "' at " + pos + ": " + s);
            }
            pos++;
        }

        void ws() {
            while (pos < s.length() && Character.isWhitespace(s.charAt(pos))) {
                pos++;
            }
        }
    }
}
