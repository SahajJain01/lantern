package dev.lantern.helper;

import java.io.IOException;

/**
 * One audio frame's payload (frame kind 4, docs/protocol.md): {@code u64 pts_us} (big-endian, the
 * sender's monotonic clock at the block's first sample, for counters only), {@code u8 format}
 * ({@link #FORMAT} = s16le, 48 kHz, stereo), then whole stereo frames (4..{@link #MAX_SAMPLES} bytes).
 * Pure Java. Errors name sizes and the format number only, never a sample.
 */
public final class AudioBlock {
    /** s16le, 48000 Hz, stereo. */
    static final int FORMAT = 1;
    /** pts (8) + format (1). */
    static final int HEADER = 9;
    /** 10 ms of 48 kHz stereo s16le. */
    static final int BLOCK_BYTES = 1920;
    /** 50 ms: the most one frame may carry. */
    static final int MAX_SAMPLES = 9600;
    /** One stereo s16le frame. */
    static final int FRAME = 4;

    final long ptsUs;
    final int format;
    final byte[] samples;

    AudioBlock(long ptsUs, int format, byte[] samples) {
        this.ptsUs = ptsUs;
        this.format = format;
        this.samples = samples;
    }

    static byte[] encode(long ptsUs, byte[] samples, int off, int len) {
        if (len <= 0 || len > MAX_SAMPLES || len % FRAME != 0) {
            throw new IllegalArgumentException("audio block of " + len + " bytes");
        }
        byte[] out = new byte[HEADER + len];
        for (int i = 0; i < 8; i++) {
            out[i] = (byte) (ptsUs >>> (56 - 8 * i));
        }
        out[8] = (byte) FORMAT;
        System.arraycopy(samples, off, out, HEADER, len);
        return out;
    }

    static AudioBlock decode(byte[] payload) throws IOException {
        if (payload.length < HEADER) {
            throw new IOException("audio frame of " + payload.length + " bytes is shorter than its header");
        }
        int format = payload[8] & 0xff;
        if (format != FORMAT) {
            throw new IOException("audio format " + format + " is not " + FORMAT);
        }
        int len = payload.length - HEADER;
        if (len == 0) {
            throw new IOException("audio frame without samples");
        }
        if (len > MAX_SAMPLES) {
            throw new IOException("audio frame of " + len + " sample bytes is over " + MAX_SAMPLES);
        }
        if (len % FRAME != 0) {
            throw new IOException("audio frame of " + len + " sample bytes is not whole stereo frames");
        }
        long pts = 0;
        for (int i = 0; i < 8; i++) {
            pts = (pts << 8) | (payload[i] & 0xff);
        }
        byte[] s = new byte[len];
        System.arraycopy(payload, HEADER, s, 0, len);
        return new AudioBlock(pts, format, s);
    }

    /** Every byte of {@code b[off, off+len)} is zero. */
    static boolean silent(byte[] b, int off, int len) {
        for (int i = off; i < off + len; i++) {
            if (b[i] != 0) {
                return false;
            }
        }
        return true;
    }
}
