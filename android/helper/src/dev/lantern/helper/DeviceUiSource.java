package dev.lantern.helper;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.UiAutomation;
import android.graphics.Rect;
import android.os.Bundle;
import android.os.HandlerThread;
import android.os.Looper;
import android.util.SparseArray;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;

import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * The phone's UiAutomation for {@link UiTree}, connected the way {@code uiautomator} does and as
 * spike S9's probe did ({@code spikes/probe-shell/.../UiProbe.java}): a
 * {@code UiAutomationConnection}, {@code UiAutomation(Looper, IUiAutomationConnection)} and its
 * hidden {@code connect(int)}, all by reflection, on this source's own
 * {@code HandlerThread("lantern-uiautomation")} (the helper's main thread never loops).
 *
 * <p>Connecting registers the phone's one UiAutomation; the system itself flips
 * {@code accessibility_enabled} while it is registered and puts it back on disconnect or process
 * death (S9 #4). Lantern writes no phone setting here. Only the asked display's windows are
 * returned. An agent's {@code type_text} (amendment 21) sets a field's text through the same
 * connection ({@code ACTION_SET_TEXT}, {@code ACTION_SET_SELECTION}): no key event, no keyboard,
 * no focus change. Exceptions are passed up unchanged: {@link UiTree} reports and logs their class only.
 */
final class DeviceUiSource implements UiTree.Source {
    private final HandlerThread thread = new HandlerThread("lantern-uiautomation");
    /** Set on lantern-ui; cleared there or by {@link UiTree#close} on the session's thread. */
    private volatile UiAutomation ua;
    /**
     * A UiAutomation whose connect failed other than in-use: the system may have registered it
     * before the failure (connect registers, then waits for the bind), so {@link #disconnect} tries
     * it once.
     */
    private volatile UiAutomation half;
    /**
     * The UiAutomation the system just refused as in use: nothing of ours is registered, but the
     * platform's {@code connectWithTimeout} started its own {@code HandlerThread("UiAutomation")}
     * ({@code mRemoteCallbackThread}) before calling the system, and only {@code disconnect()}
     * quits it, which refuses while the state is stuck at CONNECTING. {@link #stopRefused} quits it.
     */
    private volatile UiAutomation refused;
    /** connect registered, then disconnected it itself after a setServiceInfo failure. */
    private volatile boolean removedInConnect;

    DeviceUiSource() {
        thread.setDaemon(true);
    }

    @Override
    public void connect(int flags) throws Exception {
        if (ua != null) {
            return;
        }
        if (!thread.isAlive()) {
            thread.start();
        }
        Object conn = Class.forName("android.app.UiAutomationConnection").getDeclaredConstructor().newInstance();
        Class<?> iconn = Class.forName("android.app.IUiAutomationConnection");
        Constructor<UiAutomation> c = UiAutomation.class.getDeclaredConstructor(Looper.class, iconn);
        c.setAccessible(true);
        UiAutomation u = c.newInstance(thread.getLooper(), conn);
        try {
            Method m = UiAutomation.class.getMethod("connect", int.class);
            m.setAccessible(true);
            m.invoke(u, flags);
        } catch (InvocationTargetException e) {
            Throwable cause = e.getCause() != null ? e.getCause() : e;
            if (inUse(cause)) {
                // Refused: nothing of ours is registered, but its looper thread runs (see stopRefused).
                refused = u;
                throw new UiTree.InUseException();
            }
            half = u;
            throw cause instanceof Exception ? (Exception) cause : e;
        } catch (RuntimeException e) {
            half = u;
            throw e;
        }
        try {
            AccessibilityServiceInfo info = u.getServiceInfo();
            info.flags |= AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS
                | AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS
                | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS;
            u.setServiceInfo(info);
        } catch (RuntimeException e) {
            // Registered but unusable: never leave it attached.
            try {
                disconnect(u);
                removedInConnect = true;
            } catch (RuntimeException ignored) {
                // the setServiceInfo failure is what UiTree reports
            }
            throw e;
        }
        ua = u;
    }

    /** {@code IllegalStateException: UiAutomationService ... already registered!}, directly or as the cause. */
    static boolean inUse(Throwable e) {
        // Read to classify only; never logged or passed on (it could name the other tool).
        Throwable t = e;
        for (int depth = 0; t != null && depth < 2; depth++, t = t.getCause()) {
            if (t instanceof IllegalStateException && t.getMessage() != null
                    && t.getMessage().contains("already registered")) {
                return true;
            }
        }
        return false;
    }

    @Override
    public List<UiTree.Win> windows(int display) {
        UiAutomation u = ua;
        if (u == null) {
            throw new IllegalStateException("not connected");
        }
        SparseArray<List<AccessibilityWindowInfo>> all = u.getWindowsOnAllDisplays();
        List<AccessibilityWindowInfo> ws = all == null ? null : all.get(display);
        if (ws == null || ws.isEmpty()) {
            return Collections.emptyList();
        }
        List<UiTree.Win> out = new ArrayList<>(ws.size());
        for (AccessibilityWindowInfo w : ws) {
            out.add(() -> {
                AccessibilityNodeInfo root = w.getRoot();
                return root == null ? null : new DeviceNode(root);
            });
        }
        return out;
    }

    /**
     * Quits the refused UiAutomation's {@code mRemoteCallbackThread} by reflection (the platform's
     * own field), so no live thread is left per refusal. Best effort: a missing or blocked field
     * throws, and {@link UiTree} logs the class only (its 1 s cool-down then bounds the leak).
     */
    @Override
    public void stopRefused() throws ReflectiveOperationException {
        UiAutomation u = refused;
        refused = null;
        if (u == null) {
            return;
        }
        Field f = UiAutomation.class.getDeclaredField("mRemoteCallbackThread");
        f.setAccessible(true);
        Object t = f.get(u);
        if (t instanceof HandlerThread) {
            ((HandlerThread) t).quit();
        }
    }

    @Override
    public boolean disconnect() {
        UiAutomation h = half;
        half = null;
        boolean removed = removedInConnect;
        removedInConnect = false;
        if (h != null) {
            // Half-connected: it may never have registered ("Cannot call disconnect() while
            // connecting"), so whatever this throws is expected and dropped. Returning normally
            // means the platform's connection really unregistered it (a bind timeout).
            try {
                disconnect(h);
                removed = true;
            } catch (Throwable ignored) {
                // nothing more to do; the registration, if any, dies with the process
            }
        }
        UiAutomation u = ua;
        ua = null;
        if (u != null) {
            disconnect(u);
            removed = true;
        }
        return removed;
    }

    private static void disconnect(UiAutomation u) {
        try {
            Method m = UiAutomation.class.getMethod("disconnect");
            m.setAccessible(true);
            m.invoke(u);
        } catch (ReflectiveOperationException e) {
            Throwable cause = e instanceof InvocationTargetException && e.getCause() != null ? e.getCause() : e;
            throw new IllegalStateException("disconnect failed: " + cause.getClass().getName());
        }
    }

    private static final class DeviceNode implements UiTree.Node {
        private final AccessibilityNodeInfo n;

        DeviceNode(AccessibilityNodeInfo n) {
            this.n = n;
        }

        @Override
        public String cls() {
            CharSequence c = n.getClassName();
            return c == null ? null : c.toString();
        }

        @Override
        public CharSequence text() {
            return n.getText();
        }

        @Override
        public CharSequence desc() {
            return n.getContentDescription();
        }

        @Override
        public String res() {
            return n.getViewIdResourceName();
        }

        @Override
        public int[] bounds() {
            Rect r = new Rect();
            n.getBoundsInScreen(r);
            return new int[] {r.left, r.top, r.right, r.bottom};
        }

        @Override
        public String flags() {
            StringBuilder f = new StringBuilder(10);
            if (n.isClickable()) {
                f.append('c');
            }
            if (n.isLongClickable()) {
                f.append('l');
            }
            if (n.isFocusable()) {
                f.append('f');
            }
            if (n.isFocused()) {
                f.append('F');
            }
            if (n.isEditable()) {
                f.append('e');
            }
            if (n.isChecked()) {
                f.append('k');
            }
            if (n.isEnabled()) {
                f.append('n');
            }
            if (n.isScrollable()) {
                f.append('s');
            }
            if (n.isSelected()) {
                f.append('S');
            }
            if (n.isPassword()) {
                f.append('p');
            }
            return f.toString();
        }

        @Override
        public int childCount() {
            return n.getChildCount();
        }

        @Override
        public UiTree.Node child(int i) {
            AccessibilityNodeInfo c = n.getChild(i);
            return c == null ? null : new DeviceNode(c);
        }

        @Override
        @SuppressWarnings("deprecation")
        public void recycle() {
            n.recycle();
        }

        @Override
        public UiTree.Node inputFocus() {
            // Within this node's own window: the view with input focus there, whether or not
            // the window or its display has the phone's focus (Lantern displays are OWN_FOCUS).
            AccessibilityNodeInfo f = n.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
            return f == null ? null : new DeviceNode(f);
        }

        @Override
        public boolean showingHint() {
            return n.isShowingHintText();
        }

        @Override
        public boolean setText(String text) {
            Bundle args = new Bundle();
            args.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text);
            return n.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args);
        }

        @Override
        public boolean setSelection(int start, int end) {
            Bundle args = new Bundle();
            args.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, start);
            args.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, end);
            return n.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, args);
        }

        @Override
        public boolean refresh() {
            return n.refresh();
        }
    }
}
