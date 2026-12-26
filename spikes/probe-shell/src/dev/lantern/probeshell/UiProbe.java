package dev.lantern.probeshell;
import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.UiAutomation;
import android.graphics.Rect;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.SystemClock;
import android.util.SparseArray;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.lang.reflect.Constructor;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * S9: a shell-uid UiAutomation, connected the way {@code uiautomator} does
 * (UiAutomationConnection + UiAutomation(looper, connection).connect(flags)), driven by stdin:
 *   connect FLAGS | info | read DISPLAY | click N | focus DISPLAY | disconnect | quit
 * Output lines are {@code event=... key=value}. Tree JSON goes out on one {@code TREE <json>} line;
 * the host keeps it only in the git-ignored raw directory.
 */
final class UiProbe {
    final HandlerThread thread=new HandlerThread("s9-uiautomation");
    UiAutomation ua;
    final List<AccessibilityNodeInfo> nodes=new ArrayList<>();

    static long now(){return SystemClock.elapsedRealtime();}

    void connect(int flags) throws Exception {
        if(ua!=null)throw new IllegalStateException("already connected");
        if(!thread.isAlive())thread.start();
        long t0=now();
        Object conn=Class.forName("android.app.UiAutomationConnection").getDeclaredConstructor().newInstance();
        Class<?> iconn=Class.forName("android.app.IUiAutomationConnection");
        Constructor<UiAutomation> c=UiAutomation.class.getDeclaredConstructor(Looper.class,iconn);
        c.setAccessible(true);
        UiAutomation u=c.newInstance(thread.getLooper(),conn);
        try{
            Hidden.call(u,"connect",new Class<?>[]{int.class},flags);
        }catch(Exception e){
            Throwable cause=e instanceof java.lang.reflect.InvocationTargetException?e.getCause():e;
            System.out.println("event=connect_failed flags="+flags+" ms="+(now()-t0)+" error="+json(String.valueOf(cause)));
            Throwable inner=cause==null?null:cause.getCause();
            if(inner!=null)System.out.println("event=connect_failed_cause error="+json(String.valueOf(inner)));
            return;
        }
        ua=u;
        long t1=now();
        AccessibilityServiceInfo info=ua.getServiceInfo();
        info.flags|=AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS
            |AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS
            |AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS;
        ua.setServiceInfo(info);
        System.out.println("event=connected flags="+flags+" connect_ms="+(t1-t0)+" serviceinfo_ms="+(now()-t1));
    }

    void disconnect() throws Exception {
        if(ua==null){System.out.println("event=disconnected was=none");return;}
        long t0=now();
        nodes.clear();
        Hidden.call(ua,"disconnect",new Class<?>[]{});
        ua=null;
        System.out.println("event=disconnected ms="+(now()-t0));
    }

    /** Windows on every display (counts only), then the full tree of the windows on {@code display}. */
    void read(int display) throws Exception {
        if(ua==null)throw new IllegalStateException("not connected");
        long t0=now();
        SparseArray<List<AccessibilityWindowInfo>> all=ua.getWindowsOnAllDisplays();
        long t1=now();
        StringBuilder per=new StringBuilder();
        for(int i=0;i<all.size();i++)per.append(i==0?"":",").append(all.keyAt(i)).append(':').append(all.valueAt(i).size());
        List<AccessibilityWindowInfo> ws=all.get(display);
        nodes.clear();
        JSONArray windows=new JSONArray();
        int[] depth={0};
        long rootMs=0;
        if(ws!=null)for(AccessibilityWindowInfo w:ws){
            JSONObject jw=new JSONObject();
            Rect r=new Rect();w.getBoundsInScreen(r);
            jw.put("type",w.getType());jw.put("layer",w.getLayer());jw.put("title",w.getTitle()==null?JSONObject.NULL:w.getTitle().toString());
            jw.put("display",w.getDisplayId());jw.put("focused",w.isFocused());jw.put("active",w.isActive());
            jw.put("bounds",new JSONArray(new int[]{r.left,r.top,r.right,r.bottom}));
            long r0=now();
            AccessibilityNodeInfo root=w.getRoot();
            rootMs+=now()-r0;
            jw.put("root",root==null?JSONObject.NULL:node(root,0,depth));
            windows.put(jw);
        }
        long t2=now();
        String json=new JSONObject().put("display",display).put("windows",windows).toString();
        long t3=now();
        System.out.println("TREE "+json);
        System.out.println("event=read display="+display+" displays="+per+" windows="+(ws==null?-1:ws.size())
            +" nodes="+nodes.size()+" depth="+depth[0]+" bytes="+json.getBytes("UTF-8").length
            +" windows_ms="+(t1-t0)+" roots_ms="+rootMs+" walk_ms="+(t2-t1)+" serialise_ms="+(t3-t2)+" total_ms="+(t3-t0));
    }

