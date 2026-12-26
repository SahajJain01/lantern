package dev.lantern.helper;

import android.content.Context;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioRecordingConfiguration;
import android.media.AudioTrack;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;

import com.genymobile.scrcpy.FakeContext;

import java.io.IOException;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Consumer;

/**
 * {@link WindowAudio.Backend} on the phone (spike S10, docs/spikes/RESULTS.md): one per-uid audio
 * policy per rule, registered from the shell uid. Sound = a LOOP_BACK players mix plus
 * {@code createAudioRecordSink}; microphone = the same with {@code MIX_ROLE_INJECTOR} plus
 * {@code createAudioTrackSource}. The hidden {@code android.media.audiopolicy} classes are reached by
 * reflection only. Every policy and the recording callback run on this class's own
 * {@code lantern-audio-events} looper thread (the helper's main looper never runs). Nothing here
 * writes a phone setting; the rules die with the helper's process. Never load from host tests.
 */
final class DeviceAudio implements WindowAudio.Backend {
    /** AudioMixingRule.RULE_MATCH_UID. */
    static final int RULE_MATCH_UID = 4;
    /** AudioMixingRule.MIX_ROLE_INJECTOR. */
    static final int MIX_ROLE_INJECTOR = 1;
    /** AudioMix.ROUTE_FLAG_LOOP_BACK. */
    static final int ROUTE_FLAG_LOOP_BACK = 2;
    static final int RATE = 48000;
    /** registerAudioPolicy's answer when the phone has no room for another mix. */
    static final int NO_ROOM = -1;

    private final Consumer<String> log;
    private final Context ctx;
    private final AudioManager am;
    private final Object pm;
    private final HandlerThread events;
    private final AtomicBoolean looperMissingLogged = new AtomicBoolean();
    private final AtomicLong unreadable = new AtomicLong();

    private final Class<?> mixC;
    private final Class<?> polC;

    /** One registered policy and its mix. */
    private static final class Policy {
        final Object policy;
        final Object mix;

        Policy(Object policy, Object mix) {
            this.policy = policy;
            this.mix = mix;
        }
    }

    DeviceAudio(Consumer<String> log) {
        this.log = log;
        try {
            ctx = FakeContext.get();
            am = (AudioManager) ctx.getSystemService(Context.AUDIO_SERVICE);
            if (am == null) {
                throw new IllegalStateException("no audio service");
            }
            pm = Class.forName("android.app.ActivityThread").getMethod("getPackageManager").invoke(null);
            mixC = Class.forName("android.media.audiopolicy.AudioMix");
            polC = Class.forName("android.media.audiopolicy.AudioPolicy");
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException("audio classes", e);
        }
        events = new HandlerThread("lantern-audio-events");
        events.start();
    }

    /** Quits the events thread. */
    void close() {
        events.quitSafely();
        long n = unreadable.get();
        if (n > 0) {
            log.accept("audio: recording configs without a readable uid=" + n);
        }
    }

    @Override
    public int uid(String pkg, int user) {
        // IPackageManager.getPackageUid(packageName, long flags, userId): the work profile too (S10).
        Object r = DeviceUsers.call(pm, "getPackageUid", pkg, 0L, user);
        if (!(r instanceof Integer)) {
            throw new IllegalStateException("getPackageUid answered " + (r == null ? "null" : r.getClass().getSimpleName()));
        }
        return (Integer) r;
    }

    @Override
    public WindowAudio.SoundRule sound(int uid) throws Exception {
        Policy p = register(uid, false);
        AudioRecord rec = null;
        try {
            rec = (AudioRecord) invoke(polC.getMethod("createAudioRecordSink", mixC), p.policy, p.mix);
            rec.startRecording();
        } catch (Throwable e) {
            if (rec != null) {
                quietly(rec::release);
            }
            unregister(p);
            throw e;
        }
        AudioRecord r = rec;
        AtomicBoolean gone = new AtomicBoolean();
        return new WindowAudio.SoundRule() {
            @Override
            public int read(byte[] buf, int off, int len) {
                return r.read(buf, off, len);
            }

            @Override
            public void release() {
                if (!gone.compareAndSet(false, true)) {
                    return;
                }
                quietly(r::stop);
                quietly(r::release);
                unregister(p);
            }
        };
    }

    @Override
    public WindowAudio.MicRule mic(int uid) throws Exception {
        Policy p = register(uid, true);
        AudioTrack track = null;
        try {
            track = (AudioTrack) invoke(polC.getMethod("createAudioTrackSource", mixC), p.policy, p.mix);
            track.play();
        } catch (Throwable e) {
            if (track != null) {
                quietly(track::release);
            }
            unregister(p);
            throw e;
        }
        AudioTrack t = track;
        AtomicBoolean gone = new AtomicBoolean();
        return new WindowAudio.MicRule() {
            @Override
            public void write(byte[] buf, int off, int len) throws IOException {
                int done = 0;
                while (done < len) {
                    int n = t.write(buf, off + done, len - done);
                    if (n <= 0) {
                        throw new IOException("track write " + n);
                    }
                    done += n;
                }
            }

            @Override
            public void release() {
                if (!gone.compareAndSet(false, true)) {
                    return;
                }
                quietly(t::stop);
                quietly(t::release);
                unregister(p);
            }
        };
    }

