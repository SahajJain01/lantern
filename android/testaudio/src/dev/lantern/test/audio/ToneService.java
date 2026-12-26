package dev.lantern.test.audio;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.media.AudioAttributes;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.os.IBinder;
import java.util.Locale;

/**
 * Shell-only (DUMP) foreground service, from spike S10's probe. Extras: {@code play_hz} (0 = no
 * playback), {@code usage} (AudioAttributes usage), {@code rec_src} (-1 = no recording, else a
 * MediaRecorder.AudioSource), {@code find_hz} (the tone to look for), {@code amp} (peak, of 32767),
 * {@code secs}, {@code tag}; {@code cmd=stop} ends a run early (also harmless when none runs). A
 * new start ends the run before it ({@link ToneRuns}). Logs numbers only (level, tone share,
 * routed device type); no sample is stored or sent anywhere.
 */
public class ToneService extends Service {
    static final int RATE = 48000;
    static final String CHANNEL = "tone";

    final ToneRuns runs = new ToneRuns();

    @Override
    public IBinder onBind(Intent i) {
        return null;
    }

    @Override
    public int onStartCommand(Intent i, int flags, int id) {
        final String tag = i == null || i.getStringExtra("tag") == null ? "" : i.getStringExtra("tag");
        try {
            if (i == null || "stop".equals(i.getStringExtra("cmd"))) {
                // start-foreground-service delivered this, also to a service that wasn't running:
                // Android ends an app that doesn't then call startForeground, so go foreground
                // (playback needs no runtime permission) before stopping.
                try {
                    startForeground(10, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
                } catch (RuntimeException e) {
                    // The run still stops below.
                    Log.event("error", tag, "where", "stop", "class", e.getClass().getSimpleName());
                }
                runs.stop();
                end(tag);
                return START_NOT_STICKY;
            }
            final int playHz = i.getIntExtra("play_hz", 0);
            final int usage = i.getIntExtra("usage", AudioAttributes.USAGE_VOICE_COMMUNICATION);
            final int src = i.getIntExtra("rec_src", -1);
            final int findHz = i.getIntExtra("find_hz", 440);
            final int secs = i.getIntExtra("secs", 10);
            final int amp = i.getIntExtra("amp", 1600);
            int types = (src >= 0 ? ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE : 0)
                | (playHz > 0 ? ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK : 0);
            startForeground(10, notification(), types);
            // The run before this one (if any) stops its threads; its timer ends nothing.
            final ToneRuns.Run mine = runs.start();
            Log.event("fgs_started", tag, "types", types, "uid", android.os.Process.myUid());
            if (playHz > 0) {
                new Thread(() -> play(tag, mine, playHz, usage, secs, amp), "tone-play").start();
            }
            if (src >= 0) {
                new Thread(() -> rec(tag, mine, src, findHz, secs), "tone-rec").start();
            }
            new Thread(() -> {
                try {
                    Thread.sleep(secs * 1000L + 1500);
                } catch (InterruptedException e) {
                    return;
                }
                if (runs.finish(mine)) {
                    end(tag);
                }
            }, "tone-end").start();
        } catch (Throwable e) {
            Log.event("error", tag, "where", "start", "class", e.getClass().getSimpleName());
            stopSelf();
        }
        return START_NOT_STICKY;
    }

    Notification notification() {
        NotificationManager nm = getSystemService(NotificationManager.class);
        nm.createNotificationChannel(
            new NotificationChannel(CHANNEL, "Lantern audio test", NotificationManager.IMPORTANCE_MIN));
        return new Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_btn_speak_now).setContentTitle("Lantern audio test").build();
    }

    void end(String tag) {
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
        Log.event("done", tag);
    }

    static int devType(AudioDeviceInfo d) {
        return d == null ? -1 : d.getType();
    }

    void play(String tag, ToneRuns.Run run, int hz, int usage, int secs, int amp) {
        AudioTrack t = null;
        try {
            AudioAttributes aa = new AudioAttributes.Builder().setUsage(usage)
                .setContentType(usage == AudioAttributes.USAGE_MEDIA
                    ? AudioAttributes.CONTENT_TYPE_MUSIC : AudioAttributes.CONTENT_TYPE_SPEECH)
                .build();
            AudioFormat f = new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build();
            int min = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT);
            t = new AudioTrack.Builder().setAudioAttributes(aa).setAudioFormat(f)
                .setBufferSizeInBytes(Math.max(min, RATE / 5 * 2)).setTransferMode(AudioTrack.MODE_STREAM).build();
            t.play();
            int block = RATE / 10;
            long n = 0;
            for (int b = 0; b < secs * 10 && !run.stopped(); b++, n += block) {
                // Quiet on purpose (default about -26 dBFS): if a rule fails, the tone reaches a real output.
                short[] buf = ToneMath.tone(hz, amp, n, block, RATE);
                t.write(buf, 0, buf.length);
                if (b % 10 == 0) {
                    Log.event("play", tag, "sec", b / 10, "dev", devType(t.getRoutedDevice()));
                }
            }
        } catch (Throwable e) {
            Log.event("error", tag, "where", "play", "class", e.getClass().getSimpleName());
        } finally {
            if (t != null) {
                try {
                    t.stop();
                } catch (Exception e) {
                    // already stopped
                }
                t.release();
            }
        }
    }

    void rec(String tag, ToneRuns.Run run, int src, int hz, int secs) {
        AudioRecord r = null;
        try {
            int min = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
            r = new AudioRecord.Builder().setAudioSource(src)
                .setAudioFormat(new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_IN_MONO).build())
                .setBufferSizeInBytes(Math.max(min, RATE / 5 * 2)).build();
            r.startRecording();
            short[] buf = new short[RATE];
            for (int sec = 0; sec < secs && !run.stopped(); sec++) {
                int got = 0;
                while (got < buf.length && !run.stopped()) {
                    int k = r.read(buf, got, buf.length - got);
                    if (k <= 0) {
                        Log.event("error", tag, "where", "read", "class", "ReadError", "code", k);
                        break;
                    }
                    got += k;
                }
                double energy = 0;
                for (int k = 0; k < got; k++) {
                    energy += (double) buf[k] * buf[k];
                }
                Log.event("rec", tag, "sec", sec, "rms", (int) Math.sqrt(energy / Math.max(got, 1)),
                    "share", String.format(Locale.ROOT, "%.3f", ToneMath.share(buf, got, RATE, hz)),
                    "dev", devType(r.getRoutedDevice()));
            }
        } catch (Throwable e) {
            Log.event("error", tag, "where", "rec", "class", e.getClass().getSimpleName());
        } finally {
            if (r != null) {
                try {
                    r.stop();
                } catch (Exception e) {
                    // already stopped
                }
                r.release();
            }
        }
    }
}