    JSONObject node(AccessibilityNodeInfo n,int d,int[] depth) throws Exception {
        int id=nodes.size();nodes.add(n);
        if(d>depth[0])depth[0]=d;
        JSONObject o=new JSONObject();
        o.put("id",id);
        o.put("cls",s(n.getClassName()));
        if(n.getText()!=null)o.put("text",n.getText().toString());
        if(n.getContentDescription()!=null)o.put("desc",n.getContentDescription().toString());
        if(n.getViewIdResourceName()!=null)o.put("res",n.getViewIdResourceName());
        Rect r=new Rect();n.getBoundsInScreen(r);
        o.put("b",new JSONArray(new int[]{r.left,r.top,r.right,r.bottom}));
        Rect rw=new Rect();n.getBoundsInWindow(rw);
        if(!rw.equals(r))o.put("bw",new JSONArray(new int[]{rw.left,rw.top,rw.right,rw.bottom}));
        StringBuilder f=new StringBuilder();
        if(n.isClickable())f.append('c');if(n.isFocusable())f.append('f');if(n.isFocused())f.append('F');
        if(n.isEditable())f.append('e');if(n.isChecked())f.append('k');if(n.isEnabled())f.append('n');
        if(n.isScrollable())f.append('s');if(n.isSelected())f.append('S');if(n.isLongClickable())f.append('l');
        o.put("f",f.toString());
        int k=n.getChildCount();
        if(k>0){
            JSONArray ch=new JSONArray();
            for(int i=0;i<k;i++){AccessibilityNodeInfo c=n.getChild(i);if(c!=null)ch.put(node(c,d+1,depth));}
            o.put("ch",ch);
        }
        return o;
    }
    static String s(CharSequence c){return c==null?null:c.toString();}
    static String json(String s){return JSONObject.quote(s);}

    void click(int id){
        AccessibilityNodeInfo n=nodes.get(id);
        long t0=now();
        boolean ok=n.performAction(AccessibilityNodeInfo.ACTION_CLICK);
        System.out.println("event=click id="+id+" ok="+ok+" ms="+(now()-t0));
    }

    /** Input focus (FOCUS_INPUT) per window of {@code display}: node id from the last read, editable. */
    void focus(int display){
        List<AccessibilityWindowInfo> ws=ua.getWindowsOnAllDisplays().get(display);
        int found=0;
        if(ws!=null)for(AccessibilityWindowInfo w:ws){
            AccessibilityNodeInfo root=w.getRoot();if(root==null)continue;
            AccessibilityNodeInfo f=root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
            if(f==null)continue;
            found++;
            int id=nodes.indexOf(f);
            Rect r=new Rect();f.getBoundsInScreen(r);
            System.out.println("event=focus display="+display+" window_type="+w.getType()+" node="+id+" editable="+f.isEditable()
                +" cls="+f.getClassName()+" b="+r.left+","+r.top+","+r.right+","+r.bottom);
        }
        System.out.println("event=focus_done display="+display+" found="+found);
    }

    static void run() throws Exception {
        UiProbe p=new UiProbe();
        System.out.println("OK ui_ready pid="+android.os.Process.myPid());
        BufferedReader in=new BufferedReader(new InputStreamReader(System.in));String line;
        try{
            while((line=in.readLine())!=null){
                String[] a=line.trim().split(" +");
                try{
                    if(a[0].equals("quit"))break;
                    else if(a[0].equals("connect"))p.connect(Integer.parseInt(a[1]));
                    else if(a[0].equals("disconnect"))p.disconnect();
                    else if(a[0].equals("read"))p.read(Integer.parseInt(a[1]));
                    else if(a[0].equals("click"))p.click(Integer.parseInt(a[1]));
                    else if(a[0].equals("focus"))p.focus(Integer.parseInt(a[1]));
                    else throw new IllegalArgumentException("unknown ui command");
                    System.out.println("OK command="+line);
                }catch(Throwable e){System.out.println("ERR command="+line+" error="+json(String.valueOf(e)));}
            }
        }finally{
            if(p.ua!=null)try{p.disconnect();}catch(Exception e){System.out.println("ERR final_disconnect="+e);}
            p.thread.quitSafely();
        }
    }
}
