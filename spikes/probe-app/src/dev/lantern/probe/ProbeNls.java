package dev.lantern.probe;
import android.app.ActivityOptions;
import android.app.Notification;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.service.notification.NotificationListenerService;
import android.service.notification.StatusBarNotification;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Spike listener. Logs full fields only for the probe's own packages and the shell's test
 * notification; for every other app it logs flags, lengths and aggregate counts, never a package,
 * key, title or text (the phones are personal; the repository is public).
 */
public class ProbeNls extends NotificationListenerService {
    static volatile ProbeNls instance;
    static final ConcurrentHashMap<String,StatusBarNotification> notifications=new ConcurrentHashMap<>();
    static boolean own(String pkg){return pkg.startsWith("dev.lantern.probe") || pkg.equals("com.android.shell");}

    @Override public void onCreate(){super.onCreate();ProbeLog.event("nls_created","pid",android.os.Process.myPid());}
    @Override public void onDestroy(){ProbeLog.event("nls_destroyed","pid",android.os.Process.myPid());super.onDestroy();}
    @Override public void onListenerConnected(){
        instance=this;
        StatusBarNotification[] active=getActiveNotifications();
        if(active==null)active=new StatusBarNotification[0];
        for(StatusBarNotification n:active)notifications.put(n.getKey(),n);
        ProbeLog.event("nls_connected","pid",android.os.Process.myPid(),"active",active.length);
        summary("connect",active);
    }
    @Override public void onListenerDisconnected(){ProbeLog.event("nls_disconnected");instance=null;notifications.clear();}
    @Override public void onNotificationPosted(StatusBarNotification n,RankingMap rm){
        notifications.put(n.getKey(),n);
        Ranking r=new Ranking();rm.getRanking(n.getKey(),r);
        if(own(n.getPackageName()))ProbeLog.event("posted",describe(n,r,true));
        else ProbeLog.event("posted_other",describe(n,r,false));
    }
    @Override public void onNotificationRemoved(StatusBarNotification n,RankingMap rm,int reason){
        notifications.remove(n.getKey());
        if(own(n.getPackageName()))ProbeLog.event("removed","key",n.getKey(),"pkg",n.getPackageName(),"reason",reason);
        else ProbeLog.event("removed_other","user",user(n),"reason",reason);
    }

