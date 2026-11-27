package dev.lantern.helper;

import android.os.Build;

/** Helper entry point, run as the adb shell user via {@code app_process}. */
public final class Main {
    private Main() {
    }

    public static void main(String[] args) {
        String cmd = args.length > 0 ? args[0] : "";
        switch (cmd) {
            case "--version":
                System.out.println("lantern-helper " + Proto.VERSION + " sdk=" + Build.VERSION.SDK_INT);
                return;
            case "--ping":
                System.out.println("pong");
                return;
            case "--forget":
                if (args.length != 1) {
                    break;
                }
                System.exit(forget());
                return;
            case "--session-test":
                if (args.length != 2) {
                    break;
                }
                System.exit(sessionTest(Long.parseLong(args[1])));
                return;
            case "--display-test":
                if (args.length == 3 && args[2].equals("--recreate")) {
                    Encoder.forceRecreate = true; // measure the fallback resize path
                } else if (args.length != 2) {
                    break;
                }
                System.exit(displayTest(args[1]));
                return;
            case "serve":
                if (args.length != 3 || !args[2].matches("[0-9a-f]{32}")) {
                    break;
                }
                System.exit(serve(args[1], args[2]));
                return;
            default:
                break;
        }
        System.err.println("usage: dev.lantern.helper.Main serve <socket-name> <token: 32 hex>"
            + " | --version | --ping | --forget | --session-test <seconds> | --display-test <pkg> [--recreate]");
        System.exit(2);
    }

    /**
     * Undo-setup: restores a journal an earlier session left behind (only settings still holding
     * Lantern's value), then deletes it and Lantern's jars and APKs from {@code /data/local/tmp}.
     * Prints {@code forgot journal=<restored|none>}; exits 1 (journal kept) if the restore fails.
     */
    static int forget() {
        try {
            System.out.println(Cleanup.forget(JournalStore.device(Droid::log), new ShellSettings(),
                new java.io.File(JournalStore.PATH).getParentFile(), Droid::log));
            return 0;
        } catch (RuntimeException e) {
            System.err.println("forget failed: " + e);
            return 1;
        }
    }

    /** A helper nobody connects to must not linger. */
    static final long ACCEPT_TIMEOUT_MS = 30_000;

