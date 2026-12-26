package dev.lantern.companion;

import android.app.Activity;
import android.app.ActivityOptions;
import android.app.PendingIntent;
import android.os.Bundle;
import android.service.notification.StatusBarNotification;
import android.util.Log;

import dev.lantern.helper.Proto;

/**
 * The click trampoline (spike S8, 5b/5e). The helper {@code am start}s it on a Lantern window's
 * display with the opaque {@code key} as its only extra; it sends that notification's own
 * {@code contentIntent} onto the same display, cancels the phone notification and finishes.
 *
 * <p>Shell-only: the manifest requires {@code android.permission.DUMP}, and {@link #onCreate}
 * checks the launching uid too. It takes nothing from its caller but the key: the intent, package
 * and component all come from the notification. It runs only while a synced link exists, and
 * never on the phone's own screen ({@link NotifRules#openOnDisplay}).
 * {@code Theme.NoDisplay}, no history, no recents entry, its own empty task affinity.
 */
public final class NotifOpen extends Activity {
    static final String TAG = Link.TAG;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        try {
            open();
        } catch (RuntimeException e) {
            Log.w(TAG, "notif_open failed: " + e.getClass().getSimpleName());
        } finally {
            finish();
        }
    }

    private void open() {
        int uid = getLaunchedFromUid();
        if (!LinkClient.callerAllowed(uid)) {
            Log.w(TAG, "notif_open refused: caller uid " + uid);
            return;
        }
        int display = getDisplay().getDisplayId();
        if (!NotifRules.openOnDisplay(display)) {
            // Never onto the phone's own screen: nothing is fired and nothing cancelled.
            Log.w(TAG, "notif_open refused: display " + display);
            return;
        }
        if (!Notifs.GATE.allowed()) {
            Log.w(TAG, "notif_open refused: no synced link");
            return;
        }
        String key = getIntent().getStringExtra("key");
        StatusBarNotification sbn = Proto.validNotifKey(key) ? Notifs.openable(key) : null;
        if (sbn == null) {
            Log.w(TAG, "notif_open: unknown key");
            return;
        }
        PendingIntent pi = sbn.getNotification().contentIntent;
        if (pi == null) {
            Log.i(TAG, "notif_open: no content intent, display=" + display);
        } else {
            ActivityOptions o = ActivityOptions.makeBasic().setLaunchDisplayId(display)
                .setPendingIntentBackgroundActivityStartMode(ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED);
            try {
                pi.send(this, 0, null, null, null, null, o.toBundle());
                Log.i(TAG, "notif_open: sent on display " + display);
            } catch (PendingIntent.CanceledException e) {
                Log.w(TAG, "notif_open: " + e.getClass().getSimpleName());
            }
        }
        Notifs.cancel(key);
    }
}