    static boolean progress(Notification n){
        Bundle ex=n.extras;
        return ex!=null && (ex.getInt(Notification.EXTRA_PROGRESS_MAX,0)>0 || ex.getBoolean(Notification.EXTRA_PROGRESS_INDETERMINATE,false));
    }
    static boolean low(Ranking r){return r.getImportance()!=NotificationManager.IMPORTANCE_UNSPECIFIED && r.getImportance()<NotificationManager.IMPORTANCE_DEFAULT;}
    /** UserHandle.getIdentifier() is not public in the SDK stubs; hashCode() returns the same id. */
    static int user(StatusBarNotification n){return n.getUser().hashCode();}
    /** Ranking.hasSensitiveContent() (Android 15+) is hidden in the stubs: reflection, "n/a" if absent. */
    static Object sensitive(Ranking r){
        try{return r.getClass().getMethod("hasSensitiveContent").invoke(r);}catch(Exception e){return "n/a";}
    }
    static int len(CharSequence s){return s==null?0:s.length();}
    /** Proposed Lantern filter: true means "do not forward to the PC". */
    static boolean skip(StatusBarNotification n,Ranking r){
        Notification x=n.getNotification();
        return n.isOngoing() || (x.flags&Notification.FLAG_GROUP_SUMMARY)!=0 || progress(x) || low(r)
            || r.isSuspended() || !r.matchesInterruptionFilter();
    }
    static Object[] describe(StatusBarNotification n,Ranking r,boolean mine){
        Notification x=n.getNotification();
        Bundle ex=x.extras;
        CharSequence title=ex==null?null:ex.getCharSequence(Notification.EXTRA_TITLE);
        CharSequence text=ex==null?null:ex.getCharSequence(Notification.EXTRA_TEXT);
        List<Object> f=new ArrayList<>();
        if(mine){f.add("key");f.add(n.getKey());f.add("pkg");f.add(n.getPackageName());
            f.add("channel");f.add(r.getChannel()==null?"":r.getChannel().getId());
            f.add("text");f.add(text==null?"":text.toString());}
        Object[] common={"user",user(n),"title_len",len(title),"text_len",len(text),"when",x.when,
            "ongoing",n.isOngoing(),"clearable",n.isClearable(),"group_summary",(x.flags&Notification.FLAG_GROUP_SUMMARY)!=0,
            "auto_cancel",(x.flags&Notification.FLAG_AUTO_CANCEL)!=0,"fgs",(x.flags&Notification.FLAG_FOREGROUND_SERVICE)!=0,
            "category",x.category==null?"":x.category,"progress",progress(x),"content_intent",x.contentIntent!=null,
            "importance",r.getImportance(),"suspended",r.isSuspended(),"matches_filter",r.matchesInterruptionFilter(),
            "sensitive",sensitive(r),"skip",skip(n,r)};
        for(Object o:common)f.add(o);
        return f.toArray();
    }
    void summary(String why,StatusBarNotification[] active){
        RankingMap rm=getCurrentRanking();
        TreeMap<Integer,Integer> byUser=new TreeMap<>();
        int ongoing=0,summary=0,prog=0,low=0,noIntent=0,suspended=0,filtered=0,sensitive=0,skip=0,titleNz=0,textNz=0,fgs=0,notClearable=0,mine=0;
        for(StatusBarNotification n:active){
            Ranking r=new Ranking();rm.getRanking(n.getKey(),r);
            Notification x=n.getNotification();
            byUser.merge(user(n),1,Integer::sum);
            if(n.isOngoing())ongoing++;
            if((x.flags&Notification.FLAG_GROUP_SUMMARY)!=0)summary++;
            if(progress(x))prog++;
            if(low(r))low++;
            if(x.contentIntent==null)noIntent++;
            if(r.isSuspended())suspended++;
            if(!r.matchesInterruptionFilter())filtered++;
            if(Boolean.TRUE.equals(sensitive(r)))sensitive++;
            if((x.flags&Notification.FLAG_FOREGROUND_SERVICE)!=0)fgs++;
            if(!n.isClearable())notClearable++;
            if(skip(n,r))skip++;
            Bundle ex=x.extras;
            if(ex!=null && len(ex.getCharSequence(Notification.EXTRA_TITLE))>0)titleNz++;
            if(ex!=null && len(ex.getCharSequence(Notification.EXTRA_TEXT))>0)textNz++;
            if(own(n.getPackageName()))mine++;
            else ProbeLog.event("active_other",describe(n,r,false));
        }
        StringBuilder users=new StringBuilder();
        for(Map.Entry<Integer,Integer> e:byUser.entrySet())users.append(users.length()==0?"":",").append(e.getKey()).append(':').append(e.getValue());
        ProbeLog.event("active_summary","why",why,"total",active.length,"by_user",users.toString(),"ongoing",ongoing,"group_summary",summary,
            "progress",prog,"importance_below_default",low,"no_content_intent",noIntent,"suspended",suspended,"filtered_by_dnd",filtered,
            "sensitive",sensitive,"fgs",fgs,"not_clearable",notClearable,"skip",skip,"forward",active.length-skip,
            "title_nonzero",titleNz,"text_nonzero",textNz,"own",mine,
            "interruption_filter",getCurrentInterruptionFilter());
    }
    void dump(){StatusBarNotification[] a=getActiveNotifications();summary("dump",a==null?new StatusBarNotification[0]:a);}

    /** Sends a cached notification's contentIntent. senderMode 0 = leave the BAL option unset. */
    static void send(android.content.Context c,String via,String key,int display,int senderMode) throws Exception {
        StatusBarNotification n=notifications.get(key);
        if(n==null)throw new IllegalArgumentException("unknown key");
        if(!own(n.getPackageName()))throw new IllegalArgumentException("refusing: not a probe/shell notification");
        PendingIntent pi=n.getNotification().contentIntent;
        if(pi==null)throw new IllegalArgumentException("no contentIntent");
        ActivityOptions o=ActivityOptions.makeBasic();
        if(display>=0)o.setLaunchDisplayId(display);
        if(senderMode>0)o.setPendingIntentBackgroundActivityStartMode(senderMode);
        ProbeLog.event("pi_send","via",via,"key",key,"display",display,"sender_mode",senderMode,"creator_pkg",pi.getCreatorPackage());
        pi.send(c,0,null,(p,i,code,data,extras)->ProbeLog.event("pi_finished","via",via,"code",code),new Handler(Looper.getMainLooper()),null,o.toBundle());
        ProbeLog.event("pi_sent","via",via,"key",key);
    }
    void fireLater(String key,int display,int senderMode,long delayMs){
        new Handler(Looper.getMainLooper()).postDelayed(()->{
            try{send(this,"listener",key,display,senderMode);}catch(Exception e){ProbeLog.event("pi_error","via","listener","error",e.toString());}
        },delayMs);
    }
    void cancel(String key){
        StatusBarNotification n=notifications.get(key);
        if(n==null || !own(n.getPackageName()))throw new IllegalArgumentException("refusing: not a probe/shell notification");
        cancelNotification(key);ProbeLog.event("cancel_requested","key",key);
    }
}