    /**
     * Serves exactly one lanternd connection on the abstract socket {@code name}. After a valid Hello
     * it starts Cleanup and the Session (so an unauthenticated client changes nothing), runs the
     * {@link Router} until EOF/Bye/error, then closes everything and exits 0.
     */
    private static int serve(String name, String token) {
        Droid.prepare();
        Droid.log("serve: socket=" + name + " pid=" + Droid.pid());
        final android.net.LocalSocket client;
        final boolean[] accepted = {false};
        try (android.net.LocalServerSocket server = new android.net.LocalServerSocket(name)) {
            Thread watchdog = new Thread(() -> {
                try {
                    Thread.sleep(ACCEPT_TIMEOUT_MS);
                } catch (InterruptedException e) {
                    return;
                }
                synchronized (accepted) {
                    if (!accepted[0]) {
                        Droid.log("serve: no client after " + ACCEPT_TIMEOUT_MS + " ms, exiting");
                        System.exit(3);
                    }
                }
            }, "lantern-accept-watchdog");
            watchdog.setDaemon(true);
            watchdog.start();
            System.out.println("listening " + name);
            System.out.flush();
            client = server.accept();
            synchronized (accepted) {
                accepted[0] = true;
            }
            watchdog.interrupt();
        } catch (java.io.IOException e) {
            Droid.log("serve: listen/accept on " + name + " failed: " + e);
            System.err.println("serve: " + e);
            return 1;
        }
        Droid.log("serve: client connected");
        try {
            java.io.DataInputStream in = new java.io.DataInputStream(
                new java.io.BufferedInputStream(client.getInputStream(), 1 << 16));
            java.io.DataOutputStream out = new java.io.DataOutputStream(
                new java.io.BufferedOutputStream(client.getOutputStream(), 1 << 16));
            final Router[] routerRef = {null};
            final Runnable[] linkRef = {null};
            final CompanionLink[] companionRef = {null};
            final boolean[] linked = {false};
            final String[] imeFailure = {null};
            final boolean[] keyboardWanted = {true};
            // Set once the session is up: each display's IME policy follows it (AppDisplay.Policy.imePolicy).
            final java.util.concurrent.atomic.AtomicBoolean lanternIme =
                new java.util.concurrent.atomic.AtomicBoolean(false);
            // The live session (set once it started): the unlock puts its panel back off.
            final java.util.concurrent.atomic.AtomicReference<Session> liveSession =
                new java.util.concurrent.atomic.AtomicReference<>();
            // An unlock attempt is running (lantern-unlock): a second one is answered busy.
            final java.util.concurrent.atomic.AtomicBoolean unlocking =
                new java.util.concurrent.atomic.AtomicBoolean(false);
            // Window audio (design 2026-11-27-lantern-window-audio): built by the session starter
            // (after a valid hello only), closed in the finally below. One single-thread exec
            // (R1 a) and one thread factory, both lantern-audio*.
            final java.util.concurrent.atomic.AtomicReference<DeviceAudio> deviceAudio =
                new java.util.concurrent.atomic.AtomicReference<>();
            final java.util.concurrent.atomic.AtomicReference<WindowAudio> windowAudio =
                new java.util.concurrent.atomic.AtomicReference<>();
            final java.util.concurrent.ExecutorService audioExec = java.util.concurrent.Executors.newSingleThreadExecutor(r -> {
                Thread t = new Thread(r, "lantern-audio");
                t.setDaemon(true);
                return t;
            });
            final java.util.concurrent.ThreadFactory audioThreads = r -> {
                Thread t = new Thread(r, "lantern-audio-rule");
                t.setDaemon(true);
                return t;
            };
            Router router = new Router(in, out,
                (win, pkg, user, w, h, dpi, sink) -> AppDisplay.open(win, pkg, user, w, h, dpi, lanternIme.get(), sink),
                new Input(), Control.CODEC, token,
                () -> {
                    // After a valid hello only: an unauthenticated client never reaches the companion.
                    linked[0] = linkCompanion(routerRef, linkRef, companionRef);
                    // With the companion linked, the session also enables and selects the Lantern
                    // keyboard (journaled: restored at the end, by Cleanup, or by its watchdog). If
                    // that fails, the session goes on with STAY_ON only (Ruling 15); the link stays
                    // open for the catalogue. Each attempt spawns its own Cleanup guard. With the
                    // keyboard off in Lantern's settings (hello.keyboard=false) it is STAY_ON only
                    // from the start: no keyboard setting is touched and no ime_prev is sent.
                    keyboardWanted[0] = routerRef[0].keyboardWanted();
                    if (!keyboardWanted[0]) {
                        Droid.log("serve: keyboard off in Lantern settings, session without the Lantern keyboard");
                    }
                    // hello.screen_off=false (the default setting): the phone's own screen stays on.
                    final boolean screenOff = routerRef[0].screenOffWanted();
                    if (!screenOff) {
                        Droid.log("serve: screen off disabled in Lantern settings, panel stays on");
                    }
                    ImeSetup.Started started;
                    try {
                        started = ImeSetup.start(linked[0] && keyboardWanted[0], changes -> Session.start(new ShellSettings(),
                            new DevicePower(), Cleanup.spawnGuard(Droid::log, screenOff), JournalStore.device(Droid::log),
                            changes, screenOff), Droid::log);
                    } catch (RuntimeException e) {
                        closeLink(linkRef[0]);
                        throw e;
                    }
                    Session session = started.session;
                    liveSession.set(session);
                    imeFailure[0] = started.imeFailure;
                    lanternIme.set(started.imeSelected);
                    if (started.imeSelected) {
                        companionRef[0].setPrevIme(ImeSetup.prevIme(session.journal()));
                    }
                    startAudio(routerRef[0], deviceAudio, windowAudio, audioExec, audioThreads);
                    return () -> {
                        try {
                            session.close();
                        } finally {
                            closeLink(linkRef[0]);
                        }
                    };
                },
                () -> {
                    // shutdown first: close() alone may not wake a thread blocked in write.
                    try {
                        client.shutdownInput();
                    } catch (java.io.IOException | RuntimeException ignored) {
                        // already closed
                    }
                    try {
                        client.shutdownOutput();
                    } catch (java.io.IOException | RuntimeException ignored) {
                        // already closed
                    }
                    client.close();
                },
                Droid::log);
            routerRef[0] = router;
            java.util.concurrent.ExecutorService imeSender = ImeSetup.Relay.executor(ImeSetup.RELAY_QUEUE);
            // Logs (never the text) when another keyboard was selected mid-session (field finding 2).
            java.util.concurrent.ExecutorService kbdCheckExec = KeyboardCheck.executor();
            KeyboardCheck keyboardCheck = new KeyboardCheck(
                () -> new ShellSettings().get(Journal.IME_NS, Journal.IME_KEY),
                () -> System.nanoTime() / 1_000_000, Droid::log, kbdCheckExec);
            ImeSetup.Relay ime = new ImeSetup.Relay(m -> {
                CompanionLink l = companionRef[0];
                return l != null && l.send(m);
            }, lanternIme::get, keyboardCheck::onIme, Droid::log, imeSender);
            // Clipboard sync (Task 9): phone copies go to lanternd as clip{text} on stream 0, the
            // PC's clip{text} lands on the phone, each without echoing the other's text back.
            PhoneClipboard phoneClip = new PhoneClipboard(Droid::log);
            // The PIN lock (Plan 4a): while the phone is locked a PC copy is held until unlock, and
            // locked{reason} tells lanternd once per stretch (LockWatch).
            LockState lockState = LockState.device(Droid::log);
            LockWatch lockWatch = new LockWatch(lockState, router::sendSession, Droid::log, LockWatch.POLL_MS);
            ClipSync clipSync = new ClipSync(text -> {
                Droid.log("clip: phone copy (" + text.length() + " chars) sent to the PC");
                router.sendSession(Msg.of("clip").put("text", text));
            }, phoneClip::write, phoneClip::writeHeld, lockState, lockWatch::onLocked);
            lockWatch.onUnlocked = () -> phoneClip.post(clipSync::unlocked);
            lockWatch.onClosed = clipSync::dropHeld;
            // Agents' clipboard read and write (Plan 8b), on lantern-clip in order with the
            // listener: a fresh lock read first, nothing written or held while locked, and the
            // write's own listener fire is not sent to the PC (ClipSync's one-shot agent echo).
            AgentClip agentClip = new AgentClip(phoneClip, lockState, lockWatch::onLocked, clipSync,
                router::sendSession, Droid::log, android.os.SystemClock::elapsedRealtime);
            // Notifications (Plan 6): a click on the PC (notif_open) starts the companion's
            // trampoline on the window's display, off the control thread, only while the hello
            // wants notifications, the verified companion link is up and that display still
            // belongs to an open window (re-checked right before the start).
            java.util.concurrent.ExecutorService notifOpenExec = NotifRelay.Opener.executor(NotifRelay.OPEN_QUEUE);
            NotifRelay.Opener notifOpener = new NotifRelay.Opener(router::notificationsWanted, () -> {
                CompanionLink l = companionRef[0];
                return l != null && l.alive();
            }, router::displayOpen, DeviceTrampoline::start, notifOpenExec, Droid::log);
            // Element trees (Plan 8a) and agents' type_text (amendment 21): through UiAutomation on
            // lantern-ui, one at a time, attached only while requests come in (detached 2 s after
            // the last one).
            java.util.concurrent.ScheduledExecutorService uiExec =
                java.util.concurrent.Executors.newSingleThreadScheduledExecutor(r -> {
                    Thread t = new Thread(r, "lantern-ui");
                    t.setDaemon(true);
                    return t;
                });
            UiTree uiTree = new UiTree(new DeviceUiSource(), router::sendSession,
                android.os.SystemClock::elapsedRealtime, uiExec, Droid::log);
            router.setExtras(new Router.Extras() {
                @Override
                public void ime(int display, String op, String text) {
                    ime.ime(display, op, text);
                }

                @Override
                public void clip(String text) {
                    // On lantern-clip: the lock check runs dumpsys, which must not stall input.
                    phoneClip.post(() -> clipSync.fromHost(text));
                }

                @Override
                public void unlock(char[] pin) {
                    // Off the control thread: the attempt takes seconds. One at a time.
                    if (!unlocking.compareAndSet(false, true)) {
                        java.util.Arrays.fill(pin, '\0');
                        sendUnlockResult(router, new Unlocker.Result(false, "busy"));
                        return;
                    }
                    try {
                        Thread t = new Thread(() -> {
                            try {
                                Unlocker.Result r;
                                try {
                                    r = unlockOnce(lockState, liveSession.get(), pin);
                                } catch (Throwable e) {
                                    // Any Error too: lanternd always gets an answer. The
                                    // Unlocker's finally has already restored the panel.
                                    Droid.log("unlock: failed (" + e.getClass().getName() + ")");
                                    r = new Unlocker.Result(false, "unlock failed");
                                } finally {
                                    java.util.Arrays.fill(pin, '\0');
                                }
                                if (r.ok) {
                                    // A read of unlocked: end the stretch now (unlocked once, the
                                    // held PC copy written once) rather than at the next poll.
                                    try {
                                        lockWatch.unlockConfirmed();
                                    } catch (Throwable e) {
                                        Droid.log("unlock: confirm failed (" + e.getClass().getName() + ")");
                                    }
                                }
                                sendUnlockResult(router, r);
                            } finally {
                                java.util.Arrays.fill(pin, '\0');
                                unlocking.set(false);
                            }
                        }, "lantern-unlock");
                        t.setDaemon(true);
                        t.start();
                    } catch (RuntimeException | OutOfMemoryError e) {
                        java.util.Arrays.fill(pin, '\0');
                        unlocking.set(false);
                        Droid.log("unlock: could not start (" + e.getClass().getName() + ")");
                        sendUnlockResult(router, new Unlocker.Result(false, "unlock failed"));
                    }
                }

                @Override
                public void openFailed(int win) {
                    if (lockState.locked()) {
                        lockWatch.onLocked("open");
                    }
                }

                @Override
                public void notifOpen(int display, String key) {
                    notifOpener.open(display, key);
                }

                @Override
                public void uiTree(long id, int win, int display, int w, int h) {
                    uiTree.request(id, win, display, w, h);
                }

                @Override
                public void uiType(long id, int win, int display, String text) {
                    // An agent's type_text (amendment 21): the same connection and queue.
                    uiTree.type(id, win, display, text);
                }

                @Override
                public void lockQuery(long id) {
                    // dumpsys off the control thread. A sure locked read sends locked{agent}
                    // inside query, before this lock_state.
                    phoneClip.post(() -> {
                        Boolean r = lockWatch.query("agent");
                        String state = r == null ? "unknown" : r ? "locked" : "unlocked";
                        Droid.log("lock: agent query: " + state);
                        router.sendSession(Msg.of("lock_state").put("id", id).put("state", state));
                    });
                }

                @Override
                public void clipRead(long id) {
                    phoneClip.post(() -> agentClip.read(id));
                }

                @Override
                public void clipWrite(long id, String text) {
                    // Receipt time on the control thread: a write that waits over
                    // AgentClip.WRITE_STALE_MS on lantern-clip sets nothing (ruling P1).
                    long at = android.os.SystemClock.elapsedRealtime();
                    phoneClip.post(() -> agentClip.write(id, text, at));
                }

                // Window audio: each hook returns at once (WindowAudio hands the work to its exec).
                @Override
                public void windowOpened(int win, String pkg, int user, boolean sound, boolean mic) {
                    WindowAudio a = windowAudio.get();
                    if (a != null) {
                        a.open(win, pkg, user, sound, mic);
                    }
                }

                @Override
                public void windowClosed(int win) {
                    WindowAudio a = windowAudio.get();
                    if (a != null) {
                        a.close(win);
                    }
                }

                @Override
                public void audio(int win, AudioBlock block) {
                    WindowAudio a = windowAudio.get();
                    if (a != null) {
                        a.micIn(win, block);
                    }
                }
            });
            router.setLabels((pkg, user) -> {
                CompanionLink l = companionRef[0];
                return l == null ? null : l.label(pkg, user);
            });
            router.setOnSessionUp(() -> {
                router.sendSession(ImeSetup.companionState(linked[0], imeFailure[0], keyboardWanted[0]));
                // Only now (after the hello reply) is the catalogue asked for, so it goes straight
                // to lanternd instead of piling up in the router's pre-session buffer. A companion
                // that links later is asked right after its own hello.
                CompanionLink l = companionRef[0];
                if (l != null) {
                    l.startSync();
                }
                // Notifications: off in Lantern's settings or no companion yet is said at once.
                // Otherwise (and for a companion that links after the connect wait) the
                // companion's notif_ready, sent in answer to notif_sync, decides. Only from here,
                // after the hello reply, so nothing of them waits in the pre-session buffer. The
                // keyboard-less fallback session is the same: notifications need only the link.
                // startNotifs says whether a link is up as it starts them: one lost after the
                // connect wait is "companion unavailable" too. A later loss is said by the link
                // itself, and a later link's notif_ready says ready again (R12).
                boolean notifs = router.notificationsWanted();
                boolean notifLinked = notifs && l != null && l.startNotifs();
                Msg notifState = NotifRelay.sessionUpState(notifs, notifLinked);
                if (notifState != null) {
                    router.sendSession(notifState);
                }
                if (!notifs) {
                    Droid.log("serve: notifications off in Lantern settings");
                }
                // Only changes sync: nothing is pushed at session start.
                phoneClip.start(clipSync);
                // A PIN-locked phone asks for its PIN now rather than at the first copy or open.
                // On lantern-clip, so dumpsys never runs on the control thread.
                phoneClip.post(() -> lockWatch.checkNow("session"));
            });
            try {
                router.run();
            } finally {
                // First: waiting reads answered session_ended, the UiAutomation detached now (or by
                // the running read as it ends; the executor lets it finish).
                uiTree.close();
                // Every audio rule released (within WindowAudio.CLOSE_MS), then the audio looper
                // ends: a late registration then never meets a quit looper (R1 f).
                closeWindowAudio(windowAudio.get());
                closeDeviceAudio(deviceAudio.get());
                audioExec.shutdownNow();
                uiExec.shutdown();
                lockWatch.close();
                notifOpenExec.shutdownNow();
                imeSender.shutdownNow();
                kbdCheckExec.shutdownNow();
                phoneClip.close();
            }
        } catch (java.io.IOException e) {
            Droid.log("serve: " + e);
            return 1;
        } finally {
            try {
                client.close();
            } catch (java.io.IOException ignored) {
                // done anyway
            }
        }
        Droid.log("serve: exit");
        return 0;
    }

