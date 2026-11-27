package dev.lantern.helper;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.AbstractExecutorService;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;

/**
 * Host-JVM tests for {@link WindowAudio}: a fake {@link WindowAudio.Backend} that records every call,
 * fake rules driven by queues and latches, a direct executor and a thread factory that records the
 * threads it made. Android classes (and so {@link DeviceAudio}) must never be loaded here.
 */
public final class WindowAudioTest {
    static final String SECRET = "zq7-agent-secret-5813";
    static final String PKG = "dev.lantern.test.audio";
    static final int UID = 10123;
    static final long WAIT_MS = 3000;

    // ---------------------------------------------------------------------------------------------
    // Fakes

    /** What a sound rule's read hands out: a block, an exception, or an end. */
    static final class FakeSound implements WindowAudio.SoundRule {
        final int uid;
        final LinkedBlockingQueue<Object> feed = new LinkedBlockingQueue<>();
        final AtomicInteger delivered = new AtomicInteger();
        final AtomicInteger releases = new AtomicInteger();
        volatile boolean released;
        /** Ignores interrupts: read returns only after release() (as a stuck AudioRecord might). */
        boolean stubborn;
        boolean releaseThrows;

        FakeSound(int uid) {
            this.uid = uid;
        }

        @Override
        public int read(byte[] buf, int off, int len) throws IOException {
            while (true) {
                if (released) {
                    return -1;
                }
                Object o;
                try {
                    o = feed.poll(5, TimeUnit.MILLISECONDS);
                } catch (InterruptedException e) {
                    if (stubborn) {
                        continue;
                    }
                    return -1;
                }
                if (o == null) {
                    continue;
                }
                delivered.incrementAndGet();
                if (o instanceof IOException) {
                    throw (IOException) o;
                }
                if (o instanceof RuntimeException) {
                    throw (RuntimeException) o;
                }
                if (o instanceof Integer) {
                    return (Integer) o;
                }
                byte[] b = (byte[]) o;
                int n = Math.min(len, b.length);
                System.arraycopy(b, 0, buf, off, n);
                return n;
            }
        }

        @Override
        public void release() {
            releases.incrementAndGet();
            released = true;
            if (releaseThrows) {
                throw new IllegalStateException(SECRET);
            }
        }
    }

    static final class FakeMic implements WindowAudio.MicRule {
        final int uid;
        final List<byte[]> writes = Collections.synchronizedList(new ArrayList<>());
        final AtomicInteger releases = new AtomicInteger();
        volatile boolean released;
        /** While closed, a non-zero block's write waits (a write in flight). */
        volatile CountDownLatch gate;
        boolean releaseThrows;
        /** Once set, every write throws it (the app's AudioTrack source died). */
        volatile IOException writeThrows;

        FakeMic(int uid) {
            this.uid = uid;
        }

        @Override
        public void write(byte[] buf, int off, int len) throws IOException {
            IOException t = writeThrows;
            if (t != null) {
                throw t;
            }
            byte[] b = Arrays.copyOfRange(buf, off, off + len);
            writes.add(b);
            CountDownLatch g = gate;
            if (g != null && !AudioBlock.silent(b, 0, b.length)) {
                try {
                    g.await(WAIT_MS, TimeUnit.MILLISECONDS);
                } catch (InterruptedException e) {
                    throw new IOException("interrupted");
                }
            }
        }

        @Override
        public void release() {
            releases.incrementAndGet();
            released = true;
            if (releaseThrows) {
                throw new IllegalStateException(SECRET);
            }
        }

        List<byte[]> nonZero() {
            List<byte[]> out = new ArrayList<>();
            synchronized (writes) {
                for (byte[] b : writes) {
                    if (!AudioBlock.silent(b, 0, b.length)) {
                        out.add(b);
                    }
                }
            }
            return out;
        }
    }

    static final class FakeBackend implements WindowAudio.Backend {
        final List<String> calls = Collections.synchronizedList(new ArrayList<>());
        final Map<String, Integer> uids = new HashMap<>();
        Exception uidThrows;
        final Map<Integer, Exception> soundThrows = new HashMap<>();
        final Map<Integer, Exception> micThrows = new HashMap<>();
        final List<FakeSound> sounds = Collections.synchronizedList(new ArrayList<>());
        final List<FakeMic> mics = Collections.synchronizedList(new ArrayList<>());
        boolean watchNull;
        volatile Consumer<Set<Integer>> watcher;
        final AtomicInteger watchCloses = new AtomicInteger();
        Set<Integer> recordingNow = new HashSet<>();
        /** Applied to every new sound rule before it is handed out. */
        Consumer<FakeSound> onSound = s -> { };
        Consumer<FakeMic> onMic = m -> { };

        FakeBackend() {
            uids.put(PKG, UID);
        }

        @Override
        public int uid(String pkg, int user) throws Exception {
            calls.add("uid " + pkg + " " + user);
            if (uidThrows != null) {
                throw uidThrows;
            }
            return uids.get(pkg);
        }

        @Override
        public WindowAudio.SoundRule sound(int uid) throws Exception {
            calls.add("sound " + uid);
            Exception e = soundThrows.get(uid);
            if (e != null) {
                throw e;
            }
            FakeSound s = new FakeSound(uid);
            onSound.accept(s);
            sounds.add(s);
            return s;
        }

        @Override
        public WindowAudio.MicRule mic(int uid) throws Exception {
            calls.add("mic " + uid);
            Exception e = micThrows.get(uid);
            if (e != null) {
                throw e;
            }
            FakeMic m = new FakeMic(uid);
            onMic.accept(m);
            mics.add(m);
            return m;
        }

