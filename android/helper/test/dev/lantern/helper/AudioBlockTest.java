package dev.lantern.helper;

import java.io.IOException;
import java.util.Arrays;

/** Host-JVM tests for {@link AudioBlock}: the audio frame's payload (pts, format, whole stereo frames). */
public final class AudioBlockTest {

    static byte[] payload(long pts, int format, int sampleBytes) {
        byte[] p = new byte[AudioBlock.HEADER + sampleBytes];
        for (int i = 0; i < 8; i++) {
            p[i] = (byte) (pts >>> (56 - 8 * i));
        }
        p[8] = (byte) format;
        for (int i = 0; i < sampleBytes; i++) {
            p[AudioBlock.HEADER + i] = (byte) (0x5a + i);
        }
        return p;
    }

    static IOException rejects(byte[] p) {
        try {
            AudioBlock.decode(p);
        } catch (IOException e) {
            return e;
        }
        throw new AssertionError("decoded " + p.length + " bytes");
    }

    static void encode_decode_roundtrip() throws Exception {
        byte[] samples = {1, 0, 2, 0, -1, -1, 0, -128};
        byte[] wire = AudioBlock.encode(1000000L, samples, 0, samples.length);
        eq(17, wire.length, "encoded length");
        AudioBlock b = AudioBlock.decode(wire);
        eq(1000000L, b.ptsUs, "pts");
        eq(AudioBlock.FORMAT, b.format, "format");
        check(Arrays.equals(samples, b.samples), "samples " + Arrays.toString(b.samples));
        // Big-endian pts, as every integer on the link.
        eq((byte) 0x0f, wire[5], "pts byte 5");
        eq((byte) 0x42, wire[6], "pts byte 6");
        eq((byte) 0x40, wire[7], "pts byte 7");
        eq((byte) 1, wire[8], "format byte");
        // An offset into a bigger buffer.
        byte[] big = new byte[20];
        System.arraycopy(samples, 0, big, 4, 8);
        check(Arrays.equals(wire, AudioBlock.encode(1000000L, big, 4, 8)), "offset encode");
    }

    static void decode_rejects_bad_format() {
        IOException e = rejects(payload(5, 2, 8));
        check(e.getMessage().contains("2"), "names the format: " + e.getMessage());
        for (int i = 0; i < 8; i++) {
            check(!e.getMessage().contains(String.valueOf(0x5a + i)), "no sample byte: " + e.getMessage());
        }
    }

    static void decode_rejects_partial_frames() {
        IOException e = rejects(payload(5, 1, 6));
        check(e.getMessage().contains("6"), "names the size: " + e.getMessage());
    }

    static void decode_rejects_empty() {
        rejects(payload(5, 1, 0));
    }

    static void decode_rejects_oversize() {
        IOException e = rejects(payload(5, 1, 9604));
        check(e.getMessage().contains("9604"), "names the size: " + e.getMessage());
    }

    static void decode_rejects_short_header() {
        rejects(new byte[8]);
    }

    static void silent_detects_all_zero() {
        byte[] b = new byte[1920];
        check(AudioBlock.silent(b, 0, b.length), "zeros are silent");
        b[1000] = 1;
        check(!AudioBlock.silent(b, 0, b.length), "a 1 is not silent");
        check(AudioBlock.silent(b, 0, 1000), "the range before the 1 is silent");
    }

    // ---------------------------------------------------------------------------------------------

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
            {"encode_decode_roundtrip", (Case) AudioBlockTest::encode_decode_roundtrip},
            {"decode_rejects_bad_format", (Case) AudioBlockTest::decode_rejects_bad_format},
            {"decode_rejects_partial_frames", (Case) AudioBlockTest::decode_rejects_partial_frames},
            {"decode_rejects_empty", (Case) AudioBlockTest::decode_rejects_empty},
            {"decode_rejects_oversize", (Case) AudioBlockTest::decode_rejects_oversize},
            {"decode_rejects_short_header", (Case) AudioBlockTest::decode_rejects_short_header},
            {"silent_detects_all_zero", (Case) AudioBlockTest::silent_detects_all_zero},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   AudioBlockTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL AudioBlockTest." + c[0] + ": " + t);
            }
        }
        System.out.println("AudioBlockTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