    /**
     * One unlock attempt (on {@code lantern-unlock}) against display 0. The panel goes back off
     * afterwards only through the live session, so a session closing meanwhile keeps its panel on.
     * Without a live session (none started yet) nothing is touched: {@code panelWasOff} is false.
     * A failing injection is {@code unlock failed}; only its class is logged (never the PIN).
     */
    private static Unlocker.Result unlockOnce(LockState lockState, Session session, char[] pin) {
        Power panel = new Power() {
            @Override
            public void wake() {
                throw new UnsupportedOperationException("the unlock wakes with KEYCODE_WAKEUP on display 0");
            }

            @Override
            public void setPanel(boolean on) {
                if (!on && session != null) {
                    session.panelOffAgain();
                }
            }
        };
        boolean panelWasOff = session != null && session.panelOff();
        try {
            return new Unlocker(lockState, panel, new Input.DisplayKeys(), FocusProbe.device(), android.os.SystemClock::sleep,
                panelWasOff, Droid::log).unlock(pin);
        } catch (RuntimeException e) {
            Droid.log("unlock: failed (" + e.getClass().getName() + ")");
            return new Unlocker.Result(false, "unlock failed");
        }
    }

    /**
     * Builds the session's window audio: {@link DeviceAudio}, wrapped in {@link WindowAudio.Capped}
     * when the test seam's cap file says so (read once, here; absent or unreadable is no cap,
     * D2). A {@link DeviceAudio} that cannot be built leaves every window {@code unavailable}
     * through {@link WindowAudio.Broken}, logged by class once; the session never fails for it.
     */
    private static void startAudio(Router router, java.util.concurrent.atomic.AtomicReference<DeviceAudio> dev,
            java.util.concurrent.atomic.AtomicReference<WindowAudio> win, java.util.concurrent.ExecutorService exec,
            java.util.concurrent.ThreadFactory threads) {
        WindowAudio.Backend backend;
        try {
            DeviceAudio d = new DeviceAudio(Droid::log);
            dev.set(d);
            backend = d;
        } catch (RuntimeException | LinkageError e) {
            Droid.log("audio: unavailable (" + WindowAudio.name(e) + ")");
            backend = new WindowAudio.Broken(e);
        }
        if (!(backend instanceof WindowAudio.Broken)) {
            int cap = readAudioCap();
            if (cap > 0) {
                Droid.log("audio: test cap of " + cap + " uids");
                backend = new WindowAudio.Capped(backend, cap);
            }
        }
        win.set(new WindowAudio(backend, new WindowAudio.Out() {
            @Override
            public void sound(int w, long ptsUs, byte[] samples, int len) {
                router.sendAudio(w, ptsUs, samples, len);
            }

            @Override
            public void send(int w, Msg m) {
                router.sendWindow(w, m);
            }
        }, exec, threads, Droid::log));
    }

