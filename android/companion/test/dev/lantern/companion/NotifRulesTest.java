package dev.lantern.companion;

import dev.lantern.helper.Msg;
import dev.lantern.helper.Proto;

import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;

/**
 * Host-JVM tests for {@link NotifRules}: the S8 forward filter, the caps, the opaque key and the
 * {@code notif}/{@code notif_ready} messages. Android classes must never be loaded here. Fixtures
 * are synthetic text only.
 */
public final class NotifRulesTest {
    /** A forwardable chat notification as S8 measured it (importance 3, user 0). */
    static NotifRules.Facts chat() {
        NotifRules.Facts f = new NotifRules.Facts();
        f.importance = 3;
        f.matchesFilter = true;
        f.user = 0;
        f.pkg = "com.example.chat";
        f.channel = "messages";
        return f;
    }

    static void skipMatchesSpikeS8() {
        // Forwarded classes.
        check(!NotifRules.skip(chat(), false), "chat (importance 3) is forwarded");
        NotifRules.Facts otp = chat();
        otp.importance = 4;
        check(!NotifRules.skip(otp, false), "otp (high importance) is forwarded");
        NotifRules.Facts noIntent = chat(); // a missing content intent is not a filter field
        check(!NotifRules.skip(noIntent, false), "no-intent is forwarded");
        NotifRules.Facts unspecified = chat();
        unspecified.importance = NotifRules.IMPORTANCE_UNSPECIFIED;
        check(!NotifRules.skip(unspecified, false), "unspecified importance is forwarded");

        // Skipped classes.
        NotifRules.Facts progress = chat();
        progress.progressMax = 100;
        check(NotifRules.skip(progress, false), "progress (max 100) is skipped");
        NotifRules.Facts indeterminate = chat();
        indeterminate.progressIndeterminate = true;
        check(NotifRules.skip(indeterminate, false), "indeterminate progress is skipped");
        NotifRules.Facts ongoing = chat();
        ongoing.ongoing = true;
        check(NotifRules.skip(ongoing, false), "ongoing is skipped");
        NotifRules.Facts silent = chat();
        silent.importance = 2;
        check(NotifRules.skip(silent, false), "silent (importance 2) is skipped");
        NotifRules.Facts summary = chat();
        summary.groupSummary = true;
        check(NotifRules.skip(summary, false), "group summary is skipped");
        NotifRules.Facts suspended = chat();
        suspended.suspended = true;
        check(NotifRules.skip(suspended, false), "suspended is skipped");
        NotifRules.Facts dnd = chat();
        dnd.matchesFilter = false;
        check(NotifRules.skip(dnd, false), "DND-filtered is skipped");
        NotifRules.Facts local = chat();
        local.localOnly = true;
        check(NotifRules.skip(local, false), "local-only is skipped");
        NotifRules.Facts system = chat();
        system.user = -1;
        check(NotifRules.skip(system, false), "user -1 is skipped");

        // The companion's own.
        NotifRules.Facts own = chat();
        own.pkg = "dev.lantern.companion";
        check(NotifRules.skip(own, false), "the companion's own is skipped");
        check(NotifRules.skip(own, true), "the companion's own off the test channel is skipped");
        NotifRules.Facts test = chat();
        test.pkg = "dev.lantern.companion";
        test.channel = NotifRules.TEST_CHANNEL;
        check(NotifRules.skip(test, false), "lantern-test without the test screen is skipped");
        check(!NotifRules.skip(test, true), "lantern-test with the test screen enabled is forwarded");
        NotifRules.Facts other = chat();
        other.channel = NotifRules.TEST_CHANNEL; // another app's channel of the same name
        check(!NotifRules.skip(other, false), "another app's lantern-test channel is just a channel");
        eq("lantern-test", NotifRules.TEST_CHANNEL, "test channel");
        eq("notification access not granted", NotifRules.NOT_GRANTED, "msg");
    }

    static String repeat(String s, int n) {
        StringBuilder b = new StringBuilder();
        for (int i = 0; i < n; i++) {
            b.append(s);
        }
        return b.toString();
    }

    static int utf8(String s) {
        return s.getBytes(StandardCharsets.UTF_8).length;
    }

