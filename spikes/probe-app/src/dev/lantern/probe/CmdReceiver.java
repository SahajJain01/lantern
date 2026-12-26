package dev.lantern.probe;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Base64;
import java.nio.charset.StandardCharsets;
public class CmdReceiver extends BroadcastReceiver {
    @Override public void onReceive(Context c,Intent i){
        String cmd=i.getStringExtra("cmd");
        try {
            if(cmd==null)throw new IllegalArgumentException("missing cmd");
            switch(cmd){
                case "notify":{
                    NotificationManager nm=c.getSystemService(NotificationManager.class);
                    nm.createNotificationChannel(new NotificationChannel("probe","Lantern probe",NotificationManager.IMPORTANCE_DEFAULT));
                    Intent target=new Intent(c,AnimActivity.class).putExtra("from","notif").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK|Intent.FLAG_ACTIVITY_MULTIPLE_TASK);
                    PendingIntent pi=PendingIntent.getActivity(c,1,target,PendingIntent.FLAG_IMMUTABLE|PendingIntent.FLAG_UPDATE_CURRENT);
                    nm.notify(1,new Notification.Builder(c,"probe").setSmallIcon(android.R.drawable.ic_dialog_info).setContentTitle("Lantern test").setContentText("Probe notification — local only").setContentIntent(pi).build());
                    break;
                }
                case "keys":for(String key:ProbeNls.notifications.keySet()){String p=ProbeNls.notifications.get(key).getPackageName();if(ProbeNls.own(p))ProbeLog.event("notification_key","key",key,"pkg",p);}break;
                case "fire":{
                    // S3 called this with display only (BAL allowed, immediate). S8 adds mode and delay_ms:
                    // the delay lets this broadcast finish first, so the send runs from the bound listener alone.
                    if(ProbeNls.instance==null)throw new IllegalStateException("listener not connected");
                    int display=i.getIntExtra("display",-1);
                    if(display<=0)throw new IllegalArgumentException("positive probe display required");
                    ProbeNls.instance.fireLater(i.getStringExtra("key"),display,i.getIntExtra("mode",android.app.ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED),i.getIntExtra("delay_ms",0));
                    break;
                }
                case "cancel":if(ProbeNls.instance==null)throw new IllegalStateException("listener not connected");ProbeNls.instance.cancel(i.getStringExtra("key"));break;
                case "dump":if(ProbeNls.instance==null)throw new IllegalStateException("listener not connected");ProbeNls.instance.dump();break;
                case "commit":case "compose":case "finish_compose":{
                    if(ProbeIme.instance==null)throw new IllegalStateException("IME not running");
                    String text=i.hasExtra("text64") ? new String(Base64.decode(i.getStringExtra("text64"),Base64.DEFAULT),StandardCharsets.UTF_8) : i.getStringExtra("text");
                    ProbeIme.instance.command(cmd,text==null?"":text);break;
                }
                case "arm_restore":if(ProbeIme.instance==null)throw new IllegalStateException("IME not running");ProbeIme.instance.arm(i.getStringExtra("prev"));break;
                case "heartbeat":if(ProbeIme.instance!=null)ProbeIme.instance.beat();break;
                default:throw new IllegalArgumentException("unknown command "+cmd);
            }
            ProbeLog.event("command_ok","cmd",cmd);setResultCode(0);
        }catch(Exception e){ProbeLog.event("command_error","cmd",cmd,"error",e.toString());setResultCode(1);setResultData(e.toString());}
    }
}
