package dev.lantern.probe;
import android.app.Activity;
import android.os.Bundle;

/** S8: started by the shell on a Lantern display; sends a notification's contentIntent there and finishes. */
public class Trampoline extends Activity {
    @Override protected void onCreate(Bundle state){
        super.onCreate(state);
        int display=getDisplay().getDisplayId();
        String key=getIntent().getStringExtra("key");
        int mode=getIntent().getIntExtra("mode",android.app.ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED);
        ProbeLog.event("tramp_created","cls",getClass().getSimpleName(),"display",display,"task",getTaskId());
        try{ProbeNls.send(this,"trampoline",key,display,mode);}
        catch(Exception e){ProbeLog.event("pi_error","via","trampoline","error",e.toString());}
        finish();
    }
    @Override protected void onDestroy(){ProbeLog.event("tramp_destroyed","cls",getClass().getSimpleName());super.onDestroy();}
}