    /** Decodes {@code s}'s UTF-8 strictly: a split code point would fail here. */
    static void decodesCleanly(String s, String what) {
        try {
            StandardCharsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT)
                .decode(ByteBuffer.wrap(s.getBytes(StandardCharsets.UTF_8)));
        } catch (CharacterCodingException e) {
            throw new AssertionError(what + ": does not decode cleanly");
        }
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (Character.isHighSurrogate(c)) {
                check(i + 1 < s.length() && Character.isLowSurrogate(s.charAt(i + 1)), what + ": split pair");
                i++;
            } else {
                check(!Character.isLowSurrogate(c), what + ": lone low surrogate");
            }
        }
    }

    static void cutKeepsWholeCharacters() {
        String checks = "a" + repeat("\u2713", 600); // 1 + 1800 bytes
        String c = NotifRules.cut(checks, 1024);
        check(utf8(c) <= 1024, "at most 1024 bytes, got " + utf8(c));
        eq(1 + 341 * 3, utf8(c), "the longest whole-character prefix");
        check(checks.startsWith(c), "a prefix");
        decodesCleanly(c, "checks");

        // A surrogate-pair emoji (4 bytes) straddling the edge is dropped whole.
        String emoji = repeat("x", 1022) + "\uD83D\uDE00" + "tail";
        String e = NotifRules.cut(emoji, 1024);
        eq(repeat("x", 1022), e, "emoji at the edge is not split");
        decodesCleanly(e, "emoji");
        eq(repeat("x", 1020) + "\uD83D\uDE00", NotifRules.cut(repeat("x", 1020) + "\uD83D\uDE00y", 1024),
            "emoji that fits is kept");

        eq("", NotifRules.cut(null, 1024), "null");
        eq("Synthetic title", NotifRules.cut("Synthetic title", 1024), "short unchanged");
        eq("", NotifRules.cut("\u2713", 2), "nothing fits");
    }

    static void opaqueKeyIsStableHexPerSalt() {
        byte[] salt = new byte[32];
        for (int i = 0; i < salt.length; i++) {
            salt[i] = (byte) i;
        }
        byte[] other = salt.clone();
        other[0] = 99;
        String androidKey = "0|com.example.chat|7|lanterntag|10123";
        String k = NotifRules.opaqueKey(salt, androidKey);
        check(k.matches("[0-9a-f]{32}"), "32 lowercase hex: " + k);
        check(Proto.validNotifKey(k), "a valid notif key");
        eq(k, NotifRules.opaqueKey(salt.clone(), androidKey), "stable for the same salt and key");
        check(!k.equals(NotifRules.opaqueKey(other, androidKey)), "another salt gives another key");
        check(!k.equals(NotifRules.opaqueKey(salt, androidKey + "x")), "another key gives another key");
        check(!k.contains("example") && !k.contains("chat") && !k.contains("lanterntag"), "no pkg or tag");
    }

    static void notifMsgCapsAndOmitsSilent() throws Exception {
        String big = repeat("t", 2000);
        Msg m = NotifRules.notif("0123456789abcdef0123456789abcdef", "com.example.chat", 0, big, "Synthetic text",
            1794960000000L, false);
        eq("notif", m.t, "t");
        eq(1024, utf8(m.str("title")), "title capped at 1024 bytes");
        eq("Synthetic text", m.str("text"), "text");
        eq("com.example.chat", m.str("pkg"), "pkg");
        eq(0L, m.num("user"), "user");
        eq(1794960000000L, m.num("when"), "when");
        check(!m.fields().containsKey("silent"), "silent false is absent");
        eq("[key, pkg, user, title, text, when]", m.fields().keySet().toString(), "field order");

        Msg s = NotifRules.notif("0123456789abcdef0123456789abcdef", "com.example.chat", 10, null,
            repeat("y", 5000), -5, true);
        eq(Boolean.TRUE, s.fields().get("silent"), "silent true is Boolean.TRUE");
        eq(0L, s.num("when"), "when -5 gives 0");
        eq("", s.str("title"), "null title is empty");
        eq(4096, utf8(s.str("text")), "text capped at 4096 bytes");
        eq(10L, s.num("user"), "work-profile user");
    }

    static void readyMsgSaysWhyNot() throws Exception {
        Msg ok = NotifRules.ready(true);
        eq("notif_ready", ok.t, "t");
        eq(Boolean.TRUE, ok.fields().get("ok"), "ok");
        check(!ok.fields().containsKey("msg"), "no msg when connected");
        Msg no = NotifRules.ready(false);
        eq(Boolean.FALSE, no.fields().get("ok"), "not ok");
        eq(NotifRules.NOT_GRANTED, no.str("msg"), "why");
    }

    /** F3: the trampoline never acts on the phone's own screen (display 0), nor a bad id. */
    static void openRefusesThePhonesOwnDisplay() {
        check(!NotifRules.openOnDisplay(0), "display 0 (the phone's own screen) is refused");
        check(!NotifRules.openOnDisplay(-1), "an invalid display is refused");
        check(NotifRules.openOnDisplay(1), "a Lantern display");
        check(NotifRules.openOnDisplay(42), "another Lantern display");
    }

    /** F4: a notif Msg prints field names and sizes only, never the title or the text. */
    static void notifMsgPrintsNoText() {
        Msg m = NotifRules.notif("0123456789abcdef0123456789abcdef", "com.example.chat", 0,
            "Synthetic title lantern-test-ttl", "Synthetic text lantern-test-txt", 1794960000000L, true);
        String s = m.toString();
        check(!s.contains("lantern-test-ttl") && !s.contains("Synthetic"), "the title is printed: " + s.length() + " chars");
        check(!s.contains("lantern-test-txt"), "the text is printed: " + s.length() + " chars");
        check(!s.contains("0123456789abcdef") && !s.contains("com.example"), "a value is printed: " + s.length() + " chars");
        check(s.startsWith("notif{") && s.contains("title=<32 chars>") && s.contains("text=<31 chars>"),
            "names and sizes: " + s.replaceAll("[^a-z_{}=<>, 0-9]", "?").length() + " chars");
    }

    static void testNotifyExtras() {
        eq(Integer.valueOf(0), NotifRules.testId("0"), "zero");
        eq(Integer.valueOf(999999), NotifRules.testId("999999"), "six digits");
        eq(null, NotifRules.testId("1000000"), "seven digits");
        eq(null, NotifRules.testId("-1"), "negative");
        eq(null, NotifRules.testId(""), "empty");
        eq(null, NotifRules.testId(null), "missing");
        eq(null, NotifRules.testId("1a"), "not decimal");
        eq(null, NotifRules.testId("\u0661"), "non-ASCII digit");
        check(NotifRules.validMarker("lantern-test-40.a_1"), "marker");
        check(!NotifRules.validMarker(""), "empty marker");
        check(!NotifRules.validMarker(null), "missing marker");
        check(!NotifRules.validMarker("a b"), "space");
        check(!NotifRules.validMarker(repeat("m", 65)), "too long");
    }

    /** R10 M3: cancel works with the test screen off; posting still needs it on. */
    static void testNotifyCancelNeedsNoTestScreen() {
        check(NotifRules.testNotifyAllowed("cancel", false), "cancel with the test screen off");
        check(NotifRules.testNotifyAllowed("cancel", true), "cancel with the test screen on");
        check(!NotifRules.testNotifyAllowed("post", false), "post with the test screen off is refused");
        check(NotifRules.testNotifyAllowed("post", true), "post with the test screen on");
        check(!NotifRules.testNotifyAllowed("other", true), "unknown op");
        check(!NotifRules.testNotifyAllowed(null, true), "missing op");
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
            {"skipMatchesSpikeS8", (Case) NotifRulesTest::skipMatchesSpikeS8},
            {"cutKeepsWholeCharacters", (Case) NotifRulesTest::cutKeepsWholeCharacters},
            {"opaqueKeyIsStableHexPerSalt", (Case) NotifRulesTest::opaqueKeyIsStableHexPerSalt},
            {"notifMsgCapsAndOmitsSilent", (Case) NotifRulesTest::notifMsgCapsAndOmitsSilent},
            {"readyMsgSaysWhyNot", (Case) NotifRulesTest::readyMsgSaysWhyNot},
            {"openRefusesThePhonesOwnDisplay", (Case) NotifRulesTest::openRefusesThePhonesOwnDisplay},
            {"notifMsgPrintsNoText", (Case) NotifRulesTest::notifMsgPrintsNoText},
            {"testNotifyExtras", (Case) NotifRulesTest::testNotifyExtras},
            {"testNotifyCancelNeedsNoTestScreen", (Case) NotifRulesTest::testNotifyCancelNeedsNoTestScreen},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   NotifRulesTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL NotifRulesTest." + c[0] + ": " + t);
            }
        }
        System.out.println("NotifRulesTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
