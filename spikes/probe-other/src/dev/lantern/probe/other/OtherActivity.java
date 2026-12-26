package dev.lantern.probe.other;
import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.widget.TextView;
public class OtherActivity extends Activity {
    private void log(String what){
        Log.event(what,"display",getDisplay().getDisplayId(),"task",getTaskId(),"link",String.valueOf(getIntent().getStringExtra("link")),"activity",System.identityHashCode(this));
    }
    @Override protected void onCreate(Bundle s){
        super.onCreate(s);
        TextView t=new TextView(this);t.setTextSize(28);t.setText("Lantern probe other app");setContentView(t);
        log("other_created");
    }
    @Override protected void onResume(){super.onResume();log("other_resumed");}
    @Override protected void onNewIntent(Intent i){super.onNewIntent(i);setIntent(i);log("other_new_intent");}
    // configChanges covers a display move (size/density differ), so a reparent shows up here.
    @Override public void onConfigurationChanged(android.content.res.Configuration c){super.onConfigurationChanged(c);log("other_config");}
    @Override protected void onDestroy(){log("other_destroyed");super.onDestroy();}
}
