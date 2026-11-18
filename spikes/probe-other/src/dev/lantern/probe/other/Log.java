package dev.lantern.probe.other;
import org.json.JSONObject;
final class Log {
    static void event(String name, Object... fields) {
        StringBuilder b = new StringBuilder("event=").append(name).append(" app=other");
        b.append(" elapsed_ms=").append(android.os.SystemClock.elapsedRealtime());
        for(int i=0;i<fields.length;i+=2) {
            Object v=fields[i+1];
            b.append(' ').append(fields[i]).append('=').append(v instanceof Number || v instanceof Boolean ? v.toString() : JSONObject.quote(String.valueOf(v)));
        }
        android.util.Log.i("LanternProbe", b.toString());
    }
}
