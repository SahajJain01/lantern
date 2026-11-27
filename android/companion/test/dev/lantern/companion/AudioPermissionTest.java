package dev.lantern.companion;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;

/**
 * Window audio is the helper's work (shell uid); the companion never asks for an audio
 * permission. Reads the companion's manifest (comments stripped, so a comment naming a permission
 * neither passes nor fails the check).
 */
public final class AudioPermissionTest {
    static final String MANIFEST = "android/companion/AndroidManifest.xml";
    static final String[] FORBIDDEN = {
        "RECORD_AUDIO", "CAPTURE_AUDIO_OUTPUT", "MODIFY_AUDIO_ROUTING", "FOREGROUND_SERVICE_MICROPHONE",
    };

    static void companion_never_asks_for_audio() throws Exception {
        String xml = new String(Files.readAllBytes(Paths.get(MANIFEST)), StandardCharsets.UTF_8)
            .replaceAll("(?s)<!--.*?-->", "");
        // The right file: the companion's package and its one known permission are there.
        check(xml.contains("package=\"dev.lantern.companion\""), "the companion's manifest");
        check(xml.contains("android.permission.POST_NOTIFICATIONS"), "its one permission is seen");
        for (String p : FORBIDDEN) {
            check(!xml.contains(p), "the companion asks for " + p);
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
            {"companion_never_asks_for_audio", (Case) AudioPermissionTest::companion_never_asks_for_audio},
        };
        int failed = 0;
        for (Object[] c : cases) {
            try {
                ((Case) c[1]).run();
                System.out.println("ok   AudioPermissionTest." + c[0]);
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL AudioPermissionTest." + c[0] + ": " + t);
            }
        }
        System.out.println("AudioPermissionTest: " + (cases.length - failed) + " passed, " + failed + " failed");
        if (failed != 0) {
            System.exit(1);
        }
    }
}
