package dev.lantern.helper;

import java.io.IOException;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Consumer;

/**
 * Per-window app audio (design 2026-11-27-lantern-window-audio): an app open in a Lantern window
 * plays through the PC (a "sound" rule: what its uid plays comes to us) and records the PC's
 * microphone (a "mic" rule: what its uid records comes from us). Rules are per app uid and counted
 * per uid, so windows sharing a uid share them; the sound goes to the lowest open window id of the
 * uid. A refused or failing rule never fails an open: the window is told which half is
 * {@code unavailable} and why.
 *
 * <p>Pure Java over a {@link Backend} ({@link DeviceAudio} on the phone), so it is tested on the host
 * JVM. Every public method returns at once: registration and release run on {@code exec}, each rule's
 * pump on its own thread from {@code threads}. {@link #close()} waits at most {@link #CLOSE_MS}.
 * Logs carry counts and states only, never a sample, a level or an exception's message.
 * {@link Out} may wait on the link (see its contract); {@link #close(int)} waits for a send to
 * that window already in flight.
 */
public final class WindowAudio {
    static final String MSG_LIMIT = "the phone's limit of audio rules is reached";
    static final String MSG_NO_UID = "the app's uid could not be read";
    static final String MSG_SYSTEM = "a system app's sound stays on the phone";
    static final String MSG_FAILED = "audio rule failed (%s)";
    static final String MSG_NO_WATCH = "the phone does not say when the app records";
    static final String MSG_STOPPED = "audio stopped (%s)";

    /** Microphone blocks waiting for the app; past this the oldest is dropped. */
    static final int MIC_QUEUE = 10;
    /** Without a PC block for this long the app is fed a block of zeros (Decision 5). */
    static final int MIC_IDLE_MS = 20;
    /** How long a released rule's pump may take to stop before the rule is released anyway. */
    static final int JOIN_MS = 1000;
    /** {@link #close()} returns within this, whatever the rules do. */
    static final int CLOSE_MS = 2000;

    static final String ON = "on";
    static final String OFF = "off";
    static final String UNAVAILABLE = "unavailable";

    /**
     * Where blocks and messages go: the window's stream on the link. It may wait on the link like
     * video; never called while holding a WindowAudio lock other than edgeLock (and the window's
     * own monitor, which makes {@link #close(int)} wait for a send in flight). It must not take a
     * lock that a {@link #close(int)} caller holds.
     */
    public interface Out {
        void sound(int win, long ptsUs, byte[] samples, int len);

        void send(int win, Msg m);
    }

    /** The phone's audio rules. */
    public interface Backend {
        int uid(String pkg, int user) throws Exception;

        SoundRule sound(int uid) throws Refused, Exception;

        MicRule mic(int uid) throws Refused, Exception;

        /** Null: the phone cannot say which uid records. */
        AutoCloseable watch(Consumer<Set<Integer>> recordingUids) throws Exception;

        Set<Integer> recordingNow() throws Exception;
    }

    /** What one uid plays. */
    public interface SoundRule {
        /** Blocks; {@code <= 0} ends the rule. */
        int read(byte[] buf, int off, int len) throws IOException;

        /** Unblocks a waiting {@link #read}. */
        void release();
    }

    /** What one uid records. */
    public interface MicRule {
        /** Blocks at real-time pace. */
        void write(byte[] buf, int off, int len) throws IOException;

        void release();
    }

    /** The phone has no room for another rule (registerAudioPolicy returned -1). */
    public static final class Refused extends Exception {
        public Refused() {
            super("no room for another audio rule");
        }
    }

    /**
     * A test seam (Decision 11): at most {@code maxUids} uids hold rules at once; past that a new
     * uid is {@link Refused} the way the phone refuses, without asking the phone. 0 = no cap.
     */
    public static final class Capped implements Backend {
        static final String CAP_FILE = "/data/local/tmp/lantern-test-audio-cap";

        final Backend inner;
        private final int maxUids;
        /** Live rules per uid. */
        private final Map<Integer, Integer> live = new HashMap<>();

        public Capped(Backend inner, int maxUids) {
            this.inner = inner;
            this.maxUids = maxUids;
        }