    /** The cap file's value (Decision 11): {@code 1}..{@code 5}; absent, unreadable or anything else is 0. */
    static int readAudioCap() {
        java.io.File f = new java.io.File(WindowAudio.Capped.CAP_FILE);
        if (!f.isFile() || f.length() > 64) {
            return 0;
        }
        try (java.io.FileInputStream in = new java.io.FileInputStream(f)) {
            byte[] b = new byte[64];
            int n = Math.max(in.read(b), 0);
            return WindowAudio.Capped.parseCap(new String(b, 0, n, java.nio.charset.StandardCharsets.US_ASCII));
        } catch (java.io.IOException | RuntimeException e) {
            return 0;
        }
    }

    private static void closeWindowAudio(WindowAudio a) {
        if (a != null) {
            try {
                a.close();
            } catch (RuntimeException e) {
                Droid.log("audio: close failed (" + WindowAudio.name(e) + ")");
            }
        }
    }

    private static void closeDeviceAudio(DeviceAudio d) {
        if (d != null) {
            try {
                d.close();
            } catch (RuntimeException e) {
                Droid.log("audio: device close failed (" + WindowAudio.name(e) + ")");
            }
        }
    }

    /** {@code unlock_result{ok, reason?}}: reason omitted when absent (a plain success). */
    private static void sendUnlockResult(Router router, Unlocker.Result r) {
        Msg m = Msg.of("unlock_result").put("ok", r.ok);
        if (r.reason != null) {
            m.put("reason", r.reason);
        }
        router.sendSession(m);
    }