    @Override
    public AutoCloseable watch(Consumer<Set<Integer>> recordingUids) {
        Method getUid = clientUid();
        if (getUid == null) {
            return null;
        }
        AudioManager.AudioRecordingCallback cb = new AudioManager.AudioRecordingCallback() {
            @Override
            public void onRecordingConfigChanged(List<AudioRecordingConfiguration> configs) {
                try {
                    recordingUids.accept(uids(configs, getUid));
                } catch (Throwable e) {
                    log.accept("audio: recording callback failed (" + WindowAudio.name(e) + ")");
                }
            }
        };
        am.registerAudioRecordingCallback(cb, new Handler(events.getLooper()));
        return () -> am.unregisterAudioRecordingCallback(cb);
    }

    @Override
    public Set<Integer> recordingNow() {
        Method getUid = clientUid();
        if (getUid == null) {
            throw new IllegalStateException("no getClientUid");
        }
        return uids(am.getActiveRecordingConfigurations(), getUid);
    }

    // ---------------------------------------------------------------------------------------------

    /** The hidden AudioRecordingConfiguration.getClientUid, or null when this phone lacks it. */
    private static Method clientUid() {
        try {
            return AudioRecordingConfiguration.class.getMethod("getClientUid");
        } catch (NoSuchMethodException e) {
            return null;
        }
    }

    /** The recording uids; a configuration whose uid cannot be read is skipped and counted. */
    private Set<Integer> uids(List<AudioRecordingConfiguration> configs, Method getUid) {
        Set<Integer> out = new HashSet<>();
        if (configs == null) {
            return out;
        }
        for (AudioRecordingConfiguration c : configs) {
            try {
                out.add((Integer) getUid.invoke(c));
            } catch (Throwable e) {
                unreadable.incrementAndGet();
            }
        }
        return out;
    }

    /** As the spike's AudioMix.mix: a per-uid LOOP_BACK mix, PCM 16 bit, 48 kHz, stereo. */
    private Object mix(int uid, boolean injector) throws Exception {
        Class<?> rbC = Class.forName("android.media.audiopolicy.AudioMixingRule$Builder");
        Object rb = rbC.getConstructor().newInstance();
        if (injector) {
            // Before addMixRule (S10).
            invoke(rbC.getMethod("setTargetMixRole", int.class), rb, MIX_ROLE_INJECTOR);
        }
        invoke(rbC.getMethod("addMixRule", int.class, Object.class), rb, RULE_MATCH_UID, Integer.valueOf(uid));
        Object rule = invoke(rbC.getMethod("build"), rb);
        Class<?> mbC = Class.forName("android.media.audiopolicy.AudioMix$Builder");
        Object mb = mbC.getConstructor(Class.forName("android.media.audiopolicy.AudioMixingRule")).newInstance(rule);
        AudioFormat f = new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build();
        invoke(mbC.getMethod("setFormat", AudioFormat.class), mb, f);
        invoke(mbC.getMethod("setRouteFlags", int.class), mb, ROUTE_FLAG_LOOP_BACK);
        return invoke(mbC.getMethod("build"), mb);
    }

    /** As the spike's AudioMix.register, with the policy on our own looper. -1 is {@link WindowAudio.Refused}. */
    private Policy register(int uid, boolean injector) throws Exception {
        Object mix = mix(uid, injector);
        Class<?> pbC = Class.forName("android.media.audiopolicy.AudioPolicy$Builder");
        Object pb = pbC.getConstructor(Context.class).newInstance(ctx);
        invoke(pbC.getMethod("addMix", mixC), pb, mix);
        Method setLooper = null;
        try {
            setLooper = pbC.getMethod("setLooper", Looper.class);
        } catch (NoSuchMethodException e) {
            if (looperMissingLogged.compareAndSet(false, true)) {
                log.accept("audio: AudioPolicy.Builder has no setLooper");
            }
        }
        if (setLooper != null) {
            invoke(setLooper, pb, events.getLooper());
        }
        Object policy = invoke(pbC.getMethod("build"), pb);
        int r = (Integer) invoke(AudioManager.class.getMethod("registerAudioPolicy", polC), am, policy);
        if (r == NO_ROOM) {
            throw new WindowAudio.Refused();
        }
        if (r != 0) {
            throw new IllegalStateException("registerAudioPolicy returned " + r);
        }
        return new Policy(policy, mix);
    }

    private void unregister(Policy p) {
        try {
            invoke(AudioManager.class.getMethod("unregisterAudioPolicy", polC), am, p.policy);
        } catch (Throwable e) {
            log.accept("audio: unregister failed (" + WindowAudio.name(e) + ")");
        }
    }

    /** {@code m.invoke}, with the target's own exception thrown instead of the reflection wrapper. */
    private static Object invoke(Method m, Object target, Object... args) throws Exception {
        try {
            return m.invoke(target, args);
        } catch (InvocationTargetException e) {
            Throwable c = e.getCause();
            if (c instanceof Exception) {
                throw (Exception) c;
            }
            if (c instanceof Error) {
                throw (Error) c;
            }
            throw e;
        }
    }

    private interface Step {
        void run() throws Exception;
    }

    private void quietly(Step s) {
        try {
            s.run();
        } catch (Throwable e) {
            log.accept("audio: release step failed (" + WindowAudio.name(e) + ")");
        }
    }
}
