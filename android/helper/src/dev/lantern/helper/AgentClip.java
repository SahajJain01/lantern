package dev.lantern.helper;

import java.util.function.Consumer;
import java.util.function.LongSupplier;

/**
 * An agent's fresh read and write of the phone's clipboard ({@code clip_read}, {@code clip_write};
 * Plan 8b). Each call reads the lock first: on a PIN-locked phone Android returns null for every
 * clipboard read, so a sure locked read is answered {@code locked} (and opens the locked stretch
 * through {@code onLocked}); nothing is written or held for later. A write arms {@link ClipSync}'s
 * one-shot agent echo before it sets the clip, so the phone listener's fire for it is not sent to
 * the PC. Pure (the device side is {@link PhoneClipboard}); both calls run on the caller's thread
 * ({@code lantern-clip} on the device) and send exactly one {@code clip_result{id, ...}}.
 *
 * <p>Never logs or quotes clipboard text or an exception's message: logs name sizes, and errors
 * are fixed strings plus at most an exception's class name.
 */
final class AgentClip {
    /** Whether a clip the phone marks sensitive is returned to the agent (with {@code sensitive:true}). */
    static final boolean RETURN_SENSITIVE = true;

    /**
     * A {@code clip_write} that would start more than this long after its receipt sets nothing and
     * is answered {@code stale} (ruling P1, as 8a's {@code ui_type}): he may be using the phone by
     * then, and lanternd's pause check is that old.
     */
    static final long WRITE_STALE_MS = 5_000;

    /** {@code stale}'s error. Quotes nothing. */
    static final String STALE_WRITE = "the write waited too long behind other clipboard work; nothing was set";

    /** The phone's clipboard (the device's {@link PhoneClipboard}, or a test fake). */
    interface Board {
        /** The primary clip; null when the clipboard is empty or the system returned no clip. */
        Snapshot read() throws Exception;

        /** Sets a plain-text primary clip. */
        void set(String text) throws Exception;
    }

    /** One read of the primary clip. */
    static final class Snapshot {
        /** The first item's text; null for a clip without text. */
        final String text;
        /** The clip's {@code android.content.extra.IS_SENSITIVE}. */
        final boolean sensitive;

        Snapshot(String text, boolean sensitive) {
            this.text = text;
            this.sensitive = sensitive;
        }
    }

    private final Board board;
    private final LockState lock;
    private final Consumer<String> onLocked;
    private final ClipSync sync;
    private final Consumer<Msg> send;
    private final Consumer<String> log;
    private final LongSupplier clock;

    /**
     * @param onLocked {@code lockWatch::onLocked}, told {@code "clipboard"} on a sure locked read
     * @param send {@code router::sendSession}
     */
    AgentClip(Board board, LockState lock, Consumer<String> onLocked, ClipSync sync, Consumer<Msg> send,
            Consumer<String> log) {
        this(board, lock, onLocked, sync, send, log, () -> System.nanoTime() / 1_000_000);
    }

    /** @param clock milliseconds on a monotonic clock, the one {@link #write(long, String, long)}'s receipt uses */
    AgentClip(Board board, LockState lock, Consumer<String> onLocked, ClipSync sync, Consumer<Msg> send,
            Consumer<String> log, LongSupplier clock) {
        this.board = board;
        this.lock = lock;
        this.onLocked = onLocked;
        this.sync = sync;
        this.send = send;
        this.log = log;
        this.clock = clock;
    }

    /** {@code clip_read{id}}: answers the clipboard's text, or why it can't. */
    void read(long id) {
        Boolean locked = lock.read();
        if (Boolean.TRUE.equals(locked)) {
            onLocked.accept("clipboard");
            log.accept("clip: agent read: locked");
            fail(id, "locked", "phone locked");
            return;
        }
        Snapshot s;
        try {
            s = board.read();
        } catch (Exception e) {
            String cls = e.getClass().getName();
            log.accept("clip: agent read: failed (" + cls + ")");
            fail(id, "clip_unavailable", "the phone's clipboard could not be read (" + cls + ")");
            return;
        }
        if (s == null || s.text == null || s.text.isEmpty()) {
            if (locked == null) {
                log.accept("clip: agent read: failed (lock state unknown)");
                fail(id, "clip_unavailable", "the phone's clipboard could not be read (lock state unknown)");
                return;
            }
            log.accept("clip: agent read: " + (s != null && s.text == null ? "no text" : "empty"));
            send.accept(Msg.of("clip_result").put("id", id));
            return;
        }
        if (Router.utf8Length(s.text) > Proto.MAX_CLIP) {
            log.accept("clip: agent read: too large");
            fail(id, "too_large", "the phone's clipboard holds more than 1 MiB of text");
            return;
        }
        log.accept("clip: agent read: " + s.text.length() + " chars" + (s.sensitive ? ", sensitive" : ""));
        Msg m = Msg.of("clip_result").put("id", id);
        if (!s.sensitive || RETURN_SENSITIVE) {
            m.put("text", s.text);
        }
        if (s.sensitive) {
            m.put("sensitive", Boolean.TRUE);
        }
        send.accept(m);
    }

    /** {@code clip_write{id, text}} received just now (never stale). */
    void write(long id, String text) {
        write(id, text, clock.getAsLong());
    }

    /**
     * {@code clip_write{id, text}} received at {@code receivedAt} (this clock): sets {@code text}
     * as the phone's clip unless the phone is locked or the write is stale, checked at the start
     * and again right before the set (after the lock read).
     */
    void write(long id, String text, long receivedAt) {
        if (stale(id, receivedAt)) {
            return;
        }
        if (Boolean.TRUE.equals(lock.read())) {
            onLocked.accept("clipboard");
            log.accept("clip: agent write: locked");
            fail(id, "locked", "phone locked");
            return;
        }
        if (stale(id, receivedAt)) {
            return; // the lock read (dumpsys, up to 3 s) took it past the limit: checked right before the set
        }
        sync.agentWrites(text);
        try {
            board.set(text);
        } catch (Exception e) {
            sync.agentWriteFailed();
            String cls = e.getClass().getName();
            log.accept("clip: agent write (" + text.length() + " chars) failed (" + cls + ")");
            fail(id, "clip_unavailable", "the phone's clipboard could not be set (" + cls + ")");
            return;
        }
        log.accept("clip: agent write (" + text.length() + " chars) set on the phone");
        send.accept(Msg.of("clip_result").put("id", id));
    }

    /** Answers {@code stale} and returns true when the write is over {@link #WRITE_STALE_MS} past its receipt. */
    private boolean stale(long id, long receivedAt) {
        long waited = clock.getAsLong() - receivedAt;
        if (waited <= WRITE_STALE_MS) {
            return false;
        }
        log.accept("clip: agent write stale after waiting " + waited + " ms");
        fail(id, "stale", STALE_WRITE);
        return true;
    }

    /** {@code code} and {@code error} are fixed strings (an exception's class name at most). */
    private void fail(long id, String code, String error) {
        send.accept(Msg.of("clip_result").put("id", id).put("code", code).put("error", error));
    }
}