    /** How long a session start waits for the companion to link. */
    static final long COMPANION_CONNECT_MS = 3000;

    /**
     * Hands a pipe pair to the companion's provider and waits up to {@link #COMPANION_CONNECT_MS}
     * for its authenticated hello (false at once if the companion is not installed).
     * Its catalogue messages go to lanternd on stream 0. Never throws: without the companion the
     * session goes on.
     */
    private static boolean linkCompanion(Router[] routerRef, Runnable[] closeRef, CompanionLink[] linkRef) {
        try {
            HandoffListener listener = new HandoffListener();
            DeviceCompanion.Handoff handoff = new DeviceCompanion.Handoff(listener);
            // The link codec also reads the link-only types (notif_ready).
            java.util.function.Consumer<Msg> toDaemon = m -> {
                Router r = routerRef[0];
                if (r != null) {
                    r.sendSession(m);
                }
            };
            CompanionLink link = new CompanionLink(listener, handoff, Control.codec(Msg.LINK_TYPES),
                DeviceCompanion.hex(16), toDaemon, Droid::log, DeviceUsers::managed);
            linkRef[0] = link;
            closeRef[0] = () -> {
                link.close();
                handoff.close();
            };
            long t0 = android.os.SystemClock.elapsedRealtime();
            boolean ok = link.connect(COMPANION_CONNECT_MS);
            Droid.log("serve: companion " + (ok ? "linked" : "unavailable") + " after "
                + (android.os.SystemClock.elapsedRealtime() - t0) + " ms");
            return ok;
        } catch (RuntimeException e) {
            Droid.log("serve: companion link setup failed: " + e);
            return false;
        }
    }

