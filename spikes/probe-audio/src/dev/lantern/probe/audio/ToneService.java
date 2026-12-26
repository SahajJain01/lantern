package dev.lantern.probe.audio;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.media.AudioAttributes;
import android.media.AudioDeviceInfo;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.AudioRecordingConfiguration;
import android.media.AudioTrack;
import android.os.IBinder;

/**
 * Shell-only (DUMP) foreground service. Extras: play_hz (0 = no playback), usage (AudioAttributes usage),
 * rec_src (-1 = no recording, else MediaRecorder.AudioSource), find_hz (the tone to look for), amp (peak, of 32767), secs, tag,
 * echo (1 = play back what is recorded, as a call app's echo test does; nothing is kept).
 * Logs numbers only (level, tone share, routed device type); no sample is stored or sent anywhere.
 */
public class ToneService extends Service {
    static final int RATE=48000;
    volatile boolean stop;
    @Override public IBinder onBind(Intent i){return null;}
    @Override public int onStartCommand(Intent i,int flags,int id){
        final String tag=i.getStringExtra("tag")==null?"":i.getStringExtra("tag");
        try{
            if("stop".equals(i.getStringExtra("cmd"))){stop=true;stopForeground(STOP_FOREGROUND_REMOVE);stopSelf();Log.event("stopped","tag",tag);return START_NOT_STICKY;}
            final int playHz=i.getIntExtra("play_hz",0),usage=i.getIntExtra("usage",AudioAttributes.USAGE_VOICE_COMMUNICATION);
            final int src=i.getIntExtra("rec_src",-1),findHz=i.getIntExtra("find_hz",440),secs=i.getIntExtra("secs",10),amp=i.getIntExtra("amp",1600);
            NotificationManager nm=getSystemService(NotificationManager.class);
            NotificationChannel ch=new NotificationChannel("s10","S10 audio probe",NotificationManager.IMPORTANCE_MIN);
            nm.createNotificationChannel(ch);
            Notification n=new Notification.Builder(this,"s10").setSmallIcon(android.R.drawable.ic_btn_speak_now).setContentTitle("S10 audio probe").build();
            int types=(src>=0?ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE:0)|(playHz>0||i.getIntExtra("echo",0)==1?ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK:0);
            startForeground(10,n,types);
            stop=false;
            Log.event("fgs_started","tag",tag,"types",types,"uid",android.os.Process.myUid());
            if(i.getIntExtra("echo",0)==1){new Thread(()->echo(tag,src,usage,secs),"s10-echo").start();return START_NOT_STICKY;}
            if(playHz>0)new Thread(()->play(tag,playHz,usage,secs,amp),"s10-play").start();
            if(src>=0)new Thread(()->rec(tag,src,findHz,secs),"s10-rec").start();
            new Thread(()->{try{Thread.sleep(secs*1000L+1500);}catch(InterruptedException e){}
                stopForeground(STOP_FOREGROUND_REMOVE);stopSelf();Log.event("done","tag",tag);},"s10-end").start();
        }catch(Throwable e){Log.event("error","tag",tag,"where","start","error",e.toString());stopSelf();}
        return START_NOT_STICKY;
    }
    static int devType(AudioDeviceInfo d){return d==null?-1:d.getType();}
    void play(String tag,int hz,int usage,int secs,int amp){
        AudioTrack t=null;
        try{
            AudioAttributes aa=new AudioAttributes.Builder().setUsage(usage)
                .setContentType(usage==AudioAttributes.USAGE_MEDIA?AudioAttributes.CONTENT_TYPE_MUSIC:AudioAttributes.CONTENT_TYPE_SPEECH).build();
            AudioFormat f=new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build();
            int min=AudioTrack.getMinBufferSize(RATE,AudioFormat.CHANNEL_OUT_MONO,AudioFormat.ENCODING_PCM_16BIT);
            t=new AudioTrack.Builder().setAudioAttributes(aa).setAudioFormat(f).setBufferSizeInBytes(Math.max(min,RATE/5*2)).setTransferMode(AudioTrack.MODE_STREAM).build();
            t.play();
            short[] buf=new short[RATE/10];long n=0;
            for(int block=0;block<secs*10&&!stop;block++){
                // Quiet on purpose (default about -26 dBFS): if a rule fails, the tone reaches a real output.
                for(int k=0;k<buf.length;k++,n++)buf[k]=(short)(Math.sin(2*Math.PI*hz*n/RATE)*amp);
                int w=t.write(buf,0,buf.length);
                if(block%10==0)Log.event("play","tag",tag,"sec",block/10,"wrote",w,"dev",devType(t.getRoutedDevice()),"state",t.getPlayState());
            }
        }catch(Throwable e){Log.event("error","tag",tag,"where","play","error",e.toString());}
        finally{if(t!=null){try{t.stop();}catch(Exception e){}t.release();}Log.event("play_end","tag",tag);}
    }
    /** Records and plays the same samples straight back. Meant to run only while both rules are on. */
    void echo(String tag,int src,int usage,int secs){
        AudioRecord r=null;AudioTrack t=null;
        try{
            int min=AudioRecord.getMinBufferSize(RATE,AudioFormat.CHANNEL_IN_MONO,AudioFormat.ENCODING_PCM_16BIT);
            r=new AudioRecord.Builder().setAudioSource(src)
                .setAudioFormat(new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_IN_MONO).build())
                .setBufferSizeInBytes(Math.max(min,RATE/10*2)).build();
            t=new AudioTrack.Builder().setAudioAttributes(new AudioAttributes.Builder().setUsage(usage).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
                .setAudioFormat(new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
                .setBufferSizeInBytes(RATE/10*2).setTransferMode(AudioTrack.MODE_STREAM).build();
            r.startRecording();t.play();
            short[] buf=new short[RATE/100];long end=System.nanoTime()+secs*1000000000L;int blocks=0;
            while(System.nanoTime()<end&&!stop){
                int k=r.read(buf,0,buf.length);if(k<=0)break;
                t.write(buf,0,k);
                if(++blocks%100==0)Log.event("echo","tag",tag,"sec",blocks/100,"in_dev",devType(r.getRoutedDevice()),"out_dev",devType(t.getRoutedDevice()));
            }
        }catch(Throwable e){Log.event("error","tag",tag,"where","echo","error",e.toString());}
        finally{if(r!=null){try{r.stop();}catch(Exception e){}r.release();}if(t!=null){try{t.stop();}catch(Exception e){}t.release();}
            stopForeground(STOP_FOREGROUND_REMOVE);stopSelf();Log.event("done","tag",tag);}
    }
    void rec(String tag,int src,int hz,int secs){
        AudioRecord r=null;
        try{
            int min=AudioRecord.getMinBufferSize(RATE,AudioFormat.CHANNEL_IN_MONO,AudioFormat.ENCODING_PCM_16BIT);
            r=new AudioRecord.Builder().setAudioSource(src)
                .setAudioFormat(new AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_IN_MONO).build())
                .setBufferSizeInBytes(Math.max(min,RATE/5*2)).build();
            r.startRecording();
            short[] buf=new short[RATE];
            for(int sec=0;sec<secs&&!stop;sec++){
                int got=0;
                while(got<buf.length&&!stop){int k=r.read(buf,got,buf.length-got);if(k<=0){Log.event("error","tag",tag,"where","read","code",k);break;}got+=k;}
                // Goertzel at hz over the block: share = the tone's part of the block's energy (1.0 = a pure tone).
                double w=2*Math.PI*hz/RATE,c=2*Math.cos(w),s0,s1=0,s2=0,energy=0;
                for(int k=0;k<got;k++){double x=buf[k];s0=x+c*s1-s2;s2=s1;s1=s0;energy+=x*x;}
                double power=s1*s1+s2*s2-c*s1*s2,share=energy>0?2*power/(got*energy):0;
                AudioRecordingConfiguration cfg=r.getActiveRecordingConfiguration();
                Log.event("rec","tag",tag,"sec",sec,"got",got,"rms",(int)Math.sqrt(energy/Math.max(got,1)),"share",Math.round(share*1000)/1000.0,
                    "dev",devType(r.getRoutedDevice()),"cfg_dev",cfg==null?-1:devType(cfg.getAudioDevice()),"silenced",cfg!=null&&cfg.isClientSilenced());
            }
        }catch(Throwable e){Log.event("error","tag",tag,"where","rec","error",e.toString());}
        finally{if(r!=null){try{r.stop();}catch(Exception e){}r.release();}Log.event("rec_end","tag",tag);}
    }
}