        @Override
        public AutoCloseable watch(Consumer<Set<Integer>> recordingUids) {
            calls.add("watch");
            if (watchNull) {
                return null;
            }
            watcher = recordingUids;
            return () -> {
                calls.add("watch_close");
                watchCloses.incrementAndGet();
            };
        }

        /** Runs inside {@link #recordingNow()} before it answers (a callback racing the read). */
        volatile Runnable duringRecordingNow;

        @Override
        public Set<Integer> recordingNow() {
            calls.add("recordingNow");
            Set<Integer> now = new HashSet<>(recordingNow);
            Runnable r = duringRecordingNow;
            if (r != null) {
                r.run();
            }
            return now;
        }

        long count(String prefix) {
            synchronized (calls) {
                return calls.stream().filter(c -> c.startsWith(prefix)).count();
            }
        }

        FakeSound soundOf(int uid) {
            synchronized (sounds) {
                for (FakeSound s : sounds) {
                    if (s.uid == uid) {
                        return s;
                    }
                }
            }
            throw new AssertionError("no sound rule for " + uid);
        }

        FakeMic micOf(int uid) {
            synchronized (mics) {
                for (FakeMic m : mics) {
                    if (m.uid == uid) {
                        return m;
                    }
                }
            }
            throw new AssertionError("no mic rule for " + uid);
        }
    }

    static final class FakeOut implements WindowAudio.Out {
        /** {win, Msg} in order. */
        final List<Object[]> sent = Collections.synchronizedList(new ArrayList<>());
        /** {win, ptsUs, samples} in order. */
        final List<Object[]> sounds = Collections.synchronizedList(new ArrayList<>());

        /** Called first in every {@link #sound} (on the pump's thread). */
        volatile Consumer<Integer> onSound = w -> { };

        @Override
        public void sound(int win, long ptsUs, byte[] samples, int len) {
            onSound.accept(win);
            sounds.add(new Object[] {win, ptsUs, Arrays.copyOf(samples, len)});
        }

        @Override
        public void send(int win, Msg m) {
            sent.add(new Object[] {win, m});
        }

        List<Msg> to(int win) {
            List<Msg> out = new ArrayList<>();
            synchronized (sent) {
                for (Object[] s : sent) {
                    if ((Integer) s[0] == win) {
                        out.add((Msg) s[1]);
                    }
                }
            }
            return out;
        }

        List<Integer> soundWins() {
            List<Integer> out = new ArrayList<>();
            synchronized (sounds) {
                for (Object[] s : sounds) {
                    out.add((Integer) s[0]);
                }
            }
            return out;
        }
    }

    /** Runs every task at once on the caller's thread. */
    static final class DirectExecutor extends AbstractExecutorService {
        volatile boolean shut;

        @Override
        public void execute(Runnable r) {
            r.run();
        }

        @Override
        public void shutdown() {
            shut = true;
        }

        @Override
        public List<Runnable> shutdownNow() {
            shut = true;
            return new ArrayList<>();
        }

        @Override
        public boolean isShutdown() {
            return shut;
        }

        @Override
        public boolean isTerminated() {
            return shut;
        }

        @Override
        public boolean awaitTermination(long timeout, TimeUnit unit) {
            return true;
        }
    }

    static final class Threads implements ThreadFactory {
        final List<Thread> made = Collections.synchronizedList(new ArrayList<>());

        @Override
        public Thread newThread(Runnable r) {
            Thread t = new Thread(r, "test-audio-" + made.size());
            t.setDaemon(true);
            made.add(t);
            return t;
        }

        void joinAll() throws InterruptedException {
            List<Thread> copy;
            synchronized (made) {
                copy = new ArrayList<>(made);
            }
            for (Thread t : copy) {
                t.join(WAIT_MS);
                check(!t.isAlive(), t.getName() + " still runs");
            }
        }
    }

    static final class Rig {
        final FakeBackend backend;
        final FakeOut out = new FakeOut();
        final Threads threads = new Threads();
        final List<String> log = Collections.synchronizedList(new ArrayList<>());
        final WindowAudio wa;

        Rig() {
            this(new FakeBackend());
        }

        Rig(FakeBackend backend) {
            this(backend, backend);
        }

        Rig(FakeBackend backend, WindowAudio.Backend used) {
            this(backend, used, new DirectExecutor());
        }

        Rig(FakeBackend backend, WindowAudio.Backend used, java.util.concurrent.ExecutorService exec) {
            this.backend = backend;
            wa = new WindowAudio(used, out, exec, threads, log::add);
        }

        String logText() {
            synchronized (log) {
                return String.join("\n", log);
            }
        }
    }

