package dev.lantern.probeshell;
import android.content.Context;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioTrack;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.lang.reflect.Method;

/**
 * S10: per-uid audio rules from the shell uid. "play": everything uid plays goes to us instead of a
 * speaker (LOOP_BACK players mix + record sink). "mic": everything uid records comes from us instead of a
 * microphone (LOOP_BACK injector mix + track source). stdin: reg play|mic, unreg play|mic, tone <hz>, status, quit.
 * Prints numbers only. Killing the process must remove both rules (the spike checks).
 */
final class AudioMix {
    static final int RULE_MATCH_UID=4, MIX_ROLE_INJECTOR=1, ROUTE_FLAG_LOOP_BACK=2, RATE=48000;
    static Context ctx; static AudioManager am; static int uid;
    static volatile int toneHz=440;
    static final class Leg {
        Object policy, mix; AudioRecord rec; AudioTrack track; Thread thread; volatile boolean stop;
    }
    static Leg play, mic;
    /** When set, the policy's callbacks go to this looper instead of the main one (the helper's main looper never runs). */
    static android.os.Looper policyLooper;

    static Object mix(boolean injector) throws Exception {
        Class<?> rbC=Class.forName("android.media.audiopolicy.AudioMixingRule$Builder");
        Object rb=rbC.getConstructor().newInstance();
        if(injector)rbC.getMethod("setTargetMixRole",int.class).invoke(rb,MIX_ROLE_INJECTOR);
        rbC.getMethod("addMixRule",int.class,Object.class).invoke(rb,RULE_MATCH_UID,Integer.valueOf(uid));
        Object rule=rbC.getMethod("build").invoke(rb);
        Class<?> mbC=Class.forName("android.media.audiopolicy.AudioMix$Builder");
        Object mb=mbC.getConstructor(Class.forName("android.media.audiopolicy.AudioMixingRule")).newInstance(rule);
        AudioFormat f=new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO).build();
        mbC.getMethod("setFormat",AudioFormat.class).invoke(mb,f);
        mbC.getMethod("setRouteFlags",int.class).invoke(mb,ROUTE_FLAG_LOOP_BACK);
        return mbC.getMethod("build").invoke(mb);
    }
    static Leg register(boolean injector) throws Exception {
        Leg l=new Leg();
        long t0=System.nanoTime();
        l.mix=mix(injector);
        Class<?> mixC=Class.forName("android.media.audiopolicy.AudioMix");
        Class<?> pbC=Class.forName("android.media.audiopolicy.AudioPolicy$Builder");
        Object pb=pbC.getConstructor(Context.class).newInstance(ctx);
        pbC.getMethod("addMix",mixC).invoke(pb,l.mix);
        if(policyLooper!=null)pbC.getMethod("setLooper",android.os.Looper.class).invoke(pb,policyLooper);
        l.policy=pbC.getMethod("build").invoke(pb);
        Class<?> polC=Class.forName("android.media.audiopolicy.AudioPolicy");
        int r=(Integer)AudioManager.class.getMethod("registerAudioPolicy",polC).invoke(am,l.policy);
        System.out.println("REG leg="+(injector?"mic":"play")+" result="+r+" ms="+(System.nanoTime()-t0)/1000000);
        if(r!=0)throw new IllegalStateException("registerAudioPolicy returned "+r);
        try{
            if(injector){
                l.track=(AudioTrack)polC.getMethod("createAudioTrackSource",mixC).invoke(l.policy,l.mix);
                l.thread=new Thread(()->inject(l),"s10-inject");
            }else{
                l.rec=(AudioRecord)polC.getMethod("createAudioRecordSink",mixC).invoke(l.policy,l.mix);
                l.thread=new Thread(()->capture(l),"s10-capture");
            }
        }catch(Exception e){unregister(l);throw e;}
        l.thread.start();
        return l;
    }
    static void unregister(Leg l) throws Exception {
        if(l==null)return;
        l.stop=true;
        if(l.thread!=null)l.thread.join(3000);
        if(l.rec!=null){try{l.rec.stop();}catch(Exception e){}l.rec.release();}
        if(l.track!=null){try{l.track.stop();}catch(Exception e){}l.track.release();}
        Class<?> polC=Class.forName("android.media.audiopolicy.AudioPolicy");
        AudioManager.class.getMethod("unregisterAudioPolicy",polC).invoke(am,l.policy);
    }
    /** Writes a quiet tone (or silence for tone 0) into the uid's recordings. */
    static void inject(Leg l){
        try{
            l.track.play();
            short[] buf=new short[RATE/50*2];long n=0;int blocks=0;
            while(!l.stop){
                int hz=toneHz;
                for(int k=0;k<buf.length;k+=2,n++){short v=hz==0?0:(short)(Math.sin(2*Math.PI*hz*n/RATE)*8000);buf[k]=v;buf[k+1]=v;}
                int w=l.track.write(buf,0,buf.length);
                if(w<0){System.out.println("ERR inject write="+w);break;}
                if(++blocks%100==0)System.out.println("INJ blocks="+blocks+" hz="+hz+" state="+l.track.getPlayState());
            }
        }catch(Throwable e){System.out.println("ERR inject="+e);}
    }
    /** Reads what the uid plays; prints level and the share of a 1000 Hz tone per second. */
    static void capture(Leg l){
        try{
            l.rec.startRecording();
            short[] buf=new short[RATE*2];int sec=0;
            while(!l.stop){
                int got=0;
                while(got<buf.length&&!l.stop){int k=l.rec.read(buf,got,buf.length-got);if(k<=0){System.out.println("ERR capture read="+k);return;}got+=k;}
                double w=2*Math.PI*1000/RATE,c=2*Math.cos(w),s0,s1=0,s2=0,energy=0;int frames=got/2;
                for(int k=0;k<frames;k++){double x=buf[2*k];s0=x+c*s1-s2;s2=s1;s1=s0;energy+=x*x;}
                double power=s1*s1+s2*s2-c*s1*s2,share=energy>0?2*power/(frames*energy):0;
                System.out.println("CAP sec="+(sec++)+" frames="+frames+" rms="+(int)Math.sqrt(energy/Math.max(frames,1))+" share1000="+Math.round(share*1000)/1000.0);
            }
        }catch(Throwable e){System.out.println("ERR capture="+e);}
    }
    /**
     * One leg of a real sound path over adb, raw s16le 48 kHz stereo. leg=play: what uid plays -> our stdout.
     * leg=mic: our stdin -> what uid records. Runs until stdin/stdout closes or the process is killed.
     */
    static void bridge(int targetUid,String legName) throws Exception {
        java.io.FileOutputStream raw=new java.io.FileOutputStream(java.io.FileDescriptor.out);
        System.setOut(System.err);
        uid=targetUid;
        ctx=(Context)Hidden.call(Class.forName("com.genymobile.scrcpy.FakeContext"),"get",new Class<?>[]{});
        am=(AudioManager)ctx.getSystemService(Context.AUDIO_SERVICE);
        if(am.getMode()!=AudioManager.MODE_NORMAL)throw new IllegalStateException("phone is in a call, mode="+am.getMode());
        boolean injector=legName.equals("mic");
        Leg l=new Leg();
        l.mix=mix(injector);
        Class<?> mixC=Class.forName("android.media.audiopolicy.AudioMix"),polC=Class.forName("android.media.audiopolicy.AudioPolicy");
        Class<?> pbC=Class.forName("android.media.audiopolicy.AudioPolicy$Builder");
        Object pb=pbC.getConstructor(Context.class).newInstance(ctx);
        pbC.getMethod("addMix",mixC).invoke(pb,l.mix);
        l.policy=pbC.getMethod("build").invoke(pb);
        int r=(Integer)AudioManager.class.getMethod("registerAudioPolicy",polC).invoke(am,l.policy);
        System.err.println("BRIDGE leg="+legName+" uid="+uid+" result="+r+" pid="+android.os.Process.myPid());
        if(r!=0)throw new IllegalStateException("registerAudioPolicy returned "+r);
        byte[] buf=new byte[RATE/100*4];
        try{
            if(injector){
                AudioTrack t=(AudioTrack)polC.getMethod("createAudioTrackSource",mixC).invoke(l.policy,l.mix);
                t.play();
                java.io.InputStream in=System.in;long total=0;
                while(true){
                    int got=0;
                    while(got<buf.length){int k=in.read(buf,got,buf.length-got);if(k<0)break;got+=k;}
                    if(got>0)t.write(buf,0,got-(got%4));
                    if(got<buf.length)break;
                    total+=got;
                    if(total%(RATE*4*5)==0)System.err.println("BRIDGE mic secs="+total/(RATE*4));
                }
                t.stop();t.release();
            }else{
                AudioRecord a=(AudioRecord)polC.getMethod("createAudioRecordSink",mixC).invoke(l.policy,l.mix);
                a.startRecording();long total=0;
                while(true){
                    int k=a.read(buf,0,buf.length);
                    if(k<=0){System.err.println("ERR bridge read="+k);break;}
                    raw.write(buf,0,k);raw.flush();
                    total+=k;
                    if(total%(RATE*4*5)==0)System.err.println("BRIDGE play secs="+total/(RATE*4));
                }
                a.stop();a.release();
            }
        }finally{
            AudioManager.class.getMethod("unregisterAudioPolicy",polC).invoke(am,l.policy);
            System.err.println("BRIDGE released leg="+legName);
        }
    }
    /** How many per-uid rule pairs does the phone take? Uids nobody uses, so no app is affected. Everything is released at the end. */
    static void limit(int pairs) throws Exception {
        ctx=(Context)Hidden.call(Class.forName("com.genymobile.scrcpy.FakeContext"),"get",new Class<?>[]{});
        am=(AudioManager)ctx.getSystemService(Context.AUDIO_SERVICE);
        if(am.getMode()!=AudioManager.MODE_NORMAL)throw new IllegalStateException("phone is in a call, mode="+am.getMode());
        java.util.List<Leg> legs=new java.util.ArrayList<>();
        int ok=0;
        try{
            for(int i=0;i<pairs;i++){
                uid=19000+i;
                long t0=System.nanoTime();
                try{legs.add(register(false));legs.add(register(true));ok++;}
                catch(Throwable e){
                    Throwable c=e instanceof java.lang.reflect.InvocationTargetException&&e.getCause()!=null?e.getCause():e;
                    System.out.println("LIMIT failed_at_pair="+(i+1)+" error="+c);break;
                }
                System.out.println("LIMIT pair="+(i+1)+" ms="+(System.nanoTime()-t0)/1000000);
            }
            Thread.sleep(1500);
        }finally{
            for(Leg l:legs){try{unregister(l);}catch(Throwable e){System.out.println("ERR unreg="+e);}}
            System.out.println("LIMIT pairs_ok="+ok+" released="+legs.size());
        }
    }
    /**
     * As the helper runs: the main looper is prepared but never loops, and this is not the main thread's loop.
     * One pair for a uid nobody uses; the sink must still deliver blocks and the source must still take them.
     */
    static void noLooper(boolean setLooper) throws Exception {
        ctx=(Context)Hidden.call(Class.forName("com.genymobile.scrcpy.FakeContext"),"get",new Class<?>[]{});
        am=(AudioManager)ctx.getSystemService(Context.AUDIO_SERVICE);
        if(am.getMode()!=AudioManager.MODE_NORMAL)throw new IllegalStateException("phone is in a call, mode="+am.getMode());
        if(setLooper){android.os.HandlerThread ht=new android.os.HandlerThread("s10-policy");ht.start();policyLooper=ht.getLooper();}
        uid=19000;
        Leg a=null,b=null;
        try{
            a=register(false);b=register(true);
            Thread.sleep(3500);
            System.out.println("NOLOOPER set_looper="+setLooper+" registered=2");
        }finally{
            try{unregister(a);}catch(Throwable e){System.out.println("ERR unreg="+e);}
            try{unregister(b);}catch(Throwable e){System.out.println("ERR unreg="+e);}
            System.out.println("NOLOOPER released");
        }
    }
    static void status(){
        System.out.println("STATUS mode="+am.getMode()+" recordings="+am.getActiveRecordingConfigurations().size()
            +" playbacks="+am.getActivePlaybackConfigurations().size()+" play="+(play!=null)+" mic="+(mic!=null));
    }
    static void run(int targetUid) throws Exception {
        uid=targetUid;
        ctx=(Context)Hidden.call(Class.forName("com.genymobile.scrcpy.FakeContext"),"get",new Class<?>[]{});
        am=(AudioManager)ctx.getSystemService(Context.AUDIO_SERVICE);
        // Does a shell-uid listener learn when the target uid starts and stops recording? (Callbacks need a looper thread.)
        android.os.HandlerThread ht=new android.os.HandlerThread("s10-reccb");ht.start();
        am.registerAudioRecordingCallback(new AudioManager.AudioRecordingCallback(){
            @Override public void onRecordingConfigChanged(java.util.List<android.media.AudioRecordingConfiguration> configs){
                int mine=0,unknown=0;
                for(android.media.AudioRecordingConfiguration c:configs){
                    try{int u=(Integer)c.getClass().getMethod("getClientUid").invoke(c);if(u==uid)mine++;}catch(Throwable e){unknown++;}
                }
                System.out.println("RECCB configs="+configs.size()+" target_uid_recording="+mine+" uid_unreadable="+unknown);
            }
        },new android.os.Handler(ht.getLooper()));
        System.out.println("OK ready uid="+uid+" pid="+android.os.Process.myPid());
        status();
        BufferedReader in=new BufferedReader(new InputStreamReader(System.in));String line;
        try{
            while((line=in.readLine())!=null){
                String[] p=line.trim().split(" +");
                try{
                    // The spike's promise: never change audio rules while the phone is in a call.
                    if(p[0].equals("reg")&&am.getMode()!=AudioManager.MODE_NORMAL)throw new IllegalStateException("phone is in a call, mode="+am.getMode());
                    if(p[0].equals("quit"))break;
                    else if(p[0].equals("status"))status();
                    else if(p[0].equals("tone"))toneHz=Integer.parseInt(p[1]);
                    else if(p[0].equals("reg")&&p[1].equals("play")){if(play!=null)throw new IllegalStateException("already");play=register(false);}
                    else if(p[0].equals("reg")&&p[1].equals("mic")){if(mic!=null)throw new IllegalStateException("already");mic=register(true);}
                    else if(p[0].equals("unreg")&&p[1].equals("play")){unregister(play);play=null;}
                    else if(p[0].equals("unreg")&&p[1].equals("mic")){unregister(mic);mic=null;}
                    else throw new IllegalArgumentException("unknown command");
                    System.out.println("OK command="+line);
                }catch(Throwable e){
                    Throwable c=e instanceof java.lang.reflect.InvocationTargetException&&e.getCause()!=null?e.getCause():e;
                    System.out.println("ERR command="+line+" error="+c);
                }
            }
        }finally{
            try{unregister(play);}catch(Throwable e){System.out.println("ERR unreg play="+e);}
            try{unregister(mic);}catch(Throwable e){System.out.println("ERR unreg mic="+e);}
            System.out.println("OK released");
        }
    }
}