    private static void closeLink(Runnable close) {
        if (close != null) {
            try {
                close.run();
            } catch (RuntimeException e) {
                Droid.log("serve: companion link close failed: " + e);
            }
        }
    }

    /** Starts a session, holds it for {@code seconds}, closes it. Prints {@code pid=N} for kill tests. */
    private static int sessionTest(long seconds) {
        Droid.prepare();
        System.out.println("pid=" + Droid.pid());
        System.out.flush();
        Droid.log("session-test start pid=" + Droid.pid() + " seconds=" + seconds);
        try (Session s = Session.start(new ShellSettings(), new DevicePower(), Cleanup.spawnGuard(Droid::log),
                JournalStore.device(Droid::log))) {
            Droid.log("session started, journal=" + s.journal().toJson());
            System.out.println("session started");
            System.out.flush();
            Thread.sleep(seconds * 1000);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        } catch (RuntimeException e) {
            Droid.log("session-test failed: " + e);
            e.printStackTrace();
            return 1;
        }
        Droid.log("session closed");
        System.out.println("session closed");
        return 0;
    }

    static final String DISPLAY_TEST_OUT = "/data/local/tmp/lantern-display-test.h265";
    /** First ~2 s of the same capture: the host decoder fixture (Task 8). */
    static final String DISPLAY_TEST_HEAD = "/data/local/tmp/lantern-display-test-2s.h265";
    static final long HEAD_US = 2_000_000;