        /** {@code "1"}..{@code "5"} (trimmed) is that cap; anything else, null included, is 0 = no cap. */
        static int parseCap(String text) {
            if (text == null) {
                return 0;
            }
            String t = text.trim();
            if (t.length() == 1 && t.charAt(0) >= '1' && t.charAt(0) <= '5') {
                return t.charAt(0) - '0';
            }
            return 0;
        }

        private synchronized void admit(int uid) throws Refused {
            if (maxUids > 0 && !live.containsKey(uid) && live.size() >= maxUids) {
                throw new Refused();
            }
            live.merge(uid, 1, Integer::sum);
        }

        private synchronized void leave(int uid) {
            Integer n = live.get(uid);
            if (n == null) {
                return;
            }
            if (n <= 1) {
                live.remove(uid);
            } else {
                live.put(uid, n - 1);
            }
        }

        @Override
        public int uid(String pkg, int user) throws Exception {
            return inner.uid(pkg, user);
        }

        @Override
        public SoundRule sound(int uid) throws Exception {
            admit(uid);
            SoundRule r;
            try {
                r = inner.sound(uid);
            } catch (Throwable e) {
                leave(uid);
                throw e;
            }
            AtomicBoolean gone = new AtomicBoolean();
            return new SoundRule() {
                @Override
                public int read(byte[] buf, int off, int len) throws IOException {
                    return r.read(buf, off, len);
                }

                @Override
                public void release() {
                    if (!gone.compareAndSet(false, true)) {
                        return;
                    }
                    try {
                        r.release();
                    } finally {
                        leave(uid);
                    }
                }
            };
        }

        @Override
        public MicRule mic(int uid) throws Exception {
            admit(uid);
            MicRule r;
            try {
                r = inner.mic(uid);
            } catch (Throwable e) {
                leave(uid);
                throw e;
            }
            AtomicBoolean gone = new AtomicBoolean();
            return new MicRule() {
                @Override
                public void write(byte[] buf, int off, int len) throws IOException {
                    r.write(buf, off, len);
                }

                @Override
                public void release() {
                    if (!gone.compareAndSet(false, true)) {
                        return;
                    }
                    try {
                        r.release();
                    } finally {
                        leave(uid);
                    }
                }
            };
        }

        @Override
        public AutoCloseable watch(Consumer<Set<Integer>> recordingUids) throws Exception {
            return inner.watch(recordingUids);
        }

        @Override
        public Set<Integer> recordingNow() throws Exception {
            return inner.recordingNow();
        }
    }

    /**
     * The backend when {@link DeviceAudio} could not be built: every method throws an
     * {@link IllegalStateException} named after {@code why}'s class, so every window reports both
     * halves {@code unavailable} "audio rule failed (IllegalStateException)" and the session goes on.
     */
    public static final class Broken implements Backend {
        private final String why;

        public Broken(Throwable why) {
            this.why = why == null ? "unknown" : name(why);
        }

        private IllegalStateException fail() {
            return new IllegalStateException(why);
        }

        @Override
        public int uid(String pkg, int user) {
            throw fail();
        }

        @Override
        public SoundRule sound(int uid) {
            throw fail();
        }

        @Override
        public MicRule mic(int uid) {
            throw fail();
        }

        @Override
        public AutoCloseable watch(Consumer<Set<Integer>> recordingUids) {
            throw fail();
        }

        @Override
        public Set<Integer> recordingNow() {
            throw fail();
        }
    }

    /** One open window. Fields but {@link #closed} are guarded by {@code lock}; {@code closed} by the Win. */
    private static final class Win {
        final int win;
        final String pkg;
        final int user;
        final boolean wantSound;
        final boolean wantMic;
        int uid = -1;
        String sound = OFF;
        String mic = OFF;
        String soundMsg;
        String micMsg;
        boolean soundHeld;
        boolean micHeld;
        boolean recording;
        /** Guarded by this Win: once set, nothing more goes to {@link Out} for this window. */
        boolean closed;

        Win(int win, String pkg, int user, boolean wantSound, boolean wantMic) {
            this.win = win;
            this.pkg = pkg;
            this.user = user;
            this.wantSound = wantSound;
            this.wantMic = wantMic;
        }
    }

