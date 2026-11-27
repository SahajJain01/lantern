package dev.lantern.helper;

import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.lang.reflect.Field;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Host-JVM tests for {@link Router} over a real loopback TCP socket, with fake displays, injector and
 * session. Android classes must never be loaded here.
 */
public final class RouterTest {
    static final String TOKEN = "0123456789abcdef0123456789abcdef";
    static final TestCodec CODEC = new TestCodec();

    static final class FakeHandle implements DisplayHandle {
        final Rig rig;
        final int win;
        final VideoSink sink;
        volatile int w;
        volatile int h;
        volatile boolean vanished;
        volatile boolean failOnClose;
        volatile StreamListener streamListener;
        volatile ResizeListener resizeListener;
        volatile String closeThread;
        volatile int keyframes;
        volatile boolean moved;
        volatile boolean work;

        FakeHandle(Rig rig, int win, int w, int h, VideoSink sink) {
            this.rig = rig;
            this.win = win;
            this.w = w;
            this.h = h;
            this.sink = sink;
        }

        @Override
        public int displayId() {
            return 10 + win;
        }

        @Override
        public int taskId() {
            return 100 + win;
        }

        @Override
        public String codec() {
            return "h264";
        }

        @Override
        public int width() {
            return w;
        }

        @Override
        public int height() {
            return h;
        }

        @Override
        public void resize(int nw, int nh, int dpi) {
            rig.event("resize " + win + " " + nw + "x" + nh + "/" + dpi);
            w = nw;
            h = nh;
        }

        @Override
        public boolean moved() {
            return moved;
        }

        @Override
        public boolean work() {
            return work;
        }

        @Override
        public boolean taskVanished() {
            return vanished;
        }

        @Override
        public void requestKeyframe() {
            keyframes++;
        }

        @Override
        public void setStreamListener(StreamListener l) {
            streamListener = l;
        }

        @Override
        public void setResizeListener(ResizeListener l) {
            resizeListener = l;
        }

        @Override
        public void close() {
            if (closeThread != null) {
                return; // idempotent, like AppDisplay
            }
            closeThread = Thread.currentThread().getName();
            if (failOnClose && streamListener != null) {
                // AppDisplay can report a stream failure while a normal close tears the codec down.
                streamListener.streamFailed(win, "codec released during close");
            }
            rig.event("close " + win);
        }
    }

    static final class Rig implements AutoCloseable {
        final List<String> events = Collections.synchronizedList(new ArrayList<>());
        final Map<Integer, FakeHandle> handles = new ConcurrentHashMap<>();
        final Socket client;
        final Socket server;
        final DataOutputStream out;
        final DataInputStream in;
        final Thread thread;
        final List<Proto.Frame> video = Collections.synchronizedList(new ArrayList<>());
        /** The router's log lines. */
        final List<String> logs = Collections.synchronizedList(new ArrayList<>());
        volatile boolean failOnCloseNext;
        /** {@link Router#keyboardWanted()} as the session starter saw it; null before it ran. */
        volatile Boolean keyboardAtStart;
        /** {@link Router#screenOffWanted()} as the session starter saw it; null before it ran. */
        volatile Boolean screenOffAtStart;
        /** {@link Router#notificationsWanted()} as the session starter saw it; null before it ran. */
        volatile Boolean notificationsAtStart;

        Rig() throws IOException {
            this(r -> { });
        }

        /** {@code setup} configures the router (hooks) before it starts. */
        Rig(java.util.function.Consumer<Router> setup) throws IOException {
            try (ServerSocket ss = new ServerSocket(0, 1, InetAddress.getLoopbackAddress())) {
                client = new Socket(InetAddress.getLoopbackAddress(), ss.getLocalPort());
                server = ss.accept();
            }
            client.setSoTimeout(3000);
            out = new DataOutputStream(client.getOutputStream());
            in = new DataInputStream(client.getInputStream());
            AppDisplayFactory factory = (win, pkg, user, w, h, dpi, sink) -> {
                event("open " + win + " " + pkg + " u" + user + " " + w + "x" + h + "/" + dpi);
                if (pkg.equals("bad.pkg")) {
                    throw new IllegalArgumentException("no launch intent for bad.pkg");
                }
                // The encoder's config packet arrives while open is still running.
                sink.packet(win, 0, true, false, ByteBuffer.wrap(new byte[] {0, 0, 0, 1, 0x40}));
                FakeHandle fh = new FakeHandle(this, win, w, h, sink);
                fh.failOnClose = failOnCloseNext;
                fh.moved = pkg.equals("moved.pkg");
                fh.work = pkg.equals("com.android.files"); // the fake work-profile app
                handles.put(win, fh);
                return fh;
            };
            Injector injector = new Injector() {
                @Override
                public void inject(int displayId, int w, int h, Proto.InputEvent e) {
                    String what = e instanceof Proto.Pointer ? "pointer" : e instanceof Proto.Key ? "key" : "scroll";
                    event("inject " + what + " display=" + displayId + " " + w + "x" + h);
                }

                @Override
                public void focus(int taskId) {
                    event("focus task=" + taskId);
                }
            };
            Router[] self = {null};
            Router r = new Router(new DataInputStream(server.getInputStream()),
                new DataOutputStream(server.getOutputStream()), factory, injector, CODEC, TOKEN,
                () -> {
                    keyboardAtStart = self[0].keyboardWanted();
                    screenOffAtStart = self[0].screenOffWanted();
                    notificationsAtStart = self[0].notificationsWanted();
                    event("session start");
                    return () -> event("session close");
                },
                () -> {
                    event("transport close");
                    server.close();
                },
                logs::add);
            self[0] = r;
            setup.accept(r);
            thread = new Thread(r::run, "router");
            thread.start();
        }

        void event(String e) {
            events.add(e);
        }

        void send(int stream, String json) throws IOException {
            Proto.write(out, Proto.KIND_CONTROL, stream, json.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        }

        void hello() throws IOException {
            send(0, "{\"t\":\"hello\",\"version\":1,\"token\":\"" + TOKEN + "\"}");
            Msg m = control(0);
            eq("hello", m.t, "hello reply");
            eq(1L, m.num("version"), "hello version");
            eq("", m.str("token"), "hello token");
        }

        FakeHandle open(int win) throws IOException {
            send(win, "{\"t\":\"open\",\"pkg\":\"com.android.settings\",\"user\":0,\"w\":1280,\"h\":800,\"dpi\":160}");
            Msg m = control(win);
            eq("opened", m.t, "opened");
            return handles.get(win);
        }

        /** Next frame; Video frames are recorded and skipped. */
        Proto.Frame frame() throws IOException {
            while (true) {
                Proto.Frame f = Proto.read(in);
                if (f == null || f.kind != Proto.KIND_VIDEO) {
                    return f;
                }
                video.add(f);
            }
        }

        Msg control(int stream) throws IOException {
            Proto.Frame f = frame();
            check(f != null, "expected a control frame, got EOF");
            eq(Proto.KIND_CONTROL, f.kind, "kind");
            eq(stream, f.stream, "stream of " + new String(f.payload, java.nio.charset.StandardCharsets.UTF_8));
            return CODEC.decode(f.payload);
        }

        void awaitExit(long ms) throws InterruptedException {
            thread.join(ms);
            check(!thread.isAlive(), "router still running after " + ms + " ms");
        }

        /** Polls until {@code cond} holds or {@code ms} passes. */
        static void await(String what, long ms, java.util.function.BooleanSupplier cond) throws InterruptedException {
            long end = System.currentTimeMillis() + ms;
            while (!cond.getAsBoolean()) {
                if (System.currentTimeMillis() > end) {
                    throw new AssertionError("timed out waiting for " + what);
                }
                Thread.sleep(10);
            }
        }

        @Override
        public void close() throws Exception {
            client.close();
            thread.join(5000);
        }
    }

    static void rejectsWrongToken() throws Exception {
        try (Rig r = new Rig()) {
            r.send(0, "{\"t\":\"hello\",\"version\":1,\"token\":\"ffffffffffffffffffffffffffffffff\"}");
            Msg m = r.control(0);
            eq("error", m.t, "reply");
            check(m.str("msg").contains("token"), "msg explains token: " + m.str("msg"));
            r.awaitExit(2000);
            check(r.frame() == null, "EOF after error");
            check(!r.events.contains("session start"), "session must not start: " + r.events);
        }
    }

    static void rejectsWrongVersion() throws Exception {
        try (Rig r = new Rig()) {
            r.send(0, "{\"t\":\"hello\",\"version\":2,\"token\":\"" + TOKEN + "\"}");
            Msg m = r.control(0);
            eq("error", m.t, "reply");
            check(m.str("msg").startsWith("protocol version mismatch: helper speaks 1, host sent 2"),
                "msg explains version: " + m.str("msg"));
            // Structured, so lanternd fails hard (exit 3) instead of retrying (I1).
            eq("version", m.str("code"), "error code");
            eq(1L, m.num("version"), "helper's own version");
            eq("[msg, code, version]", m.fields().keySet().toString(), "field order");
            r.awaitExit(2000);
            check(!r.events.contains("session start"), "session must not start: " + r.events);
        }
    }

    static void helloKeyboardFalseReachesStarter() throws Exception {
        try (Rig r = new Rig()) {
            r.send(0, "{\"t\":\"hello\",\"version\":1,\"token\":\"" + TOKEN + "\",\"keyboard\":false}");
            Msg m = r.control(0);
            eq("hello", m.t, "hello reply");
            eq(Boolean.FALSE, r.keyboardAtStart, "the starter sees keyboard=false");
        }
    }

    static void helloScreenOffFalseReachesStarter() throws Exception {
        try (Rig r = new Rig()) {
            r.send(0, "{\"t\":\"hello\",\"version\":1,\"token\":\"" + TOKEN + "\",\"screen_off\":false}");
            Msg m = r.control(0);
            eq("hello", m.t, "hello reply");
            eq(Boolean.FALSE, r.screenOffAtStart, "the starter sees screen_off=false");
            eq(Boolean.TRUE, r.keyboardAtStart, "keyboard still defaults to true");
        }
    }

