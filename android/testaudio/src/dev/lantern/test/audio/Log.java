package dev.lantern.test.audio;

/**
 * One logcat line per event under the tag {@code LanternTestAudio}: {@code event=<name> tag=<tag>
 * k=v...}. Values are numbers (or a fixed word such as a step name or a class's simple name); no
 * sample, no message text.
 */
final class Log {
    static final String TAG = "LanternTestAudio";

    private Log() {
    }

    static void event(String name, String tag, Object... fields) {
        StringBuilder b = new StringBuilder("event=").append(name).append(" tag=").append(safe(tag));
        for (int i = 0; i + 1 < fields.length; i += 2) {
            b.append(' ').append(fields[i]).append('=').append(fields[i + 1]);
        }
        android.util.Log.i(TAG, b.toString());
    }

    /** The tag comes from an intent extra: keep it one plain word so lines stay parseable. */
    static String safe(String tag) {
        return tag == null ? "" : tag.replaceAll("[^A-Za-z0-9_.-]", "_");
    }
}