    /** One registered rule and its pump. {@code count} is guarded by {@code lock}. */
    private static final class Leg {
        final int uid;
        final SoundRule sound;
        final MicRule mic;
        /** Mic blocks waiting; guarded by itself. */
        final ArrayDeque<AudioBlock> queue = new ArrayDeque<>();
        final AtomicBoolean released = new AtomicBoolean();
        int count;
        volatile Thread pump;
        volatile boolean stop;

        Leg(int uid, SoundRule sound, MicRule mic) {
            this.uid = uid;
            this.sound = sound;
            this.mic = mic;
        }
    }

    /** The rules one uid holds. */
    private static final class Rules {
        Leg sound;
        Leg mic;
    }

    private final Backend backend;
    private final Out out;
    private final ExecutorService exec;
    private final ThreadFactory threads;
    private final Consumer<String> log;

    private final Object lock = new Object();
    /** Open windows by id, ascending: the first of a uid is its lowest. */
    private final TreeMap<Integer, Win> windows = new TreeMap<>();
    private final Map<Integer, Rules> rules = new HashMap<>();
    private AutoCloseable watch;
    private boolean closedAll;
    /** Serialises computing and sending recording edges, so two edges never swap on the wire. */
    private final Object edgeLock = new Object();

    private final AtomicLong droppedMic = new AtomicLong();
    private final AtomicLong noRule = new AtomicLong();

    /**
     * @param exec must run tasks off the caller's thread, one at a time (a single-thread executor):
     *     registration, release and a rule's end are then never reordered; {@link #close(int)} and
     *     {@link #open} hand their work to it and return
     * @param threads makes each rule's pump thread and {@link #close()}'s releaser
     */
    public WindowAudio(Backend backend, Out out, ExecutorService exec, ThreadFactory threads, Consumer<String> log) {
        this.backend = backend;
        this.out = out;
        this.exec = exec;
        this.threads = threads;
        this.log = log;
    }

    // ---------------------------------------------------------------------------------------------
    // The caller's side: every method returns at once.

    public void open(int win, String pkg, int user, boolean sound, boolean mic) {
        Win w = new Win(win, pkg, user, sound, mic);
        Win old;
        synchronized (lock) {
            if (closedAll) {
                return;
            }
            old = windows.put(win, w);
        }
        if (old != null) {
            retire(old);
        }
        submit(() -> register(w));
    }

    public void close(int win) {
        Win w;
        synchronized (lock) {
            w = windows.remove(win);
        }
        if (w != null) {
            retire(w);
        }
    }

    /** A block of the PC's microphone for the window's app; dropped (counted) when its uid has no mic rule. */
    public void micIn(int win, AudioBlock block) {
        Leg l = null;
        synchronized (lock) {
            Win w = windows.get(win);
            Rules r = w == null || w.uid < 0 ? null : rules.get(w.uid);
            if (r != null) {
                l = r.mic;
            }
        }
        if (l == null || l.stop) {
            noRule.incrementAndGet();
            return;
        }
        synchronized (l.queue) {
            if (l.queue.size() >= MIC_QUEUE) {
                l.queue.pollFirst();
                droppedMic.incrementAndGet();
            }
            l.queue.addLast(block);
            l.queue.notifyAll();
        }
    }