    static Map<String, Object> state(String sound, String mic, String soundMsg, String micMsg) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("sound", sound);
        m.put("mic", mic);
        if (soundMsg != null) {
            m.put("sound_msg", soundMsg);
        }
        if (micMsg != null) {
            m.put("mic_msg", micMsg);
        }
        return m;
    }

    static void isState(Msg m, String sound, String mic, String soundMsg, String micMsg) {
        eq("audio_state", m.t, "type");
        eq(state(sound, mic, soundMsg, micMsg), new LinkedHashMap<>(m.fields()), "audio_state");
    }

    static void isRecording(Msg m, boolean on) {
        eq("recording", m.t, "type");
        eq(Collections.singletonMap("on", on), new LinkedHashMap<>(m.fields()), "recording");
    }

    static void waitFor(BooleanSupplier ok, String what) throws InterruptedException {
        long end = System.nanoTime() + WAIT_MS * 1000000L;
        while (!ok.getAsBoolean()) {
            if (System.nanoTime() > end) {
                throw new AssertionError("timed out waiting for " + what);
            }
            Thread.sleep(2);
        }
    }

    /** Runs {@code r} on its own thread; fails if it has not returned within 500 ms (the caller was blocked). */
    static void bounded(Runnable r, String what) throws InterruptedException {
        Thread t = new Thread(r, "test-caller");
        t.setDaemon(true);
        t.start();
        t.join(500);
        check(!t.isAlive(), what + " blocked the caller");
    }

    static byte[] block(int seed) {
        byte[] b = new byte[AudioBlock.BLOCK_BYTES];
        for (int i = 0; i < b.length; i++) {
            b[i] = (byte) (seed + i % 7 + 1);
        }
        return b;
    }

    static byte[] secretBlock() {
        byte[] s = SECRET.getBytes(StandardCharsets.UTF_8);
        byte[] b = new byte[AudioBlock.BLOCK_BYTES];
        for (int i = 0; i < b.length; i++) {
            b[i] = s[i % s.length];
        }
        return b;
    }

    static AudioBlock micBlock(byte[] samples) {
        return new AudioBlock(1000L, AudioBlock.FORMAT, samples);
    }

    // ---------------------------------------------------------------------------------------------
    // Cases

    static void open_registers_sound_and_mic_for_the_apps_uid() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, true, true);
        eq(1L, r.backend.count("uid " + PKG + " 0"), "uid calls");
        eq(1L, r.backend.count("sound 10123"), "sound calls");
        eq(1L, r.backend.count("mic 10123"), "mic calls");
        List<Msg> got = r.out.to(3);
        eq(1, got.size(), "messages " + got);
        isState(got.get(0), "on", "on", null, null);
        r.wa.close();
    }

    static void unwanted_halves_register_nothing() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, false, false);
        eq(0L, r.backend.count("sound"), "sound calls");
        eq(0L, r.backend.count("mic"), "mic calls");
        eq(0L, r.backend.count("watch"), "watch calls");
        isState(r.out.to(3).get(0), "off", "off", null, null);
        r.wa.close();
    }

    static void refused_rule_reports_the_limit() throws Exception {
        Rig r = new Rig();
        r.backend.soundThrows.put(UID, new WindowAudio.Refused());
        r.wa.open(3, PKG, 0, true, true);
        eq(1L, r.backend.count("mic 10123"), "mic still tried");
        isState(r.out.to(3).get(0), "unavailable", "on", WindowAudio.MSG_LIMIT, null);
        r.wa.close();
    }

    static void uid_read_failure_reports_both_unavailable() throws Exception {
        Rig r = new Rig();
        r.backend.uidThrows = new IllegalArgumentException(SECRET);
        r.wa.open(3, PKG, 0, true, true);
        eq(0L, r.backend.count("sound"), "sound calls");
        eq(0L, r.backend.count("mic"), "mic calls");
        isState(r.out.to(3).get(0), "unavailable", "unavailable", WindowAudio.MSG_NO_UID, WindowAudio.MSG_NO_UID);
        r.wa.close();
        check(!r.logText().contains("zq7"), "log: " + r.logText());
    }

    static void system_uid_gets_no_rule() throws Exception {
        Rig r = new Rig();
        r.backend.uids.put(PKG, 1000);
        r.wa.open(3, PKG, 0, true, true);
        eq(0L, r.backend.count("sound"), "sound calls");
        eq(0L, r.backend.count("mic"), "mic calls");
        isState(r.out.to(3).get(0), "unavailable", "unavailable", WindowAudio.MSG_SYSTEM, WindowAudio.MSG_SYSTEM);
        r.wa.close();

        Rig w = new Rig();
        w.backend.uids.put(PKG, 1010123);
        w.wa.open(3, PKG, 10, true, true);
        eq(1L, w.backend.count("sound 1010123"), "work profile app registered");
        eq(1L, w.backend.count("mic 1010123"), "work profile app mic registered");
        isState(w.out.to(3).get(0), "on", "on", null, null);
        w.wa.close();
    }

    static void throw_reports_the_class_only() throws Exception {
        Rig r = new Rig();
        r.backend.soundThrows.put(UID, new IllegalStateException(SECRET));
        r.wa.open(3, PKG, 0, true, true);
        isState(r.out.to(3).get(0), "unavailable", "on", "audio rule failed (IllegalStateException)", null);
        r.wa.close();
        check(!r.logText().contains("zq7"), "log: " + r.logText());
        synchronized (r.out.sent) {
            for (Object[] s : r.out.sent) {
                for (Object v : ((Msg) s[1]).fields().values()) {
                    check(!String.valueOf(v).contains("zq7"), "message: " + v);
                }
            }
        }
    }

    static void rules_are_counted_per_uid() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, true, true);
        r.wa.open(4, PKG, 0, true, true);
        eq(1L, r.backend.count("sound"), "one sound rule");
        eq(1L, r.backend.count("mic"), "one mic rule");
        isState(r.out.to(4).get(0), "on", "on", null, null);
        r.wa.close(3);
        eq(0, r.backend.soundOf(UID).releases.get(), "sound kept for window 4");
        eq(0, r.backend.micOf(UID).releases.get(), "mic kept for window 4");
        r.wa.close(4);
        eq(1, r.backend.soundOf(UID).releases.get(), "sound released once");
        eq(1, r.backend.micOf(UID).releases.get(), "mic released once");
        check(r.logText().contains("audio: released uid_user=0"), "log: " + r.logText());
        r.wa.close();
        eq(1, r.backend.soundOf(UID).releases.get(), "sound still released once");
        eq(1, r.backend.micOf(UID).releases.get(), "mic still released once");
        r.threads.joinAll();
    }

    static void sound_goes_to_the_lowest_window_of_the_uid() throws Exception {
        Rig r = new Rig();
        r.wa.open(4, PKG, 0, true, false);
        r.wa.open(3, PKG, 0, true, false);
        FakeSound s = r.backend.soundOf(UID);
        s.feed.add(block(1));
        waitFor(() -> r.out.sounds.size() == 1, "first block");
        eq(Arrays.asList(3), r.out.soundWins(), "to window 3");
        r.wa.close(3);
        s.feed.add(block(2));
        waitFor(() -> r.out.sounds.size() == 2, "second block");
        eq(Arrays.asList(3, 4), r.out.soundWins(), "then to window 4");
        r.wa.close();
        r.threads.joinAll();
    }

    static void silent_blocks_are_not_sent() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, true, false);
        FakeSound s = r.backend.soundOf(UID);
        s.feed.add(new byte[AudioBlock.BLOCK_BYTES]);
        s.feed.add(block(9));
        s.feed.add(new byte[AudioBlock.BLOCK_BYTES]);
        waitFor(() -> s.delivered.get() == 3, "three reads");
        // The third read happens only after the second block was handled.
        eq(1, r.out.sounds.size(), "one block sent");
        eq(AudioBlock.BLOCK_BYTES, ((byte[]) r.out.sounds.get(0)[2]).length, "block size");
        check(Arrays.equals(block(9), (byte[]) r.out.sounds.get(0)[2]), "the non-zero block");
        r.wa.close();
        r.threads.joinAll();
        eq(1, r.out.sounds.size(), "still one block sent");
    }

    static void read_failure_reports_stopped() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, true, false);
        FakeSound s = r.backend.soundOf(UID);
        s.feed.add(new IOException(SECRET));
        waitFor(() -> r.out.to(3).size() == 2, "a second audio_state");
        eq(1, s.releases.get(), "rule released");
        isState(r.out.to(3).get(1), "unavailable", "off", "audio stopped (IOException)", null);
        r.threads.joinAll();
        r.wa.close();
        eq(1, s.releases.get(), "released once");
        check(!r.logText().contains("zq7"), "log: " + r.logText());
    }

    static void mic_in_never_blocks_the_caller() throws Exception {
        Rig r = new Rig();
        CountDownLatch gate = new CountDownLatch(1);
        r.backend.onMic = m -> m.gate = gate;
        r.wa.open(3, PKG, 0, false, true);
        FakeMic m = r.backend.micOf(UID);
        bounded(() -> r.wa.micIn(3, micBlock(block(1))), "micIn of block 1");
        waitFor(() -> m.nonZero().size() == 1, "block 1 in flight");
        long t0 = System.nanoTime();
        bounded(() -> {
            for (int i = 2; i <= 100; i++) {
                r.wa.micIn(3, micBlock(block(i)));
            }
        }, "99 micIn");
        long ms = (System.nanoTime() - t0) / 1000000;
        check(gate.getCount() == 1, "the write is still blocked");
        check(ms < 500, "100 micIn took " + ms + " ms");
        gate.countDown();
        waitFor(() -> m.nonZero().size() == 11, "the newest 10 blocks");
        List<byte[]> got = m.nonZero();
        check(Arrays.equals(block(1), got.get(0)), "the one in flight first");
        for (int i = 0; i < 10; i++) {
            check(Arrays.equals(block(91 + i), got.get(1 + i)), "block " + (91 + i) + " in order");
        }
        r.wa.close();
        check(r.logText().contains("audio: dropped mic=89 no_rule=0"), "log: " + r.logText());
        r.threads.joinAll();
    }

    static void mic_is_fed_zeros_when_nothing_arrives() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, false, true);
        FakeMic m = r.backend.micOf(UID);
        // MIC_IDLE_MS (20 ms) without a block: the pump writes zeros. Wait on the observed write.
        waitFor(() -> {
            synchronized (m.writes) {
                for (byte[] b : m.writes) {
                    if (b.length == AudioBlock.BLOCK_BYTES && AudioBlock.silent(b, 0, b.length)) {
                        return true;
                    }
                }
            }
            return false;
        }, "a zero block");
        r.wa.close();
        r.threads.joinAll();
    }

    static void mic_for_a_window_without_a_mic_rule_is_dropped() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, true, false);
        r.wa.micIn(3, micBlock(block(1)));
        eq(0, r.backend.mics.size(), "no mic rule");
        r.wa.close();
        check(r.logText().contains("audio: dropped mic=0 no_rule=1"), "log: " + r.logText());
        r.threads.joinAll();
    }

    static void recording_edges_per_window() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, true, true);
        r.wa.open(4, PKG, 0, true, false);
        Consumer<Set<Integer>> cb = r.backend.watcher;
        check(cb != null, "watch started");
        cb.accept(Collections.singleton(UID));
        cb.accept(Collections.singleton(UID));
        cb.accept(Collections.emptySet());
        List<Msg> three = r.out.to(3);
        eq(3, three.size(), "messages to 3: " + three);
        isRecording(three.get(1), true);
        isRecording(three.get(2), false);
        List<Msg> four = r.out.to(4);
        eq(1, four.size(), "messages to 4: " + four);
        isState(four.get(0), "on", "off", null, null);
        r.wa.close();
        check(r.logText().contains("audio: win=3 recording=true"), "log: " + r.logText());
        check(r.logText().contains("audio: win=3 recording=false"), "log: " + r.logText());
    }

    static void recording_now_is_read_after_the_mic_rule() throws Exception {
        Rig r = new Rig();
        r.backend.recordingNow.add(UID);
        r.wa.open(3, PKG, 0, false, true);
        List<String> calls;
        synchronized (r.backend.calls) {
            calls = new ArrayList<>(r.backend.calls);
        }
        check(calls.indexOf("mic 10123") < calls.indexOf("recordingNow"), "order " + calls);
        List<Msg> got = r.out.to(3);
        eq(2, got.size(), "messages " + got);
        isState(got.get(0), "off", "on", null, null);
        isRecording(got.get(1), true);
        // The callback saying the same is no edge.
        r.backend.watcher.accept(Collections.singleton(UID));
        eq(2, r.out.to(3).size(), "no second recording");
        r.wa.close();
    }

    static void no_watch_makes_the_mic_unavailable() throws Exception {
        Rig r = new Rig();
        r.backend.watchNull = true;
        r.wa.open(3, PKG, 0, true, true);
        eq(1, r.backend.micOf(UID).releases.get(), "mic rule released");
        eq(0, r.backend.soundOf(UID).releases.get(), "sound rule kept");
        isState(r.out.to(3).get(0), "on", "unavailable", null, WindowAudio.MSG_NO_WATCH);
        r.wa.micIn(3, micBlock(block(1)));
        r.wa.close();
        check(r.logText().contains("no_rule=1"), "log: " + r.logText());
        eq(1, r.backend.micOf(UID).releases.get(), "mic released once");
        eq(1, r.backend.soundOf(UID).releases.get(), "sound released at close");
        r.threads.joinAll();
    }

    static void close_window_sends_nothing_after() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, true, true);
        FakeSound s = r.backend.soundOf(UID);
        Consumer<Set<Integer>> cb = r.backend.watcher;
        s.feed.add(block(1));
        waitFor(() -> r.out.sounds.size() == 1, "first block");
        int sent = r.out.sent.size();
        r.wa.close(3);
        s.feed.add(block(2));
        s.feed.add(block(3));
        cb.accept(Collections.singleton(UID));
        r.wa.micIn(3, micBlock(block(4)));
        r.threads.joinAll();
        eq(1, r.out.sounds.size(), "no block after close");
        eq(sent, r.out.sent.size(), "no message after close");
        eq(1, r.backend.watchCloses.get(), "watch stopped with the last mic rule");
        r.wa.close();
        eq(1, r.out.sounds.size(), "still no block");
    }

    static void close_all_releases_everything() throws Exception {
        FakeBackend b = new FakeBackend();
        b.uids.put("a", 10201);
        b.uids.put("b", 10202);
        b.uids.put("c", 10203);
        b.onSound = s -> {
            s.stubborn = s.uid == 10201;
            s.releaseThrows = s.uid == 10202;
        };
        b.onMic = m -> m.releaseThrows = m.uid == 10203;
        Rig r = new Rig(b);
        r.wa.open(1, "a", 0, true, true);
        r.wa.open(2, "b", 0, true, true);
        r.wa.open(3, "c", 0, true, true);
        eq(3, b.sounds.size(), "three sound rules");
        eq(3, b.mics.size(), "three mic rules");
        long t0 = System.nanoTime();
        r.wa.close();
        long ms = (System.nanoTime() - t0) / 1000000;
        check(ms < WindowAudio.CLOSE_MS, "close took " + ms + " ms");
        for (FakeSound s : b.sounds) {
            eq(1, s.releases.get(), "sound " + s.uid + " released");
        }
        for (FakeMic m : b.mics) {
            eq(1, m.releases.get(), "mic " + m.uid + " released");
        }
        eq(1, b.watchCloses.get(), "watch stopped");
        r.threads.joinAll();
        check(!r.logText().contains("zq7"), "log: " + r.logText());
        // After close() an open is a no-op.
        r.wa.open(4, "a", 0, true, true);
        eq(3, b.sounds.size(), "no rule after close");
    }

    static void capped_backend_refuses_past_the_cap() throws Exception {
        FakeBackend b = new FakeBackend();
        b.uids.put("other", 10456);
        b.uids.put("third", 10789);
        Rig r = new Rig(b, new WindowAudio.Capped(b, 1));
        r.wa.open(3, PKG, 0, true, true);
        r.wa.open(4, "other", 0, true, true);
        r.wa.open(5, PKG, 0, true, true);
        isState(r.out.to(3).get(0), "on", "on", null, null);
        isState(r.out.to(4).get(0), "unavailable", "unavailable", WindowAudio.MSG_LIMIT, WindowAudio.MSG_LIMIT);
        isState(r.out.to(5).get(0), "on", "on", null, null);
        eq(1L, b.count("sound"), "the refused uid never reached the phone");
        r.wa.close(3);
        r.wa.close(5);
        r.wa.open(6, "third", 0, true, true);
        isState(r.out.to(6).get(0), "on", "on", null, null);
        eq(1L, b.count("sound 10789"), "the new uid got rules");
        r.wa.close();
        r.threads.joinAll();
    }

    static void parse_cap() {
        eq(1, WindowAudio.Capped.parseCap("1"), "1");
        eq(5, WindowAudio.Capped.parseCap(" 5\n"), "5");
        for (String s : new String[] {"0", "6", "x", "", null}) {
            eq(0, WindowAudio.Capped.parseCap(s), String.valueOf(s));
        }
        eq("/data/local/tmp/lantern-test-audio-cap", WindowAudio.Capped.CAP_FILE, "cap file");
    }

    static void broken_backend_reports_unavailable() throws Exception {
        FakeOut out = new FakeOut();
        List<String> log = Collections.synchronizedList(new ArrayList<>());
        WindowAudio wa = new WindowAudio(new WindowAudio.Broken(new UnsatisfiedLinkError(SECRET)), out,
            new DirectExecutor(), new Threads(), log::add);
        wa.open(3, PKG, 0, true, true);
        String why = "audio rule failed (IllegalStateException)";
        isState(out.to(3).get(0), "unavailable", "unavailable", why, why);
        wa.micIn(3, micBlock(block(1)));
        wa.close(3);
        wa.close();
        synchronized (log) {
            for (String l : log) {
                check(!l.contains("zq7"), "log: " + l);
            }
        }
    }

    static void audio_logs_counts_only() throws Exception {
        FakeBackend b = new FakeBackend();
        b.uids.put("thrower", 10999);
        b.soundThrows.put(10999, new IllegalStateException(SECRET));
        // A release that throws with the secret: its log line must name the class only.
        b.onMic = mic -> mic.releaseThrows = mic.uid == 10999;
        b.recordingNow.add(UID);
        Rig r = new Rig(b);
        r.wa.open(3, PKG, 0, true, true);
        r.wa.open(4, "thrower", 0, true, true);
        FakeSound s = b.soundOf(UID);
        FakeMic m = b.micOf(UID);
        s.feed.add(secretBlock());
        waitFor(() -> r.out.sounds.size() == 1, "a sound block");
        for (int i = 0; i < 20; i++) {
            r.wa.micIn(3, micBlock(secretBlock()));
        }
        waitFor(() -> !m.nonZero().isEmpty(), "a mic block");
        r.backend.watcher.accept(Collections.emptySet());
        s.feed.add(new IOException(SECRET));
        waitFor(() -> s.releases.get() == 1, "sound stopped");
        r.wa.close(4);
        r.wa.close();
        r.threads.joinAll();
        // Sample values as text: each little-endian 16-bit sample, and each byte.
        Set<String> samples = new HashSet<>();
        byte[] sb = secretBlock();
        for (int i = 0; i + 1 < SECRET.length() * 2; i += 2) {
            samples.add(String.valueOf((short) ((sb[i] & 0xff) | (sb[i + 1] << 8))));
        }
        for (byte x : SECRET.getBytes(StandardCharsets.UTF_8)) {
            if (x >= 100) {
                samples.add(String.valueOf(x));
            }
        }
        check(r.logText().contains("audio: release failed (IllegalStateException)"), "log: " + r.logText());
        synchronized (r.log) {
            for (String l : r.log) {
                check(!l.contains("zq7"), "log: " + l);
                for (String v : samples) {
                    check(!l.contains(v), "log has sample " + v + ": " + l);
                }
            }
        }
    }

    /**
     * R1(a): with a multi-threaded exec, a sound rule whose pump ends while the mic half is still
     * registering is reported ended once; the open's own audio_state must not say "on" for it.
     */
    static void finish_skips_a_half_that_already_ended() throws Exception {
        FakeBackend b = new FakeBackend();
        CountDownLatch micGo = new CountDownLatch(1);
        b.onSound = s -> s.feed.add(new IOException(SECRET)); // the first read fails
        b.onMic = m -> {
            try {
                micGo.await(WAIT_MS, TimeUnit.MILLISECONDS);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        };
        java.util.concurrent.ExecutorService pool = java.util.concurrent.Executors.newFixedThreadPool(2, t -> {
            Thread th = new Thread(t, "test-exec");
            th.setDaemon(true);
            return th;
        });
        Rig r = new Rig(b, b, pool);
        try {
            r.wa.open(3, PKG, 0, true, true);
            // The sound's end is reported on the second exec thread while the mic still registers.
            waitFor(() -> r.out.to(3).size() == 1, "the sound rule's end");
            isState(r.out.to(3).get(0), "unavailable", "off", "audio stopped (IOException)", null);
            micGo.countDown();
            waitFor(() -> r.out.to(3).size() == 2, "the open's audio_state");
            isState(r.out.to(3).get(1), "unavailable", "on", "audio stopped (IOException)", null);
            eq(1, b.soundOf(UID).releases.get(), "sound released once");
            r.wa.close();
            r.threads.joinAll();
            eq(1, b.soundOf(UID).releases.get(), "sound still released once");
            check(!r.logText().contains("zq7"), "log: " + r.logText());
        } finally {
            micGo.countDown();
            pool.shutdownNow();
        }
    }

    /** R1(b): a mic rule that ends while its app records says recording off before the state. */
    static void mic_rule_end_sends_recording_off() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, false, true);
        r.wa.open(4, PKG, 0, false, true);
        FakeMic m = r.backend.micOf(UID);
        r.backend.watcher.accept(Collections.singleton(UID));
        isRecording(r.out.to(3).get(1), true);
        isRecording(r.out.to(4).get(1), true);
        m.writeThrows = new IOException(SECRET);
        waitFor(() -> r.out.to(3).size() == 4 && r.out.to(4).size() == 4, "the mic rule's end");
        for (int win : new int[] {3, 4}) {
            List<Msg> got = r.out.to(win);
            isRecording(got.get(2), false);
            isState(got.get(3), "off", "unavailable", null, "audio stopped (IOException)");
        }
        eq(1, m.releases.get(), "mic released once");
        eq(1, r.backend.watchCloses.get(), "watch stopped with the last mic rule");
        // A later callback is no edge: no window's mic is on.
        r.backend.watcher.accept(Collections.emptySet());
        eq(4, r.out.to(3).size(), "nothing more to 3");
        r.wa.close();
        r.threads.joinAll();
        check(r.logText().contains("audio: win=3 recording=false"), "log: " + r.logText());
        check(!r.logText().contains("zq7"), "log: " + r.logText());
    }

    /** R1(b): a window whose mic never came on gets no recording off when the rule ends. */
    static void mic_rule_end_without_recording_sends_no_recording() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, false, true);
        FakeMic m = r.backend.micOf(UID);
        m.writeThrows = new IOException("x");
        waitFor(() -> r.out.to(3).size() == 2, "the mic rule's end");
        isState(r.out.to(3).get(1), "off", "unavailable", null, "audio stopped (IOException)");
        r.wa.close();
        r.threads.joinAll();
        for (Msg x : r.out.to(3)) {
            check(!"recording".equals(x.t), "a recording message: " + r.out.to(3));
        }
    }

    /**
     * R1(c): a recording callback that arrives while the open reads recordingNow() is applied after
     * that read, so a stale "recording" from the read never wins.
     */
    static void recording_now_is_read_under_the_edge_lock() throws Exception {
        Rig r = new Rig();
        r.backend.recordingNow.add(UID);
        Thread[] cb = {null};
        r.backend.duringRecordingNow = () -> {
            r.backend.duringRecordingNow = null;
            Thread t = new Thread(() -> r.backend.watcher.accept(Collections.emptySet()), "test-callback");
            t.setDaemon(true);
            cb[0] = t;
            t.start();
            try {
                t.join(300); // without the edge lock it finishes here (no edge yet)
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        };
        r.wa.open(3, PKG, 0, false, true);
        cb[0].join(WAIT_MS);
        check(!cb[0].isAlive(), "the callback finished");
        List<Msg> got = r.out.to(3);
        Msg last = null;
        for (Msg x : got) {
            if ("recording".equals(x.t)) {
                last = x;
            }
        }
        check(last == null || Boolean.FALSE.equals(last.fields().get("on")), "a stale recording on: " + got);
        r.wa.close();
    }

    /**
     * R1(d): window 3 closes while window 4 keeps the uid's rule and a block is in flight to 3: once
     * close(3) returns, no block and no message goes to 3 (the window's closed guard, not the rule's
     * release, keeps it out). The test holds window 3's monitor (reached by reflection) so the sound
     * pump is parked between choosing 3 and sending; close(3) runs re-entrantly under it.
     */
    static void close_window_sends_nothing_after_while_another_keeps_the_rule() throws Exception {
        Rig r = new Rig();
        r.wa.open(3, PKG, 0, true, true);
        r.wa.open(4, PKG, 0, true, true);
        FakeSound s = r.backend.soundOf(UID);
        Thread pump = r.threads.made.get(0); // the sound rule's pump: the first thread made
        java.util.concurrent.atomic.AtomicBoolean closed3 = new java.util.concurrent.atomic.AtomicBoolean();
        java.util.concurrent.atomic.AtomicInteger late = new java.util.concurrent.atomic.AtomicInteger();
        r.out.onSound = w -> {
            if (w == 3 && closed3.get()) {
                late.incrementAndGet();
            }
        };
        java.lang.reflect.Field f = WindowAudio.class.getDeclaredField("windows");
        f.setAccessible(true);
        Object win3 = ((Map<?, ?>) f.get(r.wa)).get(3);
        int sent;
        synchronized (win3) {
            s.feed.add(block(1));
            waitFor(() -> pump.getState() == Thread.State.BLOCKED, "the pump waits to send block 1 to window 3");
            sent = r.out.to(3).size();
            r.wa.close(3); // re-entrant: this thread holds window 3's monitor
            closed3.set(true);
        }
        r.backend.watcher.accept(Collections.singleton(UID));
        r.wa.micIn(3, micBlock(block(99)));
        s.feed.add(block(2));
        waitFor(() -> r.out.soundWins().contains(4) && r.out.to(4).size() >= 2, "window 4 goes on");
        eq(0, late.get(), "blocks to 3 after close(3)");
        eq(0, Collections.frequency(r.out.soundWins(), 3), "blocks to 3");
        eq(sent, r.out.to(3).size(), "messages to 3 after close(3)");
        eq(0, s.releases.get(), "the rule stays for window 4");
        r.wa.close();
        r.threads.joinAll();
    }

    /** R1(e) and D5: the constructor and Out say what exec and Out may and may not do. */
    static void exec_and_out_contracts_are_documented() throws Exception {
        String src = new String(Files.readAllBytes(Paths.get("android/helper/src/dev/lantern/helper", "WindowAudio.java")),
            StandardCharsets.UTF_8).replaceAll("\\s*\\n\\s*\\*\\s*", " ");
        for (String want : new String[] {
            "may wait on the link like video; never called while holding a WindowAudio lock other than edgeLock",
            "must run tasks off the caller's thread, one at a time",
        }) {
            check(src.contains(want), "WindowAudio.java javadoc lacks: " + want);
        }
    }

    static String stripComments(String src) {
        String s = src.replaceAll("(?s)/\\*.*?\\*/", "");
        return s.replaceAll("//[^\n]*", "");
    }

    static String source(String f) throws IOException {
        return stripComments(new String(Files.readAllBytes(Paths.get("android/helper/src/dev/lantern/helper", f)),
            StandardCharsets.UTF_8));
    }

    static void device_audio_never_touches_settings() throws Exception {
        for (String f : new String[] {"DeviceAudio.java", "WindowAudio.java"}) {
            String code = source(f);
            for (String bad : new String[] {"Settings", "settings put", "setMode", "setCommunicationDevice",
                "setStreamVolume", "setSpeakerphoneOn"}) {
                check(!code.contains(bad), f + " contains " + bad);
            }
        }
        check(!stripComments("a /* Settings */ b // setMode\nc").contains("Settings"), "strip works");
    }

    static void device_audio_uses_its_own_looper() throws Exception {
        String code = source("DeviceAudio.java");
        for (String want : new String[] {"new HandlerThread(", "setLooper", "registerAudioRecordingCallback("}) {
            check(code.contains(want), "DeviceAudio.java lacks " + want);
        }
        for (String bad : new String[] {"getMainLooper", "Looper.loop"}) {
            check(!code.contains(bad), "DeviceAudio.java contains " + bad);
        }
    }

    // ---------------------------------------------------------------------------------------------

    static void eq(Object want, Object got, String what) {
        if (want == null ? got != null : !want.equals(got)) {
            String w = String.valueOf(want);
            String g = String.valueOf(got);
            throw new AssertionError(what + ": want " + (w.length() > 300 ? w.substring(0, 300) + "..." : w)
                + ", got " + (g.length() > 300 ? g.substring(0, 300) + "..." : g));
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
            {"open_registers_sound_and_mic_for_the_apps_uid", (Case) WindowAudioTest::open_registers_sound_and_mic_for_the_apps_uid},
            {"unwanted_halves_register_nothing", (Case) WindowAudioTest::unwanted_halves_register_nothing},
            {"refused_rule_reports_the_limit", (Case) WindowAudioTest::refused_rule_reports_the_limit},
            {"uid_read_failure_reports_both_unavailable", (Case) WindowAudioTest::uid_read_failure_reports_both_unavailable},
            {"system_uid_gets_no_rule", (Case) WindowAudioTest::system_uid_gets_no_rule},
            {"throw_reports_the_class_only", (Case) WindowAudioTest::throw_reports_the_class_only},
            {"rules_are_counted_per_uid", (Case) WindowAudioTest::rules_are_counted_per_uid},
            {"sound_goes_to_the_lowest_window_of_the_uid", (Case) WindowAudioTest::sound_goes_to_the_lowest_window_of_the_uid},
            {"silent_blocks_are_not_sent", (Case) WindowAudioTest::silent_blocks_are_not_sent},
            {"read_failure_reports_stopped", (Case) WindowAudioTest::read_failure_reports_stopped},
            {"mic_in_never_blocks_the_caller", (Case) WindowAudioTest::mic_in_never_blocks_the_caller},
            {"mic_is_fed_zeros_when_nothing_arrives", (Case) WindowAudioTest::mic_is_fed_zeros_when_nothing_arrives},
            {"mic_for_a_window_without_a_mic_rule_is_dropped", (Case) WindowAudioTest::mic_for_a_window_without_a_mic_rule_is_dropped},
            {"recording_edges_per_window", (Case) WindowAudioTest::recording_edges_per_window},
            {"recording_now_is_read_after_the_mic_rule", (Case) WindowAudioTest::recording_now_is_read_after_the_mic_rule},
            {"no_watch_makes_the_mic_unavailable", (Case) WindowAudioTest::no_watch_makes_the_mic_unavailable},
            {"close_window_sends_nothing_after", (Case) WindowAudioTest::close_window_sends_nothing_after},
            {"close_all_releases_everything", (Case) WindowAudioTest::close_all_releases_everything},
            {"capped_backend_refuses_past_the_cap", (Case) WindowAudioTest::capped_backend_refuses_past_the_cap},
            {"parse_cap", (Case) WindowAudioTest::parse_cap},
            {"broken_backend_reports_unavailable", (Case) WindowAudioTest::broken_backend_reports_unavailable},
            {"audio_logs_counts_only", (Case) WindowAudioTest::audio_logs_counts_only},
            {"device_audio_never_touches_settings", (Case) WindowAudioTest::device_audio_never_touches_settings},
            {"device_audio_uses_its_own_looper", (Case) WindowAudioTest::device_audio_uses_its_own_looper},
            {"finish_skips_a_half_that_already_ended", (Case) WindowAudioTest::finish_skips_a_half_that_already_ended},
            {"mic_rule_end_sends_recording_off", (Case) WindowAudioTest::mic_rule_end_sends_recording_off},
            {"mic_rule_end_without_recording_sends_no_recording", (Case) WindowAudioTest::mic_rule_end_without_recording_sends_no_recording},
            {"recording_now_is_read_under_the_edge_lock", (Case) WindowAudioTest::recording_now_is_read_under_the_edge_lock},
            {"close_window_sends_nothing_after_while_another_keeps_the_rule", (Case) WindowAudioTest::close_window_sends_nothing_after_while_another_keeps_the_rule},
            {"exec_and_out_contracts_are_documented", (Case) WindowAudioTest::exec_and_out_contracts_are_documented},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   WindowAudioTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL WindowAudioTest." + c[0] + ": " + t);
            }
        }
        System.out.println("WindowAudioTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
