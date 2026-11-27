package dev.lantern.probeshell;
import android.os.IBinder;
import android.os.UserHandle;
import java.lang.reflect.Method;

/** S10: which read gives the uid of a package in another Android user (a work profile the shell may not touch)? Read-only. */
final class UidProbe {
    static Object call(Object t,String name,Object... args) throws Exception {
        for(Method m:t.getClass().getMethods()){
            if(!m.getName().equals(name)||m.getParameterTypes().length!=args.length)continue;
            Class<?>[] p=m.getParameterTypes();Object[] a=new Object[args.length];
            for(int i=0;i<a.length;i++)a[i]=p[i]==long.class&&args[i] instanceof Integer?(Object)Long.valueOf((Integer)args[i]):args[i];
            try{return m.invoke(t,a);}catch(java.lang.reflect.InvocationTargetException e){throw (Exception)e.getCause();}catch(IllegalArgumentException e){continue;}
        }
        throw new NoSuchMethodException(name+"/"+args.length);
    }
    static void run(String pkg,int user) throws Exception {
        Object pm=Class.forName("android.app.ActivityThread").getMethod("getPackageManager").invoke(null);
        String[] names={"pm.getPackageUid(user)","pm.getPackageUid(ANY_USER,0)","pm.getApplicationInfo(user)","launcherapps.getApplicationInfo(user)"};
        for(int i=0;i<names.length;i++){
            String out;
            try{
                Object r;
                if(i==0)r=call(pm,"getPackageUid",pkg,0,user);
                else if(i==1)r=call(pm,"getPackageUid",pkg,0x00400000,0);
                else if(i==2){Object ai=call(pm,"getApplicationInfo",pkg,0,user);r=ai==null?null:((android.content.pm.ApplicationInfo)ai).uid;}
                else{
                    IBinder b=(IBinder)Class.forName("android.os.ServiceManager").getMethod("getService",String.class).invoke(null,"launcherapps");
                    Object la=Class.forName("android.content.pm.ILauncherApps$Stub").getMethod("asInterface",IBinder.class).invoke(null,b);
                    UserHandle h=(UserHandle)UserHandle.class.getMethod("of",int.class).invoke(null,user);
                    Object ai=call(la,"getApplicationInfo","com.android.shell",pkg,0,h);
                    r=ai==null?null:((android.content.pm.ApplicationInfo)ai).uid;
                }
                out=r==null?"null":(r instanceof Integer&&(Integer)r>=0?"uid_user="+((Integer)r)/100000+" app_id_ok="+(((Integer)r)%100000>=10000):String.valueOf(r));
            }catch(Throwable e){out="THROWS "+e.getClass().getSimpleName();}
            System.out.println("UID "+names[i]+" -> "+out);
        }
    }
}
