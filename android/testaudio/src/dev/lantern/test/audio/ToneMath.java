package dev.lantern.test.audio;

/** The tone app's arithmetic, pure (no Android class), so the host JVM tests it. */
final class ToneMath {
    private ToneMath() {
    }

    /**
     * Goertzel at {@code hz} over the first {@code n} samples: the tone's share of the block's
     * energy (1.0 = a pure tone at {@code hz}, 0 for silence or no samples). As spike S10's probe.
     */
    static double share(short[] mono, int n, int rate, int hz) {
        double w = 2 * Math.PI * hz / rate;
        double c = 2 * Math.cos(w);
        double s1 = 0;
        double s2 = 0;
        double energy = 0;
        for (int k = 0; k < n; k++) {
            double x = mono[k];
            double s0 = x + c * s1 - s2;
            s2 = s1;
            s1 = s0;
            energy += x * x;
        }
        double power = s1 * s1 + s2 * s2 - c * s1 * s2;
        return energy > 0 ? 2 * power / (n * energy) : 0;
    }

    /**
     * {@code n} samples of a sine at {@code hz} with peak {@code amp} (of 32767), starting at sample
     * {@code startSample} of the stream, so consecutive blocks join without a click.
     */
    static short[] tone(int hz, int amp, long startSample, int n, int rate) {
        short[] out = new short[n];
        for (int k = 0; k < n; k++) {
            out[k] = (short) Math.round(Math.sin(2 * Math.PI * hz * ((startSample + k) % rate) / rate) * amp);
        }
        return out;
    }
}