    /**
     * Opens {@code pkg} at 1280x800/160, records 8 s, then 1000x1000, 800x1280 and 1280x800 for 2 s
     * each, then closes. Raw Annex-B packets go to {@link #DISPLAY_TEST_OUT}. Polls taskVanished every
     * 250 ms and stops early with {@code app_exited} if the app quits. No Session: the panel stays on.
     */
    private static int displayTest(String pkg) {
        Droid.prepare();
        final long[] firstPts = {-1};
        final long[] packets = {0};
        final boolean[] headOpen = {true};
        try (java.io.FileOutputStream out = new java.io.FileOutputStream(DISPLAY_TEST_OUT);
             java.io.FileOutputStream head = new java.io.FileOutputStream(DISPLAY_TEST_HEAD)) {
            byte[][] buf = {new byte[1 << 16]};
            VideoSink sink = (win, ptsUs, config, key, data) -> {
                int n = data.remaining();
                if (buf[0].length < n) {
                    buf[0] = new byte[n];
                }
                data.get(buf[0], 0, n);
                if (!config && firstPts[0] < 0) {
                    firstPts[0] = ptsUs;
                }
                try {
                    out.write(buf[0], 0, n);
                    if (!config && ptsUs - firstPts[0] >= HEAD_US) {
                        headOpen[0] = false;
                    }
                    if (headOpen[0]) {
                        head.write(buf[0], 0, n);
                    }
                } catch (java.io.IOException e) {
                    throw new java.io.UncheckedIOException(e);
                }
                packets[0]++;
            };
            long t0 = android.os.SystemClock.elapsedRealtime();
            try (AppDisplay d = AppDisplay.open(1, pkg, 0, 1280, 800, 160, false, sink)) {
                d.setResizeListener((win, w, h) -> Droid.log("listener Resized win=" + win + " " + w + "x" + h));
                d.setStreamListener((win, reason) -> System.out.println("stream_failed win=" + win + " " + reason));
                System.out.println("display=" + d.displayId() + " task=" + d.taskId()
                    + " open_ms=" + (android.os.SystemClock.elapsedRealtime() - t0));
                System.out.flush();
                int[][] steps = {{1280, 800, 8000}, {1000, 1000, 2000}, {800, 1280, 2000}, {1280, 800, 2000}};
                for (int i = 0; i < steps.length; i++) {
                    if (i > 0) {
                        d.resize(steps[i][0], steps[i][1], 160);
                        System.out.println("resized " + steps[i][0] + "x" + steps[i][1]);
                    }
                    long end = android.os.SystemClock.elapsedRealtime() + steps[i][2];
                    while (android.os.SystemClock.elapsedRealtime() < end) {
                        Thread.sleep(250);
                        if (d.taskVanished()) {
                            String msg = "app_exited win=1 task=" + d.taskId() + " elapsed_ms="
                                + android.os.SystemClock.elapsedRealtime();
                            Droid.log(msg);
                            System.out.println(msg);
                            return 0;
                        }
                    }
                }
            }
        } catch (Exception e) {
            Droid.log("display-test failed: " + e);
            e.printStackTrace();
            return 1;
        } finally {
            System.out.println("packets=" + packets[0]);
        }
        return 0;
    }
}