    /** Releases every rule and stops the watch; returns within {@link #CLOSE_MS}. */
    public void close() {
        long start = System.nanoTime();
        List<Win> wins;
        List<Leg> legs = new ArrayList<>();
        List<Integer> users = new ArrayList<>();
        AutoCloseable wt;
        synchronized (lock) {
            if (closedAll) {
                return;
            }
            closedAll = true;
            wins = new ArrayList<>(windows.values());
            windows.clear();
            for (Map.Entry<Integer, Rules> e : rules.entrySet()) {
                Rules r = e.getValue();
                if (r.sound != null) {
                    legs.add(r.sound);
                }
                if (r.mic != null) {
                    legs.add(r.mic);
                }
                users.add(e.getKey() / 100000);
            }
            rules.clear();
            wt = watch;
            watch = null;
        }
        for (Win w : wins) {
            synchronized (w) {
                w.closed = true;
            }
        }
        for (Leg l : legs) {
            stop(l);
        }
        long joinEnd = start + JOIN_MS * 1000000L;
        for (Leg l : legs) {
            join(l, joinEnd);
        }
        Thread closer = threads.newThread(() -> {
            for (Leg l : legs) {
                releaseRule(l);
            }
            for (Integer u : users) {
                log.accept("audio: released uid_user=" + u);
            }
            closeWatch(wt);
        });
        closer.start();
        long left = (start + CLOSE_MS * 1000000L - System.nanoTime()) / 1000000L;
        try {
            if (left > 0) {
                closer.join(left);
            }
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        if (closer.isAlive()) {
            log.accept("audio: close left " + legs.size() + " rules releasing");
        }
        log.accept("audio: dropped mic=" + droppedMic.get() + " no_rule=" + noRule.get());
    }

    // ---------------------------------------------------------------------------------------------
    // On exec.

    private void submit(Runnable r) {
        try {
            exec.execute(() -> {
                try {
                    r.run();
                } catch (Throwable t) {
                    log.accept("audio: task failed (" + name(t) + ")");
                }
            });
        } catch (RejectedExecutionException e) {
            log.accept("audio: task refused (" + name(e) + ")");
        }
    }

    /** The window left: nothing more is sent for it; its halves leave their uid's count on exec. */
    private void retire(Win w) {
        synchronized (w) {
            w.closed = true;
        }
        submit(() -> drop(w, true, true));
    }

    private boolean openLocked(Win w) {
        return !closedAll && windows.get(w.win) == w;
    }

    private void register(Win w) {
        int uid;
        try {
            uid = backend.uid(w.pkg, w.user);
            if (uid < 0) {
                throw new IllegalStateException("no uid");
            }
        } catch (Throwable e) {
            String why = broken(backend) ? failed(e) : MSG_NO_UID;
            finish(w, UNAVAILABLE, why, UNAVAILABLE, why);
            return;
        }
        synchronized (lock) {
            w.uid = uid;
        }
        if (uid % 100000 < 10000) {
            finish(w, UNAVAILABLE, MSG_SYSTEM, UNAVAILABLE, MSG_SYSTEM);
            return;
        }
        String[] s = w.wantSound ? take(w, uid, false) : new String[] {OFF, null};
        String[] m = w.wantMic ? take(w, uid, true) : new String[] {OFF, null};
        if (ON.equals(m[0])) {
            String why = ensureWatch();
            if (why != null) {
                drop(w, false, true);
                m = new String[] {UNAVAILABLE, why};
            }
        }
        if (!finish(w, s[0], s[1], m[0], m[1])) {
            return;
        }
        synchronized (lock) {
            if (!ON.equals(w.mic) || !w.micHeld) {
                return;
            }
        }
        // Under edgeLock (R1 c): a callback arriving during the read waits and applies after it,
        // so the read's snapshot never overwrites a newer edge.
        synchronized (edgeLock) {
            Set<Integer> now;
            try {
                now = backend.recordingNow();
            } catch (Throwable e) {
                log.accept("audio: recording read failed (" + name(e) + ")");
                return;
            }
            if (now != null && now.contains(uid)) {
                edges(Collections.singletonList(w), now);
            }
        }
    }

    /** Holds one half for {@code w}: shares the uid's rule or registers one. {state, msg}. */
    private String[] take(Win w, int uid, boolean mic) {
        synchronized (lock) {
            if (!openLocked(w)) {
                return new String[] {OFF, null};
            }
            Rules r = rules.get(uid);
            Leg l = r == null ? null : mic ? r.mic : r.sound;
            if (l != null) {
                hold(w, l, mic);
                return new String[] {ON, null};
            }
        }
        Leg fresh;
        try {
            fresh = mic ? new Leg(uid, null, backend.mic(uid)) : new Leg(uid, backend.sound(uid), null);
        } catch (Refused e) {
            return new String[] {UNAVAILABLE, MSG_LIMIT};
        } catch (Throwable e) {
            return new String[] {UNAVAILABLE, failed(e)};
        }
        boolean keep = false;
        boolean shared = false;
        synchronized (lock) {
            if (openLocked(w)) {
                Rules r = rules.computeIfAbsent(uid, k -> new Rules());
                Leg l = mic ? r.mic : r.sound;
                if (l == null) {
                    if (mic) {
                        r.mic = fresh;
                    } else {
                        r.sound = fresh;
                    }
                    hold(w, fresh, mic);
                    startPump(fresh);
                    keep = true;
                } else {
                    hold(w, l, mic);
                    shared = true;
                }
            }
        }
        if (!keep) {
            releaseRule(fresh);
        }
        return keep || shared ? new String[] {ON, null} : new String[] {OFF, null};
    }

    private void hold(Win w, Leg l, boolean mic) {
        l.count++;
        if (mic) {
            w.micHeld = true;
        } else {
            w.soundHeld = true;
        }
    }

    /** Lets go of {@code w}'s halves; a rule whose count reaches 0 is released. */
    private void drop(Win w, boolean sound, boolean mic) {
        List<Leg> gone = new ArrayList<>();
        boolean uidGone = false;
        int uid;
        synchronized (lock) {
            uid = w.uid;
            Rules r = uid < 0 ? null : rules.get(uid);
            if (r == null) {
                w.soundHeld = false;
                w.micHeld = false;
                return;
            }
            if (sound && w.soundHeld) {
                w.soundHeld = false;
                if (r.sound != null && --r.sound.count <= 0) {
                    gone.add(r.sound);
                    r.sound = null;
                }
            }
            if (mic && w.micHeld) {
                w.micHeld = false;
                if (r.mic != null && --r.mic.count <= 0) {
                    gone.add(r.mic);
                    r.mic = null;
                }
            }
            if (r.sound == null && r.mic == null) {
                rules.remove(uid);
                uidGone = true;
            }
        }
        retireLegs(gone);
        if (uidGone && !gone.isEmpty()) {
            log.accept("audio: released uid_user=" + uid / 100000);
        }
        stopWatchIfNoMic();
    }

    private void retireLegs(List<Leg> legs) {
        for (Leg l : legs) {
            stop(l);
        }
        long end = System.nanoTime() + JOIN_MS * 1000000L;
        for (Leg l : legs) {
            join(l, end);
            releaseRule(l);
        }
    }

    /**
     * A rule's pump saw its rule end: release it and tell every window that held it. A window whose
     * app was recording through the mic rule first gets {@code recording{on:false}} (R1 b).
     */
    private void ruleEnded(Leg l, boolean mic, String why) {
        List<Win> told = new ArrayList<>();
        List<Win> stopped = new ArrayList<>();
        boolean uidGone = false;
        synchronized (lock) {
            Rules r = rules.get(l.uid);
            if (r == null || (mic ? r.mic : r.sound) != l) {
                return;
            }
            if (mic) {
                r.mic = null;
            } else {
                r.sound = null;
            }
            if (r.sound == null && r.mic == null) {
                rules.remove(l.uid);
                uidGone = true;
            }
            String msg = String.format(MSG_STOPPED, why);
            for (Win w : windows.values()) {
                if (w.uid != l.uid || !(mic ? w.micHeld : w.soundHeld)) {
                    continue;
                }
                if (mic) {
                    w.micHeld = false;
                    w.mic = UNAVAILABLE;
                    w.micMsg = msg;
                    if (w.recording) {
                        w.recording = false;
                        stopped.add(w);
                    }
                } else {
                    w.soundHeld = false;
                    w.sound = UNAVAILABLE;
                    w.soundMsg = msg;
                }
                told.add(w);
            }
        }
        retireLegs(Collections.singletonList(l));
        sendRecordingOff(stopped);
        for (Win w : told) {
            sendState(w);
        }
        if (uidGone) {
            log.accept("audio: released uid_user=" + l.uid / 100000);
        }
        stopWatchIfNoMic();
    }

    /**
     * Sets the window's states and sends its one audio_state. False when the window already left.
     * A half taken {@code on} whose rule has already ended meanwhile (its pump failed at once and
     * {@link #ruleEnded} ran on another exec thread) keeps the state that end reported (R1 a).
     */
    private boolean finish(Win w, String sound, String soundMsg, String mic, String micMsg) {
        synchronized (lock) {
            if (!openLocked(w)) {
                return false;
            }
            if (!ON.equals(sound) || w.soundHeld) {
                w.sound = sound;
                w.soundMsg = UNAVAILABLE.equals(sound) ? soundMsg : null;
            }
            if (!ON.equals(mic) || w.micHeld) {
                w.mic = mic;
                w.micMsg = UNAVAILABLE.equals(mic) ? micMsg : null;
            }
        }
        sendState(w);
        return true;
    }

    /** The window's current states, read and sent under its monitor: two senders never swap. */
    private void sendState(Win w) {
        Msg m = Msg.of("audio_state");
        String line;
        boolean sent;
        synchronized (w) {
            synchronized (lock) {
                m.put("sound", w.sound).put("mic", w.mic);
                if (w.soundMsg != null) {
                    m.put("sound_msg", w.soundMsg);
                }
                if (w.micMsg != null) {
                    m.put("mic_msg", w.micMsg);
                }
                line = "audio: win=" + w.win + " uid_user=" + (w.uid < 0 ? "-" : String.valueOf(w.uid / 100000))
                    + " sound=" + w.sound + " mic=" + w.mic;
            }
            sent = send(w, m);
        }
        if (sent) {
            log.accept(line);
        }
    }

    /** {@code recording{on:false}} to each of {@code wins}, in order with the watch's edges. */
    private void sendRecordingOff(List<Win> wins) {
        if (wins.isEmpty()) {
            return;
        }
        synchronized (edgeLock) {
            for (Win w : wins) {
                if (send(w, Msg.of("recording").put("on", false))) {
                    log.accept("audio: win=" + w.win + " recording=false");
                }
            }
        }
    }

    /** To {@link Out} unless the window closed; a throwing Out is logged by class and contained. */
    private boolean send(Win w, Msg m) {
        synchronized (w) {
            if (w.closed) {
                return false;
            }
            try {
                out.send(w.win, m);
                return true;
            } catch (Throwable e) {
                log.accept("audio: send failed (" + name(e) + ")");
                return false;
            }
        }
    }

    // ---------------------------------------------------------------------------------------------
    // The recording watch.

    /** Null when the watch runs; else why the mic half is unavailable. */
    private String ensureWatch() {
        synchronized (lock) {
            if (watch != null) {
                return null;
            }
        }
        AutoCloseable a;
        try {
            a = backend.watch(this::onRecording);
        } catch (Throwable e) {
            return failed(e);
        }
        if (a == null) {
            return MSG_NO_WATCH;
        }
        boolean extra;
        synchronized (lock) {
            extra = watch != null || closedAll;
            if (!extra) {
                watch = a;
            }
        }
        if (extra) {
            closeWatch(a);
        }
        return null;
    }

    private void onRecording(Set<Integer> recording) {
        List<Win> all;
        synchronized (lock) {
            all = new ArrayList<>(windows.values());
        }
        edges(all, recording);
    }

    /** Sends one {@code recording} to each of {@code wins} whose mic is on and whose uid changed state. */
    private void edges(List<Win> wins, Set<Integer> recording) {
        synchronized (edgeLock) {
            List<Win> changed = new ArrayList<>();
            List<Boolean> now = new ArrayList<>();
            synchronized (lock) {
                for (Win w : wins) {
                    if (!openLocked(w) || !ON.equals(w.mic) || w.uid < 0) {
                        continue;
                    }
                    boolean on = recording != null && recording.contains(w.uid);
                    if (on != w.recording) {
                        w.recording = on;
                        changed.add(w);
                        now.add(on);
                    }
                }
            }
            for (int i = 0; i < changed.size(); i++) {
                Win w = changed.get(i);
                if (send(w, Msg.of("recording").put("on", now.get(i)))) {
                    log.accept("audio: win=" + w.win + " recording=" + now.get(i));
                }
            }
        }
    }

    private void stopWatchIfNoMic() {
        AutoCloseable a = null;
        List<Win> stopped = new ArrayList<>();
        synchronized (lock) {
            if (watch == null) {
                return;
            }
            for (Rules r : rules.values()) {
                if (r.mic != null) {
                    return;
                }
            }
            a = watch;
            watch = null;
            for (Win w : windows.values()) {
                if (w.recording) {
                    w.recording = false;
                    stopped.add(w);
                }
            }
        }
        closeWatch(a);
        sendRecordingOff(stopped);
    }

    private void closeWatch(AutoCloseable a) {
        if (a == null) {
            return;
        }
        try {
            a.close();
        } catch (Throwable e) {
            log.accept("audio: watch stop failed (" + name(e) + ")");
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Pumps.

    /** Called under {@code lock}. */
    private void startPump(Leg l) {
        Thread t = threads.newThread(() -> {
            if (l.mic != null) {
                micPump(l);
            } else {
                soundPump(l);
            }
        });
        l.pump = t;
        t.start();
    }

    private void soundPump(Leg l) {
        String why = null;
        try {
            while (!l.stop && why == null) {
                byte[] buf = new byte[AudioBlock.BLOCK_BYTES];
                long pts = System.nanoTime() / 1000L;
                int got = 0;
                while (got < buf.length) {
                    int n = l.sound.read(buf, got, buf.length - got);
                    if (n <= 0) {
                        why = "read " + n;
                        break;
                    }
                    got += n;
                }
                if (why != null || l.stop || AudioBlock.silent(buf, 0, got)) {
                    continue;
                }
                Win target = null;
                synchronized (lock) {
                    for (Win w : windows.values()) {
                        if (w.uid == l.uid && w.soundHeld) {
                            target = w;
                            break;
                        }
                    }
                }
                if (target == null) {
                    continue;
                }
                synchronized (target) {
                    if (target.closed) {
                        continue;
                    }
                    try {
                        out.sound(target.win, pts, buf, got);
                    } catch (Throwable e) {
                        log.accept("audio: sound send failed (" + name(e) + ")");
                    }
                }
            }
        } catch (Throwable e) {
            why = name(e);
        }
        if (!l.stop) {
            String w = why == null ? "end" : why;
            submit(() -> ruleEnded(l, false, w));
        }
    }

    private void micPump(Leg l) {
        byte[] zero = new byte[AudioBlock.BLOCK_BYTES];
        String why = null;
        try {
            while (!l.stop) {
                AudioBlock b;
                synchronized (l.queue) {
                    long end = System.nanoTime() + MIC_IDLE_MS * 1000000L;
                    long left = MIC_IDLE_MS;
                    while (l.queue.isEmpty() && !l.stop && left > 0) {
                        l.queue.wait(left);
                        left = (end - System.nanoTime()) / 1000000L;
                    }
                    b = l.queue.pollFirst();
                }
                if (l.stop) {
                    break;
                }
                byte[] s = b == null ? zero : b.samples;
                l.mic.write(s, 0, s.length);
            }
        } catch (Throwable e) {
            why = name(e);
        }
        if (!l.stop) {
            String w = why == null ? "end" : why;
            submit(() -> ruleEnded(l, true, w));
        }
    }

    private static void stop(Leg l) {
        l.stop = true;
        synchronized (l.queue) {
            l.queue.clear();
            l.queue.notifyAll();
        }
        Thread p = l.pump;
        if (p != null && p != Thread.currentThread()) {
            p.interrupt();
        }
    }

    private static void join(Leg l, long endNanos) {
        Thread p = l.pump;
        if (p == null || p == Thread.currentThread()) {
            return;
        }
        long left = (endNanos - System.nanoTime()) / 1000000L;
        try {
            if (left > 0) {
                p.join(left);
            }
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    /** Once per rule; a throwing release is logged by class and contained. */
    private void releaseRule(Leg l) {
        if (!l.released.compareAndSet(false, true)) {
            return;
        }
        try {
            if (l.sound != null) {
                l.sound.release();
            } else {
                l.mic.release();
            }
        } catch (Throwable e) {
            log.accept("audio: release failed (" + name(e) + ")");
        }
    }

    // ---------------------------------------------------------------------------------------------

    private static boolean broken(Backend b) {
        return b instanceof Broken || (b instanceof Capped && broken(((Capped) b).inner));
    }

    private static String failed(Throwable e) {
        return String.format(MSG_FAILED, name(e));
    }

    /** An exception by its class only: its message may carry anything. */
    static String name(Throwable e) {
        String n = e.getClass().getSimpleName();
        if (n.isEmpty()) {
            n = e.getClass().getName();
            n = n.substring(n.lastIndexOf('.') + 1);
        }
        return n;
    }
}