    static void helloScreenOffAbsentIsTrue() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            eq(Boolean.TRUE, r.screenOffAtStart, "absent screen_off means true");
        }
    }

    static void helloScreenOffNotBooleanIsProtocolError() throws Exception {
        try (Rig r = new Rig()) {
            r.send(0, "{\"t\":\"hello\",\"version\":1,\"token\":\"" + TOKEN + "\",\"screen_off\":0}");
            Msg m = r.control(0);
            eq("error", m.t, "reply to screen_off=0");
            check(m.str("msg").contains("screen_off"), "msg names screen_off: " + m.str("msg"));
            r.awaitExit(2000);
            check(!r.events.contains("session start"), "session must not start: " + r.events);
        }
    }

    static void helloKeyboardAbsentIsTrue() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            eq(Boolean.TRUE, r.keyboardAtStart, "absent keyboard means true");
        }
    }

    static void helloKeyboardNotBooleanIsProtocolError() throws Exception {
        for (String bad : new String[] {"1", "\"false\""}) {
            try (Rig r = new Rig()) {
                r.send(0, "{\"t\":\"hello\",\"version\":1,\"token\":\"" + TOKEN + "\",\"keyboard\":" + bad + "}");
                Msg m = r.control(0);
                eq("error", m.t, "reply to keyboard=" + bad);
                check(m.str("msg").contains("keyboard"), "msg names keyboard: " + m.str("msg"));
                r.awaitExit(2000);
                check(!r.events.contains("session start"), "session must not start: " + r.events);
            }
        }
    }

    static void requiresHelloFirst() throws Exception {
        try (Rig r = new Rig()) {
            r.send(1, "{\"t\":\"open\",\"pkg\":\"com.android.settings\",\"user\":0,\"w\":1,\"h\":1,\"dpi\":1}");
            eq("error", r.control(0).t, "reply");
            r.awaitExit(2000);
            check(r.handles.isEmpty(), "nothing opened");
        }
    }

    static void helloStartsSessionAndReplies() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            check(r.events.contains("session start"), "session started: " + r.events);
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            eq("session close", r.events.get(r.events.size() - 1), "session closed last");
        }
    }

    static void onSessionUpRunsAfterHelloReply() throws Exception {
        Router[] router = {null};
        try (Rig r = new Rig(rt -> {
            router[0] = rt;
            rt.setOnSessionUp(() -> rt.sendSession(Msg.of("companion").put("state", "ready")));
            // e.g. the companion's catalogue, relayed while the session is still starting
            check(rt.sendSession(Msg.of("app").put("pkg", "early.pkg")), "early sendSession accepted");
        })) {
            r.hello(); // the hello reply comes first
            Msg m = r.control(0);
            eq("companion", m.t, "hook's message follows the hello reply");
            eq("ready", m.str("state"), "state");
            Msg early = r.control(0);
            eq("app", early.t, "message sent before session-up is held until after the hook");
            eq("early.pkg", early.str("pkg"), "early pkg");
            check(router[0].sendSession(Msg.of("app").put("pkg", "live.pkg")), "live sendSession");
            eq("live.pkg", r.control(0).str("pkg"), "live message sent directly");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            check(!router[0].sendSession(Msg.of("companion").put("state", "ready")), "sendSession after exit is false");
        }
    }

    static void setExtrasAcceptsHandler() throws Exception {
        try (Rig r = new Rig(rt -> rt.setExtras(new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
            }

            @Override
            public void clip(String text) {
            }
        }))) {
            r.hello();
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    /** Extras that record {@code "op text"} (test-only: the real relay never logs text). */
    static Router.Extras recording(List<String> got) {
        return new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
                got.add(op + " " + text);
            }

            @Override
            public void clip(String text) {
                got.add("clip " + text);
            }
        };
    }

    static void imeOnLiveWindowReachesExtras() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(recording(got)))) {
            r.hello();
            r.open(2);
            r.send(2, "{\"t\":\"ime\",\"op\":\"compose\",\"text\":\"vi\u1ec7\"}");
            r.send(2, "{\"t\":\"ime\",\"op\":\"commit\",\"text\":\"vi\u1ec7t\"}");
            r.send(2, "{\"t\":\"ime\",\"op\":\"finish\",\"text\":\"\"}");
            // A whole MAX_IME_TEXT is still fine.
            char[] max = new char[Proto.MAX_IME_TEXT];
            java.util.Arrays.fill(max, 'a');
            r.send(2, "{\"t\":\"ime\",\"op\":\"commit\",\"text\":\"" + new String(max) + "\"}");
            Rig.await("4 ime calls", 2000, () -> got.size() == 4);
            eq("compose vi\u1ec7", got.get(0), "compose");
            eq("commit vi\u1ec7t", got.get(1), "commit");
            eq("finish ", got.get(2), "finish");
            eq("commit " + new String(max), got.get(3), "max-size commit");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    /** Each ime carries the display of the window it was typed in, so the companion can refuse another window's editor. */
    static void imeCarriesItsWindowsDisplay() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
                got.add(display + " " + op + " " + text);
            }

            @Override
            public void clip(String text) {
            }
        }))) {
            r.hello();
            r.open(1);
            r.open(2);
            r.send(2, "{\"t\":\"ime\",\"op\":\"commit\",\"text\":\"two\"}");
            r.send(1, "{\"t\":\"ime\",\"op\":\"commit\",\"text\":\"one\"}");
            Rig.await("2 ime calls", 2000, () -> got.size() == 2);
            eq("12 commit two", got.get(0), "win 2's display");
            eq("11 commit one", got.get(1), "win 1's display");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    static void imeForUnknownWindowIgnored() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(recording(got)))) {
            r.hello();
            r.send(7, "{\"t\":\"ime\",\"op\":\"commit\",\"text\":\"lost\"}"); // never opened
            r.open(1);
            r.send(1, "{\"t\":\"close\"}");
            eq("closed", r.control(1).t, "closed");
            r.send(1, "{\"t\":\"ime\",\"op\":\"commit\",\"text\":\"late\"}"); // already closed
            r.open(3); // the session survives both
            r.send(3, "{\"t\":\"ime\",\"op\":\"commit\",\"text\":\"ok\"}");
            Rig.await("the live window's ime", 2000, () -> got.size() == 1);
            Thread.sleep(100);
            eq(Collections.singletonList("commit ok"), new ArrayList<>(got), "only the live window's ime");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    static void imeUnknownOpIsAnError() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(recording(got)))) {
            r.hello();
            r.open(1);
            r.send(1, "{\"t\":\"ime\",\"op\":\"delete\",\"text\":\"\"}");
            Msg e = r.control(0);
            eq("error", e.t, "error");
            check(e.str("msg").contains("op"), "msg names the op: " + e.str("msg"));
            r.awaitExit(2000);
            check(got.isEmpty(), "nothing reached extras: " + got);
        }
    }

    static void imeTextOverLimitIsAnError() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(recording(got)))) {
            r.hello();
            r.open(1);
            // MAX_IME_TEXT - 1 ASCII bytes plus one 2-byte char: one UTF-8 byte over the limit,
            // although only MAX_IME_TEXT chars long.
            char[] over = new char[Proto.MAX_IME_TEXT];
            java.util.Arrays.fill(over, 'a');
            over[0] = '\u00e9';
            r.send(1, "{\"t\":\"ime\",\"op\":\"commit\",\"text\":\"" + new String(over) + "\"}");
            Msg e = r.control(0);
            eq("error", e.t, "error");
            check(e.str("msg").contains("MAX_IME_TEXT") || e.str("msg").contains("text"), "msg: " + e.str("msg"));
            r.awaitExit(2000);
            check(got.isEmpty(), "nothing reached extras");
        }
    }

    static void clipOnStream0ReachesExtras() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(recording(got)))) {
            r.hello();
            r.send(0, "{\"t\":\"clip\",\"text\":\"from-pc \u00e9\"}");
            char[] max = new char[Proto.MAX_CLIP];
            java.util.Arrays.fill(max, 'b');
            r.send(0, "{\"t\":\"clip\",\"text\":\"" + new String(max) + "\"}"); // exactly MAX_CLIP: fine
            Rig.await("2 clip calls", 2000, () -> got.size() == 2);
            eq("clip from-pc \u00e9", got.get(0), "clip text");
            eq("clip " + new String(max), got.get(1), "max-size clip");
            r.open(1); // the session goes on
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    /**
     * A malformed control frame is a protocol error whose message (sent to lanternd, which logs it)
     * and log line never carry the payload: it may hold typed or clipboard text (M1).
     */
    static void malformedControlNeverEchoesThePayload() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            r.send(0, "{\"t\":\"clip\",\"text\":\"hunter2 secret\""); // no closing brace
            Msg e = r.control(0);
            eq("error", e.t, "error");
            check(!e.str("msg").contains("hunter2"), "error msg carries the payload: " + e.str("msg"));
            check(e.str("msg").contains("bytes"), "names the size instead: " + e.str("msg"));
            r.awaitExit(2000);
            synchronized (r.logs) {
                for (String l : r.logs) {
                    check(!l.contains("hunter2"), "log carries the payload: " + l);
                }
            }
        }
    }

    static void clipOverLimitIsAnError() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(recording(got)))) {
            r.hello();
            char[] over = new char[Proto.MAX_CLIP];
            java.util.Arrays.fill(over, 'a');
            over[0] = '\u00e9'; // one UTF-8 byte over
            r.send(0, "{\"t\":\"clip\",\"text\":\"" + new String(over) + "\"}");
            Msg e = r.control(0);
            eq("error", e.t, "error");
            check(e.str("msg").contains("MAX_CLIP"), "msg names the limit: " + e.str("msg"));
            check(!e.str("msg").contains("aaaa"), "msg never carries the text");
            r.awaitExit(2000);
            check(got.isEmpty(), "nothing reached extras");
        }
    }

    static void clipOnWindowStreamIsAnError() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            r.open(1);
            r.send(1, "{\"t\":\"clip\",\"text\":\"x\"}");
            Msg e = r.control(0);
            eq("error", e.t, "clip is stream-0 only");
            r.awaitExit(2000);
        }
    }

    /** Extras that record each unlock's PIN as a String (test-only) and openFailed calls. */
    static Router.Extras unlockRecording(List<String> got) {
        return new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
            }

            @Override
            public void clip(String text) {
            }

            @Override
            public void unlock(char[] pin) {
                got.add("unlock " + new String(pin));
                java.util.Arrays.fill(pin, '\0');
            }

            @Override
            public void openFailed(int win) {
                got.add("openFailed " + win);
            }
        };
    }

    /**
     * {@code unlock{pin}} reaches Extras as a char[]; the PIN appears in no log line, and a bad
     * unlock frame is a protocol error {@code "bad unlock"} without any digit.
     */
    static void unlockPayloadNeverLogged() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(unlockRecording(got)))) {
            r.hello();
            r.send(0, "{\"t\":\"unlock\",\"pin\":\"9731\"}");
            r.send(0, "{\"t\":\"unlock\",\"pin\":\"8642086420864208\"}"); // 16 digits: the maximum
            Rig.await("2 unlocks", 2000, () -> got.size() == 2);
            eq("unlock 9731", got.get(0), "4-digit pin");
            eq("unlock 8642086420864208", got.get(1), "16-digit pin");
            r.open(1); // the session goes on
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            synchronized (r.logs) {
                check(r.logs.contains("router: unlock requested"), "logs the request: " + r.logs);
                for (String l : r.logs) {
                    check(!l.contains("9731") && !l.contains("86420"), "log carries the pin: " + l);
                }
            }
        }
        String[] bad = {"\"975\"", "\"97531975319753197\"", "\"97a1\"", "\"\"", "9731", "\" 9731\"", "\"\u0669\u0667\u0663\u0661\""};
        for (String pin : bad) {
            List<String> none = Collections.synchronizedList(new ArrayList<>());
            try (Rig r = new Rig(rt -> rt.setExtras(unlockRecording(none)))) {
                r.hello();
                r.send(0, "{\"t\":\"unlock\",\"pin\":" + pin + "}");
                Msg e = r.control(0);
                eq("error", e.t, "error for pin " + pin.length());
                eq("bad unlock", e.str("msg"), "msg");
                check(!e.str("msg").matches(".*[0-9].*"), "no digits in the error");
                r.awaitExit(2000);
                check(none.isEmpty(), "nothing reached extras");
                synchronized (r.logs) {
                    for (String l : r.logs) {
                        check(!l.contains("975") && !l.contains("9731"), "log carries the pin: " + l);
                    }
                }
            }
        }
        try (Rig r = new Rig(rt -> rt.setExtras(unlockRecording(got)))) {
            r.hello();
            r.send(0, "{\"t\":\"unlock\"}"); // no pin at all
            eq("bad unlock", r.control(0).str("msg"), "missing pin");
            r.awaitExit(2000);
        }
    }

    /** unlock is stream-0 only; locked/unlocked/unlock_result only go helper -> daemon. */
    static void lockMessagesFromHostAreErrors() throws Exception {
        String[][] cases = {
            {"1", "{\"t\":\"unlock\",\"pin\":\"9731\"}"},
            {"0", "{\"t\":\"locked\",\"reason\":\"clipboard\"}"},
            {"0", "{\"t\":\"unlocked\"}"},
            {"0", "{\"t\":\"unlock_result\",\"ok\":true}"},
        };
        for (String[] c : cases) {
            List<String> got = Collections.synchronizedList(new ArrayList<>());
            try (Rig r = new Rig(rt -> rt.setExtras(unlockRecording(got)))) {
                r.hello();
                if (c[0].equals("1")) {
                    r.open(1);
                }
                r.send(Integer.parseInt(c[0]), c[1]);
                Msg e = r.control(0);
                eq("error", e.t, "error for " + c[1].replace("9731", "PIN"));
                check(!e.str("msg").contains("9731"), "no pin in the error: " + e.str("msg"));
                r.awaitExit(2000);
                check(got.isEmpty(), "nothing reached extras: " + got.size());
                synchronized (r.logs) {
                    for (String l : r.logs) {
                        check(!l.contains("9731"), "log carries the pin: " + l);
                    }
                }
            }
        }
    }

    /** A failed open calls Extras.openFailed before its error/closed frames. */
    static void openFailureCallsOpenFailedFirst() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        Router[] router = {null};
        try (Rig r = new Rig(rt -> {
            router[0] = rt;
            rt.setExtras(new Router.Extras() {
                @Override
                public void ime(int display, String op, String text) {
                }

                @Override
                public void clip(String text) {
                }

                @Override
                public void openFailed(int win) {
                    got.add("openFailed " + win);
                    // Main sends locked{reason:"open"} from here: it must precede the window's error.
                    router[0].sendSession(Msg.of("locked").put("reason", "open"));
                }
            });
        })) {
            r.hello();
            r.send(4, "{\"t\":\"open\",\"pkg\":\"bad.pkg\",\"user\":0,\"w\":1280,\"h\":800,\"dpi\":160}");
            Msg l = r.control(0);
            eq("locked", l.t, "locked first");
            eq("open", l.str("reason"), "reason");
            Msg e = r.control(4);
            eq("error", e.t, "then the window's error");
            check(e.str("msg").contains("bad.pkg"), "the helper's message: " + e.str("msg"));
            eq("closed", r.control(4).t, "closed");
            eq(java.util.Arrays.asList("openFailed 4"), new ArrayList<>(got), "openFailed once");
            r.open(5);
            eq(1, got.size(), "a good open does not call openFailed");
        }
    }

    static void openThenCloseCallsFactoryAndClose() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            r.send(3, "{\"t\":\"open\",\"pkg\":\"com.android.settings\",\"user\":0,\"w\":1280,\"h\":800,\"dpi\":160}");
            // Opened comes before any video for the window, even though the config packet was
            // produced while open() was still running.
            Proto.Frame f = Proto.read(r.in);
            eq(Proto.KIND_CONTROL, f.kind, "first frame after open is control");
            eq(3, f.stream, "opened stream");
            Msg m = CODEC.decode(f.payload);
            eq("opened", m.t, "opened");
            eq(13L, m.num("display"), "display");
            eq(103L, m.num("task"), "task");
            eq("h264", m.str("codec"), "codec");
            eq(1280L, m.num("w"), "w");
            eq(800L, m.num("h"), "h");
            check(!m.fields().containsKey("moved"), "no moved field for a fresh task: " + m);
            Proto.Frame v = Proto.read(r.in);
            eq(Proto.KIND_VIDEO, v.kind, "buffered config packet follows opened");
            eq(3, v.stream, "video stream");
            eq(Proto.VIDEO_FLAG_CONFIG, v.payload[8] & 0xff, "config flag");
            check(r.events.contains("open 3 com.android.settings u0 1280x800/160"), "factory args: " + r.events);
            FakeHandle h = r.handles.get(3);
            h.sink.packet(3, 1234, false, true, ByteBuffer.wrap(new byte[] {9, 9}));
            r.send(3, "{\"t\":\"close\"}");
            Msg c = r.control(3);
            eq("closed", c.t, "closed");
            eq("closed", c.str("reason"), "reason");
            check(r.events.contains("close 3"), "display closed: " + r.events);
            eq(1, r.video.size(), "live video frame relayed before closed");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    static void openedSaysMovedForAnExistingTask() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            r.send(4, "{\"t\":\"open\",\"pkg\":\"moved.pkg\",\"user\":10,\"w\":1280,\"h\":800,\"dpi\":160}");
            Msg m = r.control(4);
            eq("opened", m.t, "opened");
            eq(Boolean.TRUE, m.fields().get("moved"), "moved: " + m);
            byte[] wire = CODEC.encode(m);
            check(new String(wire, java.nio.charset.StandardCharsets.UTF_8).endsWith(",\"moved\":true}"), "wire");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    static void openedCarriesLabelAndWork() throws Exception {
        try (Rig r = new Rig(rt -> rt.setLabels((p, u) -> p.equals("com.android.files") && u == 10 ? "Files" : null))) {
            r.hello();
            r.send(5, "{\"t\":\"open\",\"pkg\":\"com.android.files\",\"user\":10,\"w\":1280,\"h\":800,\"dpi\":160}");
            Proto.Frame f = r.frame();
            eq(5, f.stream, "opened stream");
            String wire = new String(f.payload, java.nio.charset.StandardCharsets.UTF_8);
            Msg m = CODEC.decode(f.payload);
            eq("opened", m.t, "opened");
            eq("Files", m.str("label"), "label: " + wire);
            eq(Boolean.TRUE, m.fields().get("work"), "work: " + wire);
            check(wire.endsWith(",\"label\":\"Files\",\"work\":true}"), "wire: " + wire);
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    static void openedWithoutLabelHasNoLabelKey() throws Exception {
        try (Rig r = new Rig(rt -> rt.setLabels((p, u) -> null))) {
            r.hello();
            r.send(6, "{\"t\":\"open\",\"pkg\":\"com.android.settings\",\"user\":0,\"w\":1280,\"h\":800,\"dpi\":160}");
            Proto.Frame f = r.frame();
            eq(6, f.stream, "opened stream");
            // The v1 bytes: no label, no work.
            eq("{\"t\":\"opened\",\"display\":16,\"task\":106,\"codec\":\"h264\",\"w\":1280,\"h\":800}",
                new String(f.payload, java.nio.charset.StandardCharsets.UTF_8), "opened wire");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
        // The default labels (none set) also add nothing.
        try (Rig r = new Rig()) {
            r.hello();
            r.send(6, "{\"t\":\"open\",\"pkg\":\"com.android.settings\",\"user\":0,\"w\":1280,\"h\":800,\"dpi\":160}");
            Msg m = r.control(6);
            eq("[display, task, codec, w, h]", m.fields().keySet().toString(), "default labels: v1 fields");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    static void eofClosesAllDisplays() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            r.open(1);
            r.open(2);
            r.client.shutdownOutput();
            r.awaitExit(5000);
            List<String> ev = new ArrayList<>(r.events);
            int c1 = ev.indexOf("close 1");
            int c2 = ev.indexOf("close 2");
            int s = ev.indexOf("session close");
            check(c1 >= 0 && c2 >= 0, "both displays closed: " + ev);
            check(s > c1 && s > c2, "session closed after displays: " + ev);
            check(ev.contains("transport close"), "transport closed: " + ev);
        }
    }

    static void appExitSendsClosedAppExited() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            FakeHandle h = r.open(1);
            long t0 = System.currentTimeMillis();
            h.vanished = true;
            Msg m = r.control(1);
            eq("closed", m.t, "closed");
            eq("app_exited", m.str("reason"), "reason");
            check(System.currentTimeMillis() - t0 < 1500, "within a few polls");
            check(r.events.contains("close 1"), "display closed: " + r.events);
            // The window is gone: a later Close for it is ignored, the router keeps running.
            r.send(1, "{\"t\":\"close\"}");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            check(r.frame() == null, "no second closed");
        }
    }

    static void streamFailureClosesWithErrorOffDrainThread() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            FakeHandle h = r.open(1);
            Thread drain = new Thread(() -> h.streamListener.streamFailed(1, "encoder died"), "fake-drain");
            drain.start();
            drain.join(500);
            check(!drain.isAlive(), "listener must not block the drain thread");
            Msg e = r.control(1);
            eq("error", e.t, "error first");
            check(e.str("msg").contains("encoder died"), "error msg: " + e.str("msg"));
            Msg c = r.control(1);
            eq("closed", c.t, "then closed");
            eq("error", c.str("reason"), "reason");
            check(h.closeThread != null && !h.closeThread.equals("fake-drain"),
                "closed off the drain thread: " + h.closeThread);
        }
    }

    static void streamFailureDuringCloseIgnored() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            r.failOnCloseNext = true;
            r.open(1);
            r.send(1, "{\"t\":\"close\"}");
            Msg c = r.control(1);
            eq("closed", c.t, "closed");
            eq("closed", c.str("reason"), "reason");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            Proto.Frame f = r.frame();
            check(f == null, "nothing after closed, got "
                + (f == null ? "" : new String(f.payload, java.nio.charset.StandardCharsets.UTF_8)));
        }
    }

    static void resizeAndRotationSendResized() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            FakeHandle h = r.open(1);
            r.send(1, "{\"t\":\"resize\",\"w\":1000,\"h\":1000,\"dpi\":160}");
            Msg m = r.control(1);
            eq("resized", m.t, "resized");
            eq(1000L, m.num("w"), "w");
            eq(1000L, m.num("h"), "h");
            check(r.events.contains("resize 1 1000x1000/160"), "resize forwarded: " + r.events);
            // The app rotated its display.
            h.resizeListener.resized(1, 800, 1280);
            Msg rot = r.control(1);
            eq("resized", rot.t, "rotation resized");
            eq(800L, rot.num("w"), "rot w");
            eq(1280L, rot.num("h"), "rot h");
        }
    }

    /**
     * The encoder captures only the top-left 16-aligned part of the display (990x749 -> 976x736),
     * and the window normalizes the pointer to that video: scale by the video, not the display,
     * or clicks land right of/below the cursor by up to 15 px.
     */
    static void pointerScalesToTheEncodedVideo() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            FakeHandle h = r.open(2);
            r.send(2, "{\"t\":\"resize\",\"w\":990,\"h\":749,\"dpi\":176}");
            Rig.await("resize", 2000, () -> r.events.contains("resize 2 990x749/176"));
            ByteBuffer p = ByteBuffer.allocate(1 + 1 + 8 + 4 + 4 + 4 + 4);
            p.put((byte) Proto.INPUT_POINTER).put((byte) Proto.POINTER_HOVER_MOVE).putLong(1).putFloat(.5f)
                .putFloat(.5f).putInt(0).putFloat(0f);
            Proto.write(r.out, Proto.KIND_INPUT, 2, p.array());
            Rig.await("inject", 2000, () -> r.events.stream().anyMatch(e -> e.startsWith("inject pointer")));
            List<String> ev = new ArrayList<>(r.events);
            check(ev.contains("inject pointer display=12 976x736"), "pointer scaled to the video: " + ev);
            eq(990, h.width(), "display keeps the asked width");
        }
    }

    static void inputAndFocusRouteToWindow() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            FakeHandle h = r.open(2);
            ByteBuffer p = ByteBuffer.allocate(1 + 1 + 8 + 4 + 4 + 4 + 4);
            p.put((byte) Proto.INPUT_POINTER).put((byte) Proto.POINTER_DOWN).putLong(1).putFloat(.5f).putFloat(.5f)
                .putInt(0).putFloat(1f);
            Proto.write(r.out, Proto.KIND_INPUT, 2, p.array());
            ByteBuffer k = ByteBuffer.allocate(1 + 1 + 12);
            k.put((byte) Proto.INPUT_KEY).put((byte) Proto.KEY_DOWN).putInt(20).putInt(0).putInt(0);
            Proto.write(r.out, Proto.KIND_INPUT, 2, k.array());
            Proto.write(r.out, Proto.KIND_INPUT, 9, k.array()); // unknown window: ignored
            r.send(2, "{\"t\":\"focus\"}");
            Rig.await("focus", 2000, () -> r.events.contains("focus task=102"));
            List<String> ev = new ArrayList<>(r.events);
            check(ev.contains("inject pointer display=12 1280x800"), "pointer injected: " + ev);
            check(ev.contains("inject key display=12 1280x800"), "key injected: " + ev);
            eq(1, h.keyframes, "focus requests a keyframe");
            check(r.thread.isAlive(), "still serving");
        }
    }

    static void openFailureSendsErrorAndClosed() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            r.send(4, "{\"t\":\"open\",\"pkg\":\"bad.pkg\",\"user\":0,\"w\":1280,\"h\":800,\"dpi\":160}");
            Msg e = r.control(4);
            eq("error", e.t, "error");
            check(e.str("msg").contains("bad.pkg"), "msg: " + e.str("msg"));
            Msg c = r.control(4);
            eq("closed", c.t, "closed");
            eq("error", c.str("reason"), "reason");
            r.open(5); // the session survives
        }
    }

    static void unknownControlTypeIsAnError() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            r.send(0, "{\"t\":\"frobnicate\"}");
            Msg e = r.control(0);
            eq("error", e.t, "error");
            r.awaitExit(2000);
        }
    }

    static void blockedWriterDoesNotHangTeardown() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            FakeHandle h = r.open(1);
            // A drain thread floods video while the client reads nothing: its write blocks.
            Thread flood = new Thread(() -> {
                byte[] big = new byte[256 * 1024];
                try {
                    while (h.closeThread == null) {
                        h.sink.packet(1, 0, false, false, ByteBuffer.wrap(big));
                    }
                } catch (RuntimeException e) {
                    // write failed once the transport closed
                }
            }, "fake-drain");
            flood.setDaemon(true);
            flood.start();
            Thread.sleep(500);
            r.client.shutdownOutput(); // EOF for the router while its output is jammed
            r.awaitExit(5000);
            flood.join(2000);
            check(!flood.isAlive(), "blocked writer released");
            check(r.events.contains("session close"), "session closed: " + r.events);
        }
    }

    /** hello.notifications: absent means true, false is read before the starter, a non-boolean names the field. */
    static void helloNotificationsParsed() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            eq(Boolean.TRUE, r.notificationsAtStart, "absent notifications means true");
        }
        try (Rig r = new Rig()) {
            r.send(0, "{\"t\":\"hello\",\"version\":1,\"token\":\"" + TOKEN + "\",\"notifications\":false}");
            eq("hello", r.control(0).t, "hello reply");
            eq(Boolean.FALSE, r.notificationsAtStart, "the starter sees notifications=false");
            eq(Boolean.TRUE, r.keyboardAtStart, "keyboard still defaults to true");
        }
        try (Rig r = new Rig()) {
            r.send(0, "{\"t\":\"hello\",\"version\":1,\"token\":\"" + TOKEN + "\",\"notifications\":\"no\"}");
            Msg m = r.control(0);
            eq("error", m.t, "reply to notifications=\"no\"");
            check(m.str("msg").startsWith("hello.notifications: want boolean, got "), "msg names the field: " + m.str("msg"));
            r.awaitExit(2000);
            check(!r.events.contains("session start"), "session must not start: " + r.events);
        }
    }

    static final String KEY = "0123456789abcdef0123456789abcdef";

    /** Extras that record each notif_open as "display key". */
    static Router.Extras notifRecording(List<String> got) {
        return new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
            }

            @Override
            public void clip(String text) {
            }

            @Override
            public void notifOpen(int display, String key) {
                got.add(display + " " + key);
            }
        };
    }

    static void notifOpenGoesToItsWindowsDisplay() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(notifRecording(got)))) {
            r.hello();
            r.open(32);
            r.send(0, "{\"t\":\"notif_open\",\"key\":\"" + KEY + "\",\"win\":32}");
            Rig.await("notif_open reaches extras", 2000, () -> got.size() == 1);
            eq("42 " + KEY, got.get(0), "display of win 32 and the key");
            synchronized (r.logs) {
                check(r.logs.contains("router: notif_open win=32 display=42"), "logged: " + r.logs);
            }
            r.open(33); // the session goes on
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    /** R12: displayOpen answers whether an open (not closing) window shows on a display. */
    static void displayOpenFollowsTheWindows() throws Exception {
        Router[] self = {null};
        try (Rig r = new Rig(rt -> self[0] = rt)) {
            r.hello();
            check(!self[0].displayOpen(42), "no window yet");
            r.open(32);
            check(self[0].displayOpen(42), "win 32's display");
            check(!self[0].displayOpen(43), "another display");
            r.send(32, "{\"t\":\"close\"}");
            eq("closed", r.control(32).t, "closed");
            check(!self[0].displayOpen(42), "closed window's display");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    /** {@code win}'s own closing flag (reflection: closeWindow removes a closing window within microseconds). */
    static AtomicBoolean closingFlag(Router router, int win) throws ReflectiveOperationException {
        Field windows = Router.class.getDeclaredField("windows");
        windows.setAccessible(true);
        Object wn = ((Map<?, ?>) windows.get(router)).get(win);
        check(wn != null, "win " + win + " is open");
        Field closing = wn.getClass().getDeclaredField("closing");
        closing.setAccessible(true);
        return (AtomicBoolean) closing.get(wn);
    }

    /** R12 (m3): a window that is still closing (closing set, not yet removed) has no open display. */
    static void displayOpenSkipsAClosingWindow() throws Exception {
        Router[] self = {null};
        try (Rig r = new Rig(rt -> self[0] = rt)) {
            r.hello();
            r.open(32);
            check(self[0].displayOpen(42), "win 32's display");
            AtomicBoolean closing = closingFlag(self[0], 32);
            closing.set(true);
            check(!self[0].displayOpen(42), "a closing window's display");
            closing.set(false);
            check(self[0].displayOpen(42), "the flag alone decided it");
            r.send(32, "{\"t\":\"close\"}");
            eq("closed", r.control(32).t, "closed");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    /** An unknown, closed or closing window is ignored: no error frame, and the session goes on. */
    static void notifOpenForUnknownWindowIgnored() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(notifRecording(got)))) {
            r.hello();
            r.send(0, "{\"t\":\"notif_open\",\"key\":\"" + KEY + "\",\"win\":7}"); // never opened
            r.open(1);
            r.send(1, "{\"t\":\"close\"}");
            eq("closed", r.control(1).t, "closed");
            r.send(0, "{\"t\":\"notif_open\",\"key\":\"" + KEY + "\",\"win\":1}"); // already closed
            // A later open still works: the next frame is its opened, not an error.
            r.open(2);
            Thread.sleep(100);
            check(got.isEmpty(), "nothing reached extras: " + got.size());
            synchronized (r.logs) {
                check(r.logs.contains("router: notif_open for unknown or closing win=7, ignored"), "logged: " + r.logs);
                check(r.logs.contains("router: notif_open for unknown or closing win=1, ignored"), "logged: " + r.logs);
            }
            check(r.thread.isAlive(), "still serving");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    /** A throwing handler is logged by class and never ends the session. */
    static void notifOpenHandlerThrowIsLoggedByClass() throws Exception {
        try (Rig r = new Rig(rt -> rt.setExtras(new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
            }

            @Override
            public void clip(String text) {
            }

            @Override
            public void notifOpen(int display, String key) {
                throw new IllegalStateException("Synthetic title " + key);
            }
        }))) {
            r.hello();
            r.open(3);
            r.send(0, "{\"t\":\"notif_open\",\"key\":\"" + KEY + "\",\"win\":3}");
            r.open(4); // still serving
            synchronized (r.logs) {
                check(r.logs.contains("router: notif_open handler failed: java.lang.IllegalStateException"), "logged: " + r.logs);
                for (String l : r.logs) {
                    check(!l.contains("Synthetic"), "a handler's message reached the log: " + l);
                }
            }
        }
    }

    static void notifOpenBadKeyIsProtocolErrorWithoutValue() throws Exception {
        String bad = "ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ";
        String[] frames = {
            "{\"t\":\"notif_open\",\"key\":\"" + bad + "\",\"win\":1}",
            "{\"t\":\"notif_open\",\"key\":\"" + KEY.toUpperCase() + "\",\"win\":1}",
            "{\"t\":\"notif_open\",\"key\":\"" + KEY + "0\",\"win\":1}",
            "{\"t\":\"notif_open\",\"key\":12,\"win\":1}",
            "{\"t\":\"notif_open\",\"win\":1}",
        };
        for (String frame : frames) {
            List<String> got = Collections.synchronizedList(new ArrayList<>());
            try (Rig r = new Rig(rt -> rt.setExtras(notifRecording(got)))) {
                r.hello();
                r.open(1);
                r.send(0, frame);
                Msg e = r.control(0);
                eq("error", e.t, "error");
                eq("bad notif_open", e.str("msg"), "msg");
                check(!e.str("msg").contains("ZZZ") && !e.str("msg").contains("0123"), "no key in the error");
                r.awaitExit(2000);
                check(got.isEmpty(), "nothing reached extras");
                synchronized (r.logs) {
                    for (String l : r.logs) {
                        check(!l.contains("ZZZ") && !l.contains("0123456789ABCDEF"), "log carries the key: " + l);
                    }
                }
            }
        }
        // A good key with a win out of range is a protocol error too (range()).
        try (Rig r = new Rig()) {
            r.hello();
            r.send(0, "{\"t\":\"notif_open\",\"key\":\"" + KEY + "\",\"win\":0}");
            Msg e = r.control(0);
            eq("error", e.t, "win 0");
            check(e.str("msg").contains("notif_open.win"), "names win: " + e.str("msg"));
            r.awaitExit(2000);
        }
    }

    static void notifOpenOnWindowStreamIsProtocolError() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(notifRecording(got)))) {
            r.hello();
            r.open(1);
            r.send(1, "{\"t\":\"notif_open\",\"key\":\"" + KEY + "\",\"win\":1}");
            Msg e = r.control(0);
            eq("error", e.t, "notif_open is stream-0 only");
            check(!e.str("msg").contains(KEY), "no key in the error");
            r.awaitExit(2000);
            check(got.isEmpty(), "nothing reached extras");
        }
    }

    /** The default Extras ignore notif_open: the session goes on. */
    static void notifOpenDefaultExtrasIgnore() throws Exception {
        try (Rig r = new Rig()) {
            r.hello();
            r.open(1);
            r.send(0, "{\"t\":\"notif_open\",\"key\":\"" + KEY + "\",\"win\":1}");
            r.open(2);
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    /** Extras that record each ui_tree as "id win display wxh". */
    static Router.Extras uiTreeRecording(List<String> got) {
        return new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
            }

            @Override
            public void clip(String text) {
            }

            @Override
            public void uiTree(long id, int win, int display, int w, int h) {
                got.add(id + " " + win + " " + display + " " + w + "x" + h);
            }
        };
    }

    static void ui_tree_for_a_live_window_calls_extras() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(uiTreeRecording(got)))) {
            r.hello();
            r.open(32);
            r.send(0, "{\"t\":\"ui_tree\",\"id\":41,\"win\":32}");
            Rig.await("ui_tree reaches extras", 2000, () -> got.size() == 1);
            eq("41 32 42 1280x800", got.get(0), "id, win, the window's display and size");
            r.open(33); // the session goes on: the next frame is win 33's opened, nothing on stream 0
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            // Nothing else came from the router: no ui_tree_result of its own for a live window.
            for (Proto.Frame f = r.frame(); f != null; f = r.frame()) {
                String p = new String(f.payload, java.nio.charset.StandardCharsets.UTF_8);
                check(!p.contains("ui_tree_result"), "the router answered a live window itself: " + p);
            }
            synchronized (r.logs) {
                check(r.logs.contains("router: ui_tree id=41 win=32 display=42"), "logged: " + r.logs);
            }
        }
    }

    static void ui_tree_for_unknown_window_answers_no_window() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(uiTreeRecording(got)))) {
            r.hello();
            r.send(0, "{\"t\":\"ui_tree\",\"id\":7,\"win\":9}"); // never opened
            Msg m = r.control(0);
            eq("ui_tree_result", m.t, "t");
            eq(7L, m.num("id"), "id");
            eq(9L, m.num("win"), "win");
            eq(0L, m.num("w"), "w");
            eq(0L, m.num("h"), "h");
            eq("no_window", m.str("code"), "code");
            eq("window not open", m.str("error"), "error");
            check(!m.fields().containsKey("nodes"), "no nodes");
            r.open(1);
            r.send(1, "{\"t\":\"close\"}");
            eq("closed", r.control(1).t, "closed");
            r.send(0, "{\"t\":\"ui_tree\",\"id\":8,\"win\":1}"); // closed
            Msg c = r.control(0);
            eq(8L, c.num("id"), "id");
            eq("no_window", c.str("code"), "closed window");
            check(got.isEmpty(), "extras never called");
            synchronized (r.logs) {
                check(r.logs.contains("router: ui_tree for unknown or closing win=9, answered no_window"), "logged: " + r.logs);
                check(r.logs.contains("router: ui_tree for unknown or closing win=1, answered no_window"), "logged: " + r.logs);
            }
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    static void ui_tree_on_a_window_stream_is_a_protocol_error() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(uiTreeRecording(got)))) {
            r.hello();
            r.open(1);
            r.send(1, "{\"t\":\"ui_tree\",\"id\":41,\"win\":1}");
            Msg e = r.control(0);
            eq("error", e.t, "error");
            eq("bad ui_tree", e.str("msg"), "msg");
            r.awaitExit(2000);
            check(got.isEmpty(), "extras never called");
        }
    }

    static void ui_tree_bad_id_is_a_protocol_error_without_the_value() throws Exception {
        String[] frames = {
            "{\"t\":\"ui_tree\",\"id\":-5813,\"win\":1}",
            "{\"t\":\"ui_tree\",\"id\":\"zq7-agent-secret-5813\",\"win\":1}",
            "{\"t\":\"ui_tree\",\"win\":1}",
            "{\"t\":\"ui_tree\",\"id\":5813.5,\"win\":1}",
            "{\"t\":\"ui_tree\",\"id\":true,\"win\":1}",
            "{\"t\":\"ui_tree\",\"id\":1,\"win\":0}",
            "{\"t\":\"ui_tree\",\"id\":1,\"win\":-5813}",
            "{\"t\":\"ui_tree\",\"id\":1,\"win\":58130000000}",
            "{\"t\":\"ui_tree\",\"id\":1,\"win\":\"zq7-agent-secret-5813\"}",
            "{\"t\":\"ui_tree\",\"id\":1}",
        };
        for (String frame : frames) {
            List<String> got = Collections.synchronizedList(new ArrayList<>());
            try (Rig r = new Rig(rt -> rt.setExtras(uiTreeRecording(got)))) {
                r.hello();
                r.open(1);
                r.send(0, frame);
                Msg e = r.control(0);
                eq("error", e.t, "error for " + frame);
                eq("bad ui_tree", e.str("msg"), "msg for " + frame);
                r.awaitExit(2000);
                check(got.isEmpty(), "nothing reached extras");
                synchronized (r.logs) {
                    for (String l : r.logs) {
                        check(!l.contains("5813"), "log carries the value: " + l);
                    }
                }
            }
        }
    }

    static void ui_tree_result_from_the_host_is_a_protocol_error() throws Exception {
        for (int stream : new int[] {0, 1}) {
            try (Rig r = new Rig()) {
                r.hello();
                r.open(1);
                r.send(stream, "{\"t\":\"ui_tree_result\",\"id\":1,\"win\":1,\"w\":1,\"h\":1}");
                Msg e = r.control(0);
                eq("error", e.t, "ui_tree_result on stream " + stream);
                r.awaitExit(2000);
            }
        }
    }

    /** Extras that record each ui_type as "id win display" and keep its texts apart. */
    static Router.Extras uiTypeRecording(List<String> got, List<String> texts) {
        return new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
            }

            @Override
            public void clip(String text) {
            }

            @Override
            public void uiType(long id, int win, int display, String text) {
                texts.add(text);
                got.add(id + " " + win + " " + display);
            }
        };
    }

    static void ui_type_for_a_live_window_calls_extras() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        List<String> texts = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(uiTypeRecording(got, texts)))) {
            r.hello();
            r.open(32);
            r.send(0, "{\"t\":\"ui_type\",\"id\":43,\"win\":32,\"text\":\"zq7-agent-secret-5813 \u2713\"}");
            Rig.await("ui_type reaches extras", 2000, () -> got.size() == 1);
            eq("43 32 42", got.get(0), "id, win and the window's display");
            check("zq7-agent-secret-5813 \u2713".equals(texts.get(0)), "the text reaches extras whole");
            r.open(33);
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            for (Proto.Frame f = r.frame(); f != null; f = r.frame()) {
                String p = new String(f.payload, java.nio.charset.StandardCharsets.UTF_8);
                check(!p.contains("ui_type_result"), "the router answered a live window itself");
            }
            synchronized (r.logs) {
                check(r.logs.contains("router: ui_type id=43 win=32 display=42"), "logged: " + r.logs);
                for (String l : r.logs) {
                    check(!l.contains("5813"), "a log line carries the text");
                }
            }
        }
    }

    static void ui_type_for_unknown_window_answers_no_window() throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        List<String> texts = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(uiTypeRecording(got, texts)))) {
            r.hello();
            r.send(0, "{\"t\":\"ui_type\",\"id\":7,\"win\":9,\"text\":\"x\"}"); // never opened
            Msg m = r.control(0);
            eq("ui_type_result", m.t, "t");
            eq(7L, m.num("id"), "id");
            eq(9L, m.num("win"), "win");
            eq("no_window", m.str("code"), "code");
            eq("window not open", m.str("error"), "error");
            eq(4, m.fields().size(), "id, win, error, code");
            check(got.isEmpty(), "extras never called");
            synchronized (r.logs) {
                check(r.logs.contains("router: ui_type for unknown or closing win=9, answered no_window"), "logged: " + r.logs);
            }
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    static void ui_type_bad_fields_are_a_protocol_error_without_the_value() throws Exception {
        StringBuilder big = new StringBuilder();
        for (int i = 0; i < Proto.MAX_IME_TEXT / 4 + 1; i++) {
            big.append("5813");
        }
        String[][] frames = {
            {"0", "{\"t\":\"ui_type\",\"id\":-5813,\"win\":1,\"text\":\"x\"}"},
            {"0", "{\"t\":\"ui_type\",\"id\":\"zq7-agent-secret-5813\",\"win\":1,\"text\":\"x\"}"},
            {"0", "{\"t\":\"ui_type\",\"id\":1,\"win\":0,\"text\":\"x\"}"},
            {"0", "{\"t\":\"ui_type\",\"id\":1,\"win\":58130000000,\"text\":\"x\"}"},
            {"0", "{\"t\":\"ui_type\",\"id\":1,\"win\":1}"},
            {"0", "{\"t\":\"ui_type\",\"id\":1,\"win\":1,\"text\":5813}"},
            {"0", "{\"t\":\"ui_type\",\"id\":1,\"win\":1,\"text\":\"\"}"},
            {"0", "{\"t\":\"ui_type\",\"id\":1,\"win\":1,\"text\":\"" + big + "\"}"},
            {"1", "{\"t\":\"ui_type\",\"id\":1,\"win\":1,\"text\":\"zq7-agent-secret-5813\"}"},
        };
        for (String[] frame : frames) {
            List<String> got = Collections.synchronizedList(new ArrayList<>());
            List<String> texts = Collections.synchronizedList(new ArrayList<>());
            try (Rig r = new Rig(rt -> rt.setExtras(uiTypeRecording(got, texts)))) {
                r.hello();
                r.open(1);
                r.send(Integer.parseInt(frame[0]), frame[1]);
                Msg e = r.control(0);
                String what = "frame " + frame[1].length() + " chars on stream " + frame[0];
                eq("error", e.t, "error for " + what);
                eq("bad ui_type", e.str("msg"), "msg for " + what);
                r.awaitExit(2000);
                check(got.isEmpty(), "nothing reached extras");
                synchronized (r.logs) {
                    for (String l : r.logs) {
                        check(!l.contains("5813"), "log carries the value");
                    }
                }
            }
        }
    }

    static void ui_type_result_from_the_host_is_a_protocol_error() throws Exception {
        for (int stream : new int[] {0, 1}) {
            try (Rig r = new Rig()) {
                r.hello();
                r.open(1);
                r.send(stream, "{\"t\":\"ui_type_result\",\"id\":1,\"win\":1}");
                Msg e = r.control(0);
                eq("error", e.t, "ui_type_result on stream " + stream);
                r.awaitExit(2000);
            }
        }
    }

    /** Extras that record lock_query, clip_read and clip_write calls; clip_write texts kept apart. */
    static Router.Extras agentRecording(List<String> got, List<String> texts) {
        return new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
            }

            @Override
            public void clip(String text) {
            }

            @Override
            public void lockQuery(long id) {
                got.add("lock_query " + id);
            }

            @Override
            public void clipRead(long id) {
                got.add("clip_read " + id);
            }

            @Override
            public void clipWrite(long id, String text) {
                texts.add(text);
                got.add("clip_write " + id);
            }
        };
    }

    /** Sends {@code json} on stream 0 and returns the extras call it made; the router answers nothing itself. */
    static void agentCall(String json, String want, String wantText) throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        List<String> texts = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(agentRecording(got, texts)))) {
            r.hello();
            r.send(0, json);
            Rig.await(want, 2000, () -> got.size() == 1);
            eq(want, got.get(0), "extras call");
            if (wantText != null) {
                check(wantText.equals(texts.get(0)), "the text reaches extras whole");
            }
            r.open(1); // the session goes on
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            for (Proto.Frame f = r.frame(); f != null; f = r.frame()) {
                String p = new String(f.payload, java.nio.charset.StandardCharsets.UTF_8);
                check(!p.contains("lock_state") && !p.contains("clip_result"), "the router answered itself");
            }
            synchronized (r.logs) {
                for (String l : r.logs) {
                    check(!l.contains("5813"), "a log line carries the text: " + l);
                }
            }
        }
    }

    static void lock_query_calls_extras_with_the_id() throws Exception {
        agentCall("{\"t\":\"lock_query\",\"id\":51}", "lock_query 51", null);
    }

    static void clip_read_calls_extras_with_the_id() throws Exception {
        agentCall("{\"t\":\"clip_read\",\"id\":52}", "clip_read 52", null);
    }

    static void clip_write_calls_extras_with_id_and_text() throws Exception {
        agentCall("{\"t\":\"clip_write\",\"id\":53,\"text\":\"zq7-agent-secret-5813 \u2713\"}", "clip_write 53",
            "zq7-agent-secret-5813 \u2713");
        char[] max = new char[Proto.MAX_CLIP];
        java.util.Arrays.fill(max, 'b');
        agentCall("{\"t\":\"clip_write\",\"id\":0,\"text\":\"" + new String(max) + "\"}", "clip_write 0",
            new String(max)); // exactly MAX_CLIP: fine
    }

    /** A protocol error on stream 0 for {@code json}; extras never called, nothing of {@code secret} logged. */
    static Msg agentProtocolError(int stream, String json) throws Exception {
        List<String> got = Collections.synchronizedList(new ArrayList<>());
        List<String> texts = Collections.synchronizedList(new ArrayList<>());
        try (Rig r = new Rig(rt -> rt.setExtras(agentRecording(got, texts)))) {
            r.hello();
            r.open(1);
            r.send(stream, json);
            Msg e = r.control(0);
            eq("error", e.t, "error for a frame of " + json.length() + " chars on stream " + stream);
            r.awaitExit(2000);
            check(got.isEmpty(), "nothing reached extras");
            synchronized (r.logs) {
                for (String l : r.logs) {
                    check(!l.contains("5813") && !l.contains("aaaa"), "log carries the value");
                }
            }
            return e;
        }
    }

    static void clip_write_over_max_clip_is_a_protocol_error_by_size() throws Exception {
        char[] over = new char[Proto.MAX_CLIP];
        java.util.Arrays.fill(over, 'a');
        over[0] = '\u00e9'; // one UTF-8 byte over
        Msg e = agentProtocolError(0, "{\"t\":\"clip_write\",\"id\":1,\"text\":\"" + new String(over) + "\"}");
        eq("clip_write.text of " + (Proto.MAX_CLIP + 1) + " bytes exceeds MAX_CLIP", e.str("msg"), "msg names the size");
    }

    static void empty_clip_write_is_a_protocol_error() throws Exception {
        for (String json : new String[] {
            "{\"t\":\"clip_write\",\"id\":1,\"text\":\"\"}",
            "{\"t\":\"clip_write\",\"id\":1}",
            "{\"t\":\"clip_write\",\"id\":1,\"text\":5813}",
            "{\"t\":\"clip_write\",\"id\":1,\"text\":true}",
        }) {
            eq("bad clip_write", agentProtocolError(0, json).str("msg"), "msg");
        }
    }

    static void bad_ids_are_protocol_errors_without_the_value() throws Exception {
        String[][] frames = {
            {"bad lock_query", "{\"t\":\"lock_query\"}"},
            {"bad lock_query", "{\"t\":\"lock_query\",\"id\":-5813}"},
            {"bad lock_query", "{\"t\":\"lock_query\",\"id\":\"zq7-agent-secret-5813\"}"},
            {"bad clip_read", "{\"t\":\"clip_read\"}"},
            {"bad clip_read", "{\"t\":\"clip_read\",\"id\":-5813}"},
            {"bad clip_read", "{\"t\":\"clip_read\",\"id\":\"zq7-agent-secret-5813\"}"},
            {"bad clip_write", "{\"t\":\"clip_write\",\"text\":\"zq7-agent-secret-5813\"}"},
            {"bad clip_write", "{\"t\":\"clip_write\",\"id\":-5813,\"text\":\"zq7-agent-secret-5813\"}"},
            {"bad clip_write", "{\"t\":\"clip_write\",\"id\":true,\"text\":\"zq7-agent-secret-5813\"}"},
        };
        for (String[] f : frames) {
            eq(f[0], agentProtocolError(0, f[1]).str("msg"), "msg");
        }
    }

    static void agent_requests_on_a_window_stream_are_protocol_errors() throws Exception {
        for (String json : new String[] {
            "{\"t\":\"lock_query\",\"id\":1}",
            "{\"t\":\"clip_read\",\"id\":1}",
            "{\"t\":\"clip_write\",\"id\":1,\"text\":\"zq7-agent-secret-5813\"}",
            "{\"t\":\"lock_state\",\"id\":1,\"state\":\"locked\"}",
            "{\"t\":\"clip_result\",\"id\":1}",
        }) {
            Msg e = agentProtocolError(1, json);
            check(!e.str("msg").contains("5813"), "msg never names the value");
        }
    }

    static void lock_state_and_clip_result_from_the_host_are_protocol_errors() throws Exception {
        for (String json : new String[] {
            "{\"t\":\"lock_state\",\"id\":1,\"state\":\"locked\"}",
            "{\"t\":\"clip_result\",\"id\":1,\"text\":\"zq7-agent-secret-5813\"}",
        }) {
            Msg e = agentProtocolError(0, json);
            check(e.str("msg").contains("not valid"), "msg: " + e.str("msg"));
        }
    }

    static void a_throwing_clip_write_handler_is_logged_by_class() throws Exception {
        try (Rig r = new Rig(rt -> rt.setExtras(new Router.Extras() {
            @Override
            public void ime(int display, String op, String text) {
            }

            @Override
            public void clip(String text) {
            }

            @Override
            public void clipWrite(long id, String text) {
                throw new IllegalStateException("Synthetic " + text);
            }
        }))) {
            r.hello();
            r.send(0, "{\"t\":\"clip_write\",\"id\":3,\"text\":\"zq7-agent-secret-5813\"}");
            r.open(4); // still serving
            synchronized (r.logs) {
                check(r.logs.contains("router: clip_write handler failed: java.lang.IllegalStateException"), "logged: " + r.logs);
                for (String l : r.logs) {
                    check(!l.contains("Synthetic") && !l.contains("5813"), "a handler's message reached the log: " + l);
                }
            }
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Window audio (Task 4): open.sound/open.mic, the three hooks, frame kind 4, sendWindow/sendAudio.

    /** Extras whose audio hooks write into the rig's event list (so their order shows). */
    static final class AudioHooks implements Router.Extras {
        volatile Rig rig;
        volatile boolean throwOnOpen;
        final List<AudioBlock> blocks = Collections.synchronizedList(new ArrayList<>());

        @Override
        public void ime(int display, String op, String text) {
        }

        @Override
        public void clip(String text) {
        }

        @Override
        public void windowOpened(int win, String pkg, int user, boolean sound, boolean mic) {
            FakeHandle h = rig.handles.get(win);
            boolean listeners = h != null && h.streamListener != null && h.resizeListener != null;
            rig.event("windowOpened " + win + " " + pkg + " u" + user + " sound=" + sound + " mic=" + mic
                + " listeners=" + listeners);
            if (throwOnOpen) {
                throw new IllegalStateException("zq7-agent-secret-5813");
            }
        }

        @Override
        public void windowClosed(int win) {
            rig.event("windowClosed " + win);
        }

        @Override
        public void audio(int win, AudioBlock block) {
            rig.event("audio " + win); // first: tests wait on blocks, then read the events
            blocks.add(block);
        }
    }

    static Rig audioRig(AudioHooks hooks, Router[] router) throws IOException {
        Rig r = new Rig(rt -> {
            rt.setExtras(hooks);
            if (router != null) {
                router[0] = rt;
            }
        });
        hooks.rig = r;
        return r;
    }

    static final String OPEN_JSON = "{\"t\":\"open\",\"pkg\":\"com.android.settings\",\"user\":0,\"w\":1280,\"h\":800,\"dpi\":160";

    static void sendAudio(Rig r, int stream, byte[] payload) throws IOException {
        Proto.write(r.out, Proto.KIND_AUDIO, stream, payload);
    }

    static byte[] secretSamples(int n) {
        byte[] s = "zq7-agent-secret-5813".getBytes(java.nio.charset.StandardCharsets.UTF_8);
        byte[] b = new byte[n];
        for (int i = 0; i < n; i++) {
            b[i] = s[i % s.length];
        }
        return b;
    }

    static long count(List<String> events, String e) {
        synchronized (events) {
            return events.stream().filter(e::equals).count();
        }
    }

    static void open_passes_audio_wants_to_the_hook() throws Exception {
        AudioHooks hooks = new AudioHooks();
        try (Rig r = audioRig(hooks, null)) {
            r.hello();
            r.open(3);
            r.send(4, OPEN_JSON + ",\"sound\":false}");
            eq("opened", r.control(4).t, "opened 4");
            r.send(5, OPEN_JSON + ",\"sound\":true,\"mic\":false}");
            eq("opened", r.control(5).t, "opened 5");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            List<String> ev = new ArrayList<>(r.events);
            check(ev.contains("windowOpened 3 com.android.settings u0 sound=true mic=true listeners=true"), "absent: " + ev);
            check(ev.contains("windowOpened 4 com.android.settings u0 sound=false mic=true listeners=true"), "sound=false: " + ev);
            check(ev.contains("windowOpened 5 com.android.settings u0 sound=true mic=false listeners=true"), "mic=false: " + ev);
        }
    }

    static void open_audio_field_not_boolean_is_a_protocol_error() throws Exception {
        String[][] cases = {
            {",\"sound\":1", "open.sound: want boolean"},
            {",\"sound\":\"zq7-agent-secret-5813\"", "open.sound: want boolean"},
            {",\"mic\":\"zq7-agent-secret-5813\"", "open.mic: want boolean"},
            {",\"sound\":true,\"mic\":5813", "open.mic: want boolean"},
        };
        for (String[] c : cases) {
            AudioHooks hooks = new AudioHooks();
            try (Rig r = audioRig(hooks, null)) {
                r.hello();
                r.send(3, OPEN_JSON + c[0] + "}");
                Msg e = r.control(0);
                eq("error", e.t, "error for " + c[1]);
                eq(c[1], e.str("msg"), "msg");
                r.awaitExit(2000);
                check(r.handles.isEmpty(), "nothing opened");
                synchronized (r.events) {
                    for (String x : r.events) {
                        check(!x.startsWith("windowOpened"), "hook called: " + r.events);
                    }
                }
                synchronized (r.logs) {
                    for (String l : r.logs) {
                        check(!l.contains("5813"), "log carries the value: " + l);
                    }
                }
            }
        }
    }

    static void open_with_a_throwing_audio_hook_still_opens() throws Exception {
        AudioHooks hooks = new AudioHooks();
        hooks.throwOnOpen = true;
        try (Rig r = audioRig(hooks, null)) {
            r.hello();
            r.open(3);
            // The window is live: a resize is answered.
            r.send(3, "{\"t\":\"resize\",\"w\":1000,\"h\":700,\"dpi\":160}");
            Msg m = r.control(3);
            eq("resized", m.t, "resized");
            r.open(4); // and the session goes on
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            synchronized (r.logs) {
                check(r.logs.contains("router: windowOpened hook for win=3 failed: java.lang.IllegalStateException"),
                    "logged by class: " + r.logs);
                for (String l : r.logs) {
                    check(!l.contains("5813"), "the hook's message reached the log: " + l);
                }
            }
        }
    }

    static void close_window_releases_its_rules() throws Exception {
        AudioHooks hooks = new AudioHooks();
        try (Rig r = audioRig(hooks, null)) {
            r.hello();
            r.open(3);
            r.send(3, "{\"t\":\"close\"}");
            eq("closed", r.control(3).t, "closed");
            r.send(3, "{\"t\":\"close\"}"); // ignored: already closed
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            List<String> ev = new ArrayList<>(r.events);
            eq(1L, count(ev, "windowClosed 3"), "windowClosed once: " + ev);
            check(ev.indexOf("close 3") < ev.indexOf("windowClosed 3"), "after the display's close: " + ev);
        }
    }

    static void app_exit_calls_window_closed() throws Exception {
        AudioHooks hooks = new AudioHooks();
        try (Rig r = audioRig(hooks, null)) {
            r.hello();
            FakeHandle h = r.open(1);
            h.vanished = true;
            Msg m = r.control(1);
            eq("app_exited", m.str("reason"), "reason");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            List<String> ev = new ArrayList<>(r.events);
            eq(1L, count(ev, "windowClosed 1"), "windowClosed once: " + ev);
            check(ev.indexOf("close 1") < ev.indexOf("windowClosed 1"), "after the display's close: " + ev);
        }
    }

    static void teardown_releases_every_rule() throws Exception {
        AudioHooks hooks = new AudioHooks();
        try (Rig r = audioRig(hooks, null)) {
            r.hello();
            r.open(1);
            r.open(2);
            r.client.shutdownOutput();
            r.awaitExit(5000);
            List<String> ev = new ArrayList<>(r.events);
            eq(1L, count(ev, "windowClosed 1"), "window 1: " + ev);
            eq(1L, count(ev, "windowClosed 2"), "window 2: " + ev);
            int s = ev.indexOf("session close");
            check(ev.indexOf("windowClosed 1") < s && ev.indexOf("windowClosed 2") < s, "before the session's close: " + ev);
        }
    }

    static void audio_frame_reaches_the_hook() throws Exception {
        AudioHooks hooks = new AudioHooks();
        try (Rig r = audioRig(hooks, null)) {
            r.hello();
            r.open(3);
            byte[] samples = {1, 0, 2, 0, (byte) 255, (byte) 255, 0, (byte) 128};
            sendAudio(r, 3, AudioBlock.encode(1000000L, samples, 0, samples.length));
            Rig.await("the block reaches the hook", 2000, () -> hooks.blocks.size() == 1);
            AudioBlock b = hooks.blocks.get(0);
            eq(1000000L, b.ptsUs, "pts");
            eq(AudioBlock.FORMAT, b.format, "format");
            check(java.util.Arrays.equals(samples, b.samples), "samples");
            check(r.events.contains("audio 3"), "for window 3: " + r.events);
            r.open(4); // the session goes on
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
        }
    }

    static void audio_on_stream_0_is_a_protocol_error() throws Exception {
        AudioHooks hooks = new AudioHooks();
        try (Rig r = audioRig(hooks, null)) {
            r.hello();
            r.open(1);
            sendAudio(r, 0, AudioBlock.encode(1L, new byte[] {1, 2, 3, 4}, 0, 4));
            Msg e = r.control(0);
            eq("error", e.t, "error");
            eq("audio on stream 0", e.str("msg"), "msg");
            r.awaitExit(2000);
            check(hooks.blocks.isEmpty(), "nothing reached the hook");
        }
    }

    static void bad_audio_frame_is_a_protocol_error_without_samples() throws Exception {
        AudioHooks hooks = new AudioHooks();
        try (Rig r = audioRig(hooks, null)) {
            r.hello();
            r.open(1);
            sendAudio(r, 1, secretSamples(6));
            Msg e = r.control(0);
            eq("error", e.t, "error");
            eq("bad audio frame (6 bytes)", e.str("msg"), "msg");
            r.awaitExit(2000);
            check(hooks.blocks.isEmpty(), "nothing reached the hook");
            synchronized (r.logs) {
                for (String l : r.logs) {
                    check(!l.contains("zq7") && !l.contains("5813"), "a sample reached the log: " + l);
                }
            }
        }
        // A whole header with a bad format or a ragged length: the same, by size only.
        byte[] ragged = AudioBlock.encode(1L, new byte[] {1, 2, 3, 4}, 0, 4);
        ragged = java.util.Arrays.copyOf(ragged, ragged.length + 2);
        AudioHooks hooks2 = new AudioHooks();
        try (Rig r = audioRig(hooks2, null)) {
            r.hello();
            r.open(1);
            sendAudio(r, 1, ragged);
            eq("bad audio frame (15 bytes)", r.control(0).str("msg"), "msg");
            r.awaitExit(2000);
        }
    }

    static void audio_for_an_unknown_window_is_dropped() throws Exception {
        AudioHooks hooks = new AudioHooks();
        try (Rig r = audioRig(hooks, null)) {
            r.hello();
            byte[] p = AudioBlock.encode(1L, new byte[] {1, 2, 3, 4}, 0, 4);
            sendAudio(r, 9, p); // never opened
            r.open(2);
            r.send(2, "{\"t\":\"close\"}");
            eq("closed", r.control(2).t, "closed");
            sendAudio(r, 2, p); // closed
            r.open(4); // the session goes on
            sendAudio(r, 4, p);
            Rig.await("window 4's block", 2000, () -> hooks.blocks.size() == 1);
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            List<String> ev = new ArrayList<>(r.events);
            check(!ev.contains("audio 9") && !ev.contains("audio 2"), "dropped silently: " + ev);
            eq(1, hooks.blocks.size(), "only window 4's block");
        }
    }

    static void audio_state_from_the_host_is_a_protocol_error() throws Exception {
        String[] msgs = {"{\"t\":\"audio_state\",\"sound\":\"on\",\"mic\":\"on\"}", "{\"t\":\"recording\",\"on\":true}"};
        for (String json : msgs) {
            for (int stream : new int[] {0, 1}) {
                try (Rig r = audioRig(new AudioHooks(), null)) {
                    r.hello();
                    r.open(1);
                    r.send(stream, json);
                    Msg e = r.control(0);
                    eq("error", e.t, json + " on stream " + stream);
                    check(e.str("msg").contains("not valid"), "msg: " + e.str("msg"));
                    r.awaitExit(2000);
                }
            }
        }
    }

    static void send_window_and_send_audio_refuse_a_closed_window() throws Exception {
        AudioHooks hooks = new AudioHooks();
        Router[] router = {null};
        try (Rig r = audioRig(hooks, router)) {
            r.hello();
            check(!router[0].sendWindow(3, Msg.of("recording").put("on", true)), "before open");
            byte[] samples = {1, 0, 2, 0, 3, 0, 4, 0, 9, 9};
            check(!router[0].sendAudio(3, 1L, samples, 8), "audio before open");
            r.open(3);
            check(router[0].sendWindow(3, Msg.of("audio_state").put("sound", "on").put("mic", "off")), "live window");
            Msg m = r.control(3);
            eq("audio_state", m.t, "audio_state on 3");
            check(router[0].sendAudio(3, 77L, samples, 8), "live audio");
            Proto.Frame f = r.frame();
            eq(Proto.KIND_AUDIO, f.kind, "kind");
            eq(3, f.stream, "stream");
            AudioBlock b = AudioBlock.decode(f.payload);
            eq(77L, b.ptsUs, "pts");
            check(java.util.Arrays.equals(java.util.Arrays.copyOf(samples, 8), b.samples), "the first 8 bytes");
            check(!router[0].sendAudio(3, 1L, samples, 6), "a ragged block is refused");
            check(!router[0].sendWindow(9, Msg.of("recording").put("on", true)), "unknown window");
            r.send(3, "{\"t\":\"close\"}");
            eq("closed", r.control(3).t, "closed");
            check(!router[0].sendWindow(3, Msg.of("recording").put("on", true)), "closed window");
            check(!router[0].sendAudio(3, 1L, samples, 8), "audio to a closed window");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            check(r.frame() == null, "nothing after closed");
        }
    }

    /** Extras wired to a real {@link WindowAudio} over WindowAudioTest's fakes, as Main wires them. */
    static final class WiredAudio implements Router.Extras {
        final WindowAudioTest.FakeBackend backend = new WindowAudioTest.FakeBackend();
        final WindowAudioTest.FakeOut out = new WindowAudioTest.FakeOut();
        final WindowAudio wa = new WindowAudio(backend, out, new WindowAudioTest.DirectExecutor(),
            new WindowAudioTest.Threads(), l -> { });
        volatile Rig rig;

        @Override
        public void ime(int display, String op, String text) {
        }

        @Override
        public void clip(String text) {
        }

        @Override
        public void windowOpened(int win, String pkg, int user, boolean sound, boolean mic) {
            rig.event("windowOpened " + win);
            wa.open(win, WindowAudioTest.PKG, 0, sound, mic);
        }

        @Override
        public void windowClosed(int win) {
            rig.event("windowClosed " + win);
            wa.close(win);
        }
    }

    /**
     * Fix round 1 (G1, review A1): the app exits while its window is still opening (the poll's
     * close lands between the window going live and the open's audio hook). The window's audio
     * rules must not outlive it: no rule is registered and nothing is sent for it. A window opened
     * the normal way still gets its rules, and its close releases them.
     */
    static void close_during_open_leaves_no_audio_rule() throws Exception {
        WiredAudio a = new WiredAudio();
        Rig[] self = {null};
        try (Rig r = new Rig(rt -> {
            rt.setExtras(a);
            rt.setLabels((p, u) -> {
                if (u == 7) { // window 3's open: its app quits now, and the poll closes it
                    self[0].handles.get(3).vanished = true;
                    try {
                        Rig.await("the poll's close of window 3", 3000, () -> self[0].events.contains("close 3"));
                    } catch (InterruptedException e) {
                        Thread.currentThread().interrupt();
                    }
                }
                return null;
            });
        })) {
            self[0] = r;
            a.rig = r;
            r.hello();
            r.send(3, "{\"t\":\"open\",\"pkg\":\"com.android.settings\",\"user\":7,\"w\":1280,\"h\":800,\"dpi\":160}");
            boolean opened = false;
            while (!opened) {
                Proto.Frame f = r.frame();
                check(f != null, "EOF before window 3's opened");
                eq(3, f.stream, "stream");
                opened = "opened".equals(CODEC.decode(f.payload).t);
            }
            r.open(4); // normal order
            Rig.await("window 4's audio_state", 2000, () -> !a.out.to(4).isEmpty());
            List<String> ev = new ArrayList<>(r.events);
            check(ev.contains("close 3"), "window 3 closed: " + ev);
            check(!ev.contains("windowOpened 3") && !ev.contains("windowClosed 3"), "window 3's audio hooks: " + ev);
            eq(1L, a.backend.count("uid"), "only window 4 looked up a uid");
            eq(0, a.out.to(3).size(), "nothing sent for window 3");
            WindowAudioTest.isState(a.out.to(4).get(0), "on", "on", null, null);
            r.send(4, "{\"t\":\"close\"}");
            eq("closed", r.control(4).t, "closed 4");
            eq(1, a.backend.soundOf(WindowAudioTest.UID).releases.get(), "window 4's sound rule released");
            eq(1, a.backend.micOf(WindowAudioTest.UID).releases.get(), "window 4's mic rule released");
            r.send(0, "{\"t\":\"bye\"}");
            r.awaitExit(2000);
            a.wa.close();
        }
    }

    /**
     * R1(f), D2 and fix round 1 (G2): Main builds the backend through AudioSession.backend (tested in
     * AudioSessionTest) inside a catch of every Throwable, and its finally shuts the audio down
     * through AudioSession.close (window audio, the queued work, then the device) right after the
     * tree.
     */
    static void main_closes_window_audio_before_device_audio() throws Exception {
        String src = WindowAudioTest.source("Main.java");
        int tree = src.indexOf("uiTree.close();");
        int close = src.indexOf("AudioSession.close(windowAudio.get(), audioExec,");
        int next = src.indexOf("uiExec.shutdown();");
        check(tree >= 0 && close >= 0 && next >= 0, "Main.java lacks the close: " + tree + " " + close + " " + next);
        check(tree < close && close < next, "order uiTree < audio < uiExec: " + tree + " " + close + " " + next);
        check(src.contains("AudioSession.backend("), "the D2 decision is AudioSession's");
        int start = src.indexOf("private static void startAudio(");
        int end = src.indexOf("\n    }\n", start);
        check(start >= 0 && src.substring(start, end).contains("catch (Throwable e)"), "startAudio catches every Throwable");
        check(src.contains("Executors.newSingleThreadExecutor("), "a single-thread audio exec");
        check(src.contains("\"lantern-audio\""), "named lantern-audio");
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
            {"rejectsWrongToken", (Case) RouterTest::rejectsWrongToken},
            {"rejectsWrongVersion", (Case) RouterTest::rejectsWrongVersion},
            {"requiresHelloFirst", (Case) RouterTest::requiresHelloFirst},
            {"helloKeyboardFalseReachesStarter", (Case) RouterTest::helloKeyboardFalseReachesStarter},
            {"helloKeyboardAbsentIsTrue", (Case) RouterTest::helloKeyboardAbsentIsTrue},
            {"helloScreenOffFalseReachesStarter", (Case) RouterTest::helloScreenOffFalseReachesStarter},
            {"helloScreenOffAbsentIsTrue", (Case) RouterTest::helloScreenOffAbsentIsTrue},
            {"helloScreenOffNotBooleanIsProtocolError", (Case) RouterTest::helloScreenOffNotBooleanIsProtocolError},
            {"helloKeyboardNotBooleanIsProtocolError", (Case) RouterTest::helloKeyboardNotBooleanIsProtocolError},
            {"helloStartsSessionAndReplies", (Case) RouterTest::helloStartsSessionAndReplies},
            {"onSessionUpRunsAfterHelloReply", (Case) RouterTest::onSessionUpRunsAfterHelloReply},
            {"setExtrasAcceptsHandler", (Case) RouterTest::setExtrasAcceptsHandler},
            {"imeOnLiveWindowReachesExtras", (Case) RouterTest::imeOnLiveWindowReachesExtras},
            {"imeCarriesItsWindowsDisplay", (Case) RouterTest::imeCarriesItsWindowsDisplay},
            {"malformedControlNeverEchoesThePayload", (Case) RouterTest::malformedControlNeverEchoesThePayload},
            {"imeForUnknownWindowIgnored", (Case) RouterTest::imeForUnknownWindowIgnored},
            {"imeUnknownOpIsAnError", (Case) RouterTest::imeUnknownOpIsAnError},
            {"imeTextOverLimitIsAnError", (Case) RouterTest::imeTextOverLimitIsAnError},
            {"clipOnStream0ReachesExtras", (Case) RouterTest::clipOnStream0ReachesExtras},
            {"clipOverLimitIsAnError", (Case) RouterTest::clipOverLimitIsAnError},
            {"clipOnWindowStreamIsAnError", (Case) RouterTest::clipOnWindowStreamIsAnError},
            {"unlockPayloadNeverLogged", (Case) RouterTest::unlockPayloadNeverLogged},
            {"lockMessagesFromHostAreErrors", (Case) RouterTest::lockMessagesFromHostAreErrors},
            {"openFailureCallsOpenFailedFirst", (Case) RouterTest::openFailureCallsOpenFailedFirst},
            {"openThenCloseCallsFactoryAndClose", (Case) RouterTest::openThenCloseCallsFactoryAndClose},
            {"openedSaysMovedForAnExistingTask", (Case) RouterTest::openedSaysMovedForAnExistingTask},
            {"openedCarriesLabelAndWork", (Case) RouterTest::openedCarriesLabelAndWork},
            {"openedWithoutLabelHasNoLabelKey", (Case) RouterTest::openedWithoutLabelHasNoLabelKey},
            {"eofClosesAllDisplays", (Case) RouterTest::eofClosesAllDisplays},
            {"appExitSendsClosedAppExited", (Case) RouterTest::appExitSendsClosedAppExited},
            {"streamFailureClosesWithErrorOffDrainThread", (Case) RouterTest::streamFailureClosesWithErrorOffDrainThread},
            {"streamFailureDuringCloseIgnored", (Case) RouterTest::streamFailureDuringCloseIgnored},
            {"resizeAndRotationSendResized", (Case) RouterTest::resizeAndRotationSendResized},
            {"inputAndFocusRouteToWindow", (Case) RouterTest::inputAndFocusRouteToWindow},
            {"pointerScalesToTheEncodedVideo", (Case) RouterTest::pointerScalesToTheEncodedVideo},
            {"openFailureSendsErrorAndClosed", (Case) RouterTest::openFailureSendsErrorAndClosed},
            {"unknownControlTypeIsAnError", (Case) RouterTest::unknownControlTypeIsAnError},
            {"blockedWriterDoesNotHangTeardown", (Case) RouterTest::blockedWriterDoesNotHangTeardown},
            {"helloNotificationsParsed", (Case) RouterTest::helloNotificationsParsed},
            {"notifOpenGoesToItsWindowsDisplay", (Case) RouterTest::notifOpenGoesToItsWindowsDisplay},
            {"notifOpenForUnknownWindowIgnored", (Case) RouterTest::notifOpenForUnknownWindowIgnored},
            {"displayOpenFollowsTheWindows", (Case) RouterTest::displayOpenFollowsTheWindows},
            {"displayOpenSkipsAClosingWindow", (Case) RouterTest::displayOpenSkipsAClosingWindow},
            {"notifOpenHandlerThrowIsLoggedByClass", (Case) RouterTest::notifOpenHandlerThrowIsLoggedByClass},
            {"notifOpenBadKeyIsProtocolErrorWithoutValue", (Case) RouterTest::notifOpenBadKeyIsProtocolErrorWithoutValue},
            {"notifOpenOnWindowStreamIsProtocolError", (Case) RouterTest::notifOpenOnWindowStreamIsProtocolError},
            {"notifOpenDefaultExtrasIgnore", (Case) RouterTest::notifOpenDefaultExtrasIgnore},
            {"ui_tree_for_a_live_window_calls_extras", (Case) RouterTest::ui_tree_for_a_live_window_calls_extras},
            {"ui_type_for_a_live_window_calls_extras", (Case) RouterTest::ui_type_for_a_live_window_calls_extras},
            {"ui_type_for_unknown_window_answers_no_window", (Case) RouterTest::ui_type_for_unknown_window_answers_no_window},
            {"ui_type_bad_fields_are_a_protocol_error_without_the_value", (Case) RouterTest::ui_type_bad_fields_are_a_protocol_error_without_the_value},
            {"ui_type_result_from_the_host_is_a_protocol_error", (Case) RouterTest::ui_type_result_from_the_host_is_a_protocol_error},
            {"lock_query_calls_extras_with_the_id", (Case) RouterTest::lock_query_calls_extras_with_the_id},
            {"clip_read_calls_extras_with_the_id", (Case) RouterTest::clip_read_calls_extras_with_the_id},
            {"clip_write_calls_extras_with_id_and_text", (Case) RouterTest::clip_write_calls_extras_with_id_and_text},
            {"clip_write_over_max_clip_is_a_protocol_error_by_size", (Case) RouterTest::clip_write_over_max_clip_is_a_protocol_error_by_size},
            {"empty_clip_write_is_a_protocol_error", (Case) RouterTest::empty_clip_write_is_a_protocol_error},
            {"bad_ids_are_protocol_errors_without_the_value", (Case) RouterTest::bad_ids_are_protocol_errors_without_the_value},
            {"agent_requests_on_a_window_stream_are_protocol_errors", (Case) RouterTest::agent_requests_on_a_window_stream_are_protocol_errors},
            {"lock_state_and_clip_result_from_the_host_are_protocol_errors", (Case) RouterTest::lock_state_and_clip_result_from_the_host_are_protocol_errors},
            {"a_throwing_clip_write_handler_is_logged_by_class", (Case) RouterTest::a_throwing_clip_write_handler_is_logged_by_class},
            {"ui_tree_for_unknown_window_answers_no_window", (Case) RouterTest::ui_tree_for_unknown_window_answers_no_window},
            {"ui_tree_on_a_window_stream_is_a_protocol_error", (Case) RouterTest::ui_tree_on_a_window_stream_is_a_protocol_error},
            {"ui_tree_bad_id_is_a_protocol_error_without_the_value", (Case) RouterTest::ui_tree_bad_id_is_a_protocol_error_without_the_value},
            {"ui_tree_result_from_the_host_is_a_protocol_error", (Case) RouterTest::ui_tree_result_from_the_host_is_a_protocol_error},
            {"open_passes_audio_wants_to_the_hook", (Case) RouterTest::open_passes_audio_wants_to_the_hook},
            {"open_audio_field_not_boolean_is_a_protocol_error", (Case) RouterTest::open_audio_field_not_boolean_is_a_protocol_error},
            {"open_with_a_throwing_audio_hook_still_opens", (Case) RouterTest::open_with_a_throwing_audio_hook_still_opens},
            {"close_window_releases_its_rules", (Case) RouterTest::close_window_releases_its_rules},
            {"app_exit_calls_window_closed", (Case) RouterTest::app_exit_calls_window_closed},
            {"teardown_releases_every_rule", (Case) RouterTest::teardown_releases_every_rule},
            {"audio_frame_reaches_the_hook", (Case) RouterTest::audio_frame_reaches_the_hook},
            {"audio_on_stream_0_is_a_protocol_error", (Case) RouterTest::audio_on_stream_0_is_a_protocol_error},
            {"bad_audio_frame_is_a_protocol_error_without_samples", (Case) RouterTest::bad_audio_frame_is_a_protocol_error_without_samples},
            {"audio_for_an_unknown_window_is_dropped", (Case) RouterTest::audio_for_an_unknown_window_is_dropped},
            {"audio_state_from_the_host_is_a_protocol_error", (Case) RouterTest::audio_state_from_the_host_is_a_protocol_error},
            {"send_window_and_send_audio_refuse_a_closed_window", (Case) RouterTest::send_window_and_send_audio_refuse_a_closed_window},
            {"main_closes_window_audio_before_device_audio", (Case) RouterTest::main_closes_window_audio_before_device_audio},
            {"close_during_open_leaves_no_audio_rule", (Case) RouterTest::close_during_open_leaves_no_audio_rule},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   RouterTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL RouterTest." + c[0] + ": " + t);
            }
        }
        System.out.println("RouterTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
