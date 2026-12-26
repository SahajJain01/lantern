package dev.lantern.companion;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.util.Log;

/**
 * Shell-only commands (the manifest requires {@code android.permission.DUMP}). The link itself goes
 * through {@link LinkProvider}; this receiver only takes
 * <ul>
 * <li>{@code am broadcast --user 0 -n dev.lantern.companion/.LinkReceiver -a
 * dev.lantern.companion.TEST_ACTIVITY --es enabled true|false}: enable the test-only
 * {@link TestActivity}, or return it to its manifest state (disabled). Android 15 refuses
 * {@code pm enable} of a component from the shell unless the package is testOnly, so device tests
 * ask the companion to toggle its own component.</li>
 * <li>{@code … -a dev.lantern.companion.TEST_NOTIFY --es op post|cancel --es id <1-6 digits>
 * [--es title T --es text X --es marker M]}: post (or cancel) a synthetic notification on channel
 * {@value NotifRules#TEST_CHANNEL}, whose click opens {@link TestActivity} with extra
 * {@code notif=M}. Posting works only while the test screen is enabled; cancel works always
 * (it touches only the companion's own test tag).</li>
 * </ul>
 * Result code 1 = done, 2 = malformed or refused. Never logs a title or text.
 */
public final class LinkReceiver extends BroadcastReceiver {
    static final String ACTION_TEST_ACTIVITY = "dev.lantern.companion.TEST_ACTIVITY";
    static final String ACTION_TEST_NOTIFY = "dev.lantern.companion.TEST_NOTIFY";

    @Override
    public void onReceive(Context context, Intent intent) {
        if (ACTION_TEST_NOTIFY.equals(intent.getAction())) {
            setResultCode(testNotify(context, intent));
            return;
        }
        if (!ACTION_TEST_ACTIVITY.equals(intent.getAction())) {
            return;
        }
        Boolean on = LinkClient.testActivityState(intent.getStringExtra("enabled"));
        if (on == null) {
            Log.w(Link.TAG, "test-activity broadcast without enabled=true|false, ignored");
            setResultCode(2);
            return;
        }
        context.getPackageManager().setComponentEnabledSetting(new ComponentName(context, TestActivity.class),
            on ? PackageManager.COMPONENT_ENABLED_STATE_ENABLED : PackageManager.COMPONENT_ENABLED_STATE_DEFAULT,
            PackageManager.DONT_KILL_APP);
        Log.i(Link.TAG, "test activity " + (on ? "enabled" : "back to disabled"));
        setResultCode(1);
    }

    /** {@code TEST_NOTIFY}: 1 done, 2 refused or malformed (logged, nothing posted). */
    private static int testNotify(Context context, Intent intent) {
        try {
            String op = intent.getStringExtra("op");
            Integer id = NotifRules.testId(intent.getStringExtra("id"));
            if (id == null || !("post".equals(op) || "cancel".equals(op))) {
                Log.w(Link.TAG, "test notification: malformed op or id, ignored");
                return 2;
            }
            // Cancel works with the test screen off (a killed run's leftover can still go);
            // posting needs it on.
            if (!NotifRules.testNotifyAllowed(op, "post".equals(op) && testScreenEnabled(context))) {
                Log.w(Link.TAG, "test notification refused: the test screen is not enabled");
                return 2;
            }
            NotificationManager nm = context.getSystemService(NotificationManager.class);
            if ("cancel".equals(op)) {
                nm.cancel(NotifRules.TEST_CHANNEL, id);
            } else {
                String title = intent.getStringExtra("title");
                String text = intent.getStringExtra("text");
                String marker = intent.getStringExtra("marker");
                if (title == null || text == null || !NotifRules.validMarker(marker)) {
                    Log.w(Link.TAG, "test notification: malformed title, text or marker, ignored");
                    return 2;
                }
                nm.createNotificationChannel(new NotificationChannel(NotifRules.TEST_CHANNEL, "Lantern test",
                    NotificationManager.IMPORTANCE_DEFAULT));
                Intent open = new Intent(context, TestActivity.class).putExtra("notif", marker)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP
                        | Intent.FLAG_ACTIVITY_SINGLE_TOP);
                PendingIntent pi = PendingIntent.getActivity(context, id, open,
                    PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
                Notification n = new Notification.Builder(context, NotifRules.TEST_CHANNEL)
                    .setSmallIcon(android.R.drawable.stat_notify_chat)
                    .setContentTitle(title)
                    .setContentText(text)
                    .setAutoCancel(true)
                    .setContentIntent(pi)
                    .build();
                nm.notify(NotifRules.TEST_CHANNEL, id, n);
            }
            Log.i(Link.TAG, "test notification " + op + " id=" + id);
            return 1;
        } catch (RuntimeException e) {
            Log.w(Link.TAG, "test notification failed: " + e.getClass().getSimpleName());
            return 2;
        }
    }

    /** Whether the test screen ({@link TestActivity}) is enabled right now. False on any error. */
    static boolean testScreenEnabled(Context context) {
        try {
            return context.getPackageManager().getComponentEnabledSetting(
                new ComponentName(context, TestActivity.class)) == PackageManager.COMPONENT_ENABLED_STATE_ENABLED;
        } catch (RuntimeException e) {
            return false;
        }
    }

    /**
     * Returns {@link TestActivity} to its manifest state (disabled) if a device test left it
     * enabled (e.g. the suite was SIGKILLed): it is an exported launcher entry that logs typed
     * text. {@link Link} calls this on every new link; no device test spans a relink. Never throws.
     */
    static void resetTestActivity(Context context) {
        try {
            PackageManager pm = context.getPackageManager();
            ComponentName c = new ComponentName(context, TestActivity.class);
            if (pm.getComponentEnabledSetting(c) != PackageManager.COMPONENT_ENABLED_STATE_DEFAULT) {
                pm.setComponentEnabledSetting(c, PackageManager.COMPONENT_ENABLED_STATE_DEFAULT,
                    PackageManager.DONT_KILL_APP);
                Log.i(Link.TAG, "test activity was left enabled; back to disabled");
            }
        } catch (RuntimeException e) {
            Log.w(Link.TAG, "test activity reset failed: " + e);
        }
    }
}
