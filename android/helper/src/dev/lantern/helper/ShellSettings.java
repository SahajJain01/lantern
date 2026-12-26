package dev.lantern.helper;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;

/**
 * {@link SettingsBackend} over the {@code settings} command (the shell uid may write global).
 * Absence is detected via {@code settings list} membership, since {@code settings get} prints
 * {@code null} for both an absent key and a literal "null" value.
 */
final class ShellSettings implements SettingsBackend {
    @Override
    public String get(String ns, String key) {
        String prefix = key + "=";
        boolean present = false;
        for (String line : run("settings", "list", ns).split("\n")) {
            if (line.startsWith(prefix)) {
                present = true;
                break;
            }
        }
        if (!present) {
            return null;
        }
        String v = run("settings", "get", ns, key);
        return v.endsWith("\n") ? v.substring(0, v.length() - 1) : v;
    }

    @Override
    public void put(String ns, String key, String v) {
        if (v == null) {
            throw new IllegalArgumentException("put null; use delete");
        }
        run("settings", "put", ns, key, v);
    }

    @Override
    public void delete(String ns, String key) {
        run("settings", "delete", ns, key);
    }

    /** {@code ime set <id>}; an unknown or disabled IME exits non-zero (255) and throws. */
    @Override
    public void selectIme(String id) {
        if (id == null) {
            throw new IllegalArgumentException("selectIme null");
        }
        run("ime", "set", id);
    }

    /** How long {@code ime reset} may take before it is killed. */
    static final long RESET_TIMEOUT_MS = 5_000;

    /** {@code ime reset} for the current (shell's) user, killed after {@link #RESET_TIMEOUT_MS}. */
    @Override
    public void resetIme() {
        run(RESET_TIMEOUT_MS, "ime", "reset");
    }

    /** {@link #run(String...)} that kills {@code cmd} and throws after {@code timeoutMs}. */
    static String run(long timeoutMs, String... cmd) {
        Process p;
        try {
            p = new ProcessBuilder(cmd).redirectErrorStream(true).start();
            p.getOutputStream().close();
        } catch (IOException e) {
            throw new IllegalStateException(String.join(" ", cmd), e);
        }
        StringBuilder out = new StringBuilder();
        Thread reader = new Thread(() -> {
            try {
                String text = readAll(p.getInputStream());
                synchronized (out) {
                    out.append(text);
                }
            } catch (IOException ignored) {
                // Killed, or the pipe closed: whatever was read is enough for the message.
            }
        }, "shell-settings-out");
        reader.setDaemon(true);
        reader.start();
        try {
            if (!p.waitFor(timeoutMs, TimeUnit.MILLISECONDS)) {
                p.destroyForcibly();
                throw new IllegalStateException(String.join(" ", cmd) + " timed out after " + timeoutMs + " ms");
            }
            reader.join(1_000);
        } catch (InterruptedException e) {
            p.destroyForcibly();
            Thread.currentThread().interrupt();
            throw new IllegalStateException(String.join(" ", cmd) + " interrupted", e);
        }
        String text;
        synchronized (out) {
            text = out.toString();
        }
        int code = p.exitValue();
        if (code != 0) {
            throw new IllegalStateException(String.join(" ", cmd) + " exited " + code + ": " + text.trim());
        }
        return text;
    }

    private static String run(String... cmd) {
        try {
            Process p = new ProcessBuilder(cmd).redirectErrorStream(true).start();
            p.getOutputStream().close();
            String out = readAll(p.getInputStream());
            int code = p.waitFor();
            if (code != 0) {
                throw new IllegalStateException(String.join(" ", cmd) + " exited " + code + ": " + out.trim());
            }
            return out;
        } catch (IOException e) {
            throw new IllegalStateException(String.join(" ", cmd), e);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new IllegalStateException(String.join(" ", cmd) + " interrupted", e);
        }
    }

    private static String readAll(InputStream in) throws IOException {
        ByteArrayOutputStream buf = new ByteArrayOutputStream();
        byte[] b = new byte[4096];
        int n;
        while ((n = in.read(b)) != -1) {
            buf.write(b, 0, n);
        }
        return buf.toString(StandardCharsets.UTF_8.name());
    }
}
