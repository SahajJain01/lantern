package dev.lantern.helper;

import android.app.ActivityOptions;
import android.content.ComponentName;
import android.content.Intent;
import android.os.Bundle;

import com.genymobile.scrcpy.FakeContext;

import java.lang.reflect.Method;

/**
 * Device only: starts the companion's click trampoline ({@code dev.lantern.companion/.NotifOpen},
 * spike S8 5b) on a Lantern window's display, as the shell user. Everything it starts comes from
 * {@link NotifRelay#trampoline}: a fixed component and flags, the window's display and the opaque
 * key (already checked) as the only extra. Nothing from the host picks a component, package or
 * intent. Reflected like {@code AppDisplay.launch}'s DIRECT route.
 */
final class DeviceTrampoline {
    /** The Android user the trampoline runs as: the companion lives in user 0. */
    static final int USER = 0;

    private DeviceTrampoline() {
    }

    /**
     * {@code IActivityManager.startActivityAsUser} as user 0, with {@code setLaunchDisplayId} and
     * {@code setShareIdentityEnabled(true)} (so the trampoline's {@code getLaunchedFromUid()} reads
     * the shell uid 2000). Logs {@code notif: trampoline display=<d> result=<r>}, never the key.
     * Throws if the call fails or the result is negative.
     */
    static void start(NotifRelay.Trampoline t) throws Exception {
        Intent intent = new Intent().setComponent(new ComponentName(t.pkg, t.cls)).putExtra(t.extra, t.key)
            .setFlags(t.flags);
        Bundle options = ActivityOptions.makeBasic().setLaunchDisplayId(t.display).setShareIdentityEnabled(true)
            .toBundle();
        Object am = Class.forName("android.app.ActivityManager").getMethod("getService").invoke(null);
        Method start = am.getClass().getMethod("startActivityAsUser",
            Class.forName("android.app.IApplicationThread"), String.class, Intent.class, String.class,
            android.os.IBinder.class, String.class, int.class, int.class,
            Class.forName("android.app.ProfilerInfo"), Bundle.class, int.class);
        int result;
        try {
            result = (int) start.invoke(am, null, FakeContext.PACKAGE_NAME, intent, null, null, null, 0, 0,
                null, options, USER);
        } catch (java.lang.reflect.InvocationTargetException e) {
            // Rethrow the cause: the caller logs its class only (a message could quote the intent).
            Throwable c = e.getCause();
            if (c instanceof Exception) {
                throw (Exception) c;
            }
            throw e;
        }
        Droid.log("notif: trampoline display=" + t.display + " result=" + result);
        if (result < 0) {
            throw new IllegalStateException("trampoline start result " + result);
        }
    }
}
