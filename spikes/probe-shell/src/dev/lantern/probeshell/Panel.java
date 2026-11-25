package dev.lantern.probeshell;
import android.os.IBinder;

/** S9: mirrors the helper's DevicePower.setPanel (scrcpy 5.0.1 SurfaceControl power mode, every physical display). */
final class Panel {
    static void set(boolean on) throws Exception {
        Class<?> sc=Class.forName("com.genymobile.scrcpy.wrappers.SurfaceControl");
        Class<?> dc=Class.forName("com.genymobile.scrcpy.wrappers.DisplayControl");
        int mode=on?2:0; // POWER_MODE_NORMAL / POWER_MODE_OFF
        boolean useDc=!(Boolean)Hidden.call(sc,"hasGetPhysicalDisplayIdsMethod",new Class<?>[]{});
        long[] ids=(long[])Hidden.call(useDc?dc:sc,"getPhysicalDisplayIds",new Class<?>[]{});
        if(ids==null||ids.length==0)throw new IllegalStateException("no physical display ids");
        boolean ok=true;
        for(long id:ids){
            IBinder token=(IBinder)Hidden.call(useDc?dc:sc,"getPhysicalDisplayToken",new Class<?>[]{long.class},id);
            ok&=token!=null&&(Boolean)Hidden.call(sc,"setDisplayPowerMode",new Class<?>[]{IBinder.class,int.class},token,mode);
        }
        System.out.println("event=panel on="+on+" ok="+ok+" displays="+ids.length);
        if(!ok)throw new IllegalStateException("setDisplayPowerMode failed");
    }
}
