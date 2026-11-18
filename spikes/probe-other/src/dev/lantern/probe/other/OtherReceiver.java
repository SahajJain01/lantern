package dev.lantern.probe.other;
import android.app.ActivityOptions;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
/** Shell-only (DUMP) commands: post/cancel test notifications of this package. Nothing leaves the phone. */
public class OtherReceiver extends BroadcastReceiver {
    @Override public void onReceive(Context c,Intent i){
        String cmd=i.getStringExtra("cmd");
        try{
            NotificationManager nm=c.getSystemService(NotificationManager.class);
            NotificationChannel msgs=new NotificationChannel("msgs","Test messages",NotificationManager.IMPORTANCE_DEFAULT);
            msgs.setSound(null,null);msgs.enableVibration(false);nm.createNotificationChannel(msgs);
            nm.createNotificationChannel(new NotificationChannel("quiet","Test quiet",NotificationManager.IMPORTANCE_LOW));
            int id=i.getIntExtra("id",1);
            if("post".equals(cmd)){
                String kind=i.getStringExtra("kind");if(kind==null)kind="chat";
                String link=i.getStringExtra("link");if(link==null)link="link"+id;
                Intent target=new Intent(c,OtherActivity.class).putExtra("link",link)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK|Intent.FLAG_ACTIVITY_CLEAR_TOP|Intent.FLAG_ACTIVITY_SINGLE_TOP);
                Bundle creator=null;
                int creatorMode=i.getIntExtra("creator_mode",0);
                if(creatorMode>0){ActivityOptions o=ActivityOptions.makeBasic();o.setPendingIntentCreatorBackgroundActivityStartMode(creatorMode);creator=o.toBundle();}
                PendingIntent pi=PendingIntent.getActivity(c,id,target,PendingIntent.FLAG_IMMUTABLE|PendingIntent.FLAG_UPDATE_CURRENT,creator);
                Notification.Builder b=new Notification.Builder(c,kind.equals("silent")?"quiet":"msgs")
                    .setSmallIcon(android.R.drawable.ic_dialog_email).setContentTitle("S8 test "+kind).setContentIntent(pi).setAutoCancel(true);
                switch(kind){
                    case "chat":b.setContentText("S8MARK hello from the test app").setCategory(Notification.CATEGORY_MESSAGE);break;
                    case "otp":b.setContentText("S8MARK Your verification code is 482916. Do not share it.").setCategory(Notification.CATEGORY_MESSAGE);break;
                    case "progress":b.setContentText("S8MARK downloading").setProgress(100,40,false).setOngoing(true).setCategory(Notification.CATEGORY_PROGRESS);break;
                    case "ongoing":b.setContentText("S8MARK ongoing").setOngoing(true).setCategory(Notification.CATEGORY_SERVICE);break;
                    case "silent":b.setContentText("S8MARK silent");break;
                    case "summary":b.setContentText("S8MARK summary").setGroup("s8").setGroupSummary(true);break;
                    case "nointent":b.setContentText("S8MARK no intent").setContentIntent(null);break;
                    default:throw new IllegalArgumentException("unknown kind");
                }
                nm.notify(id,b.build());
                Log.event("other_posted","id",id,"kind",kind,"link",link,"creator_mode",creatorMode);
            }else if("cancel".equals(cmd)){nm.cancel(id);Log.event("other_cancelled","id",id);}
            else throw new IllegalArgumentException("unknown cmd");
            setResultCode(0);
        }catch(Exception e){Log.event("other_error","cmd",String.valueOf(cmd),"error",e.toString());setResultCode(1);setResultData(e.toString());}
    }
}
