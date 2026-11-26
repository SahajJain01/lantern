// Lantern's KWin script (item 48): a window an AI agent opened through Lantern maps without
// taking keyboard focus. KWin (focus stealing prevention "Low", the default) activates every new
// window before scripts hear of it; this script hands focus straight back to the window that had
// it, in the same KWin call, before any key can reach the agent's window.
//
// It touches only windows whose process id lanternd lists as an agent's `lantern open` (the
// `AgentPids` long poll below); every other window, Lantern's own included, is left as KWin
// placed it. lanternd loads it over org.kde.KWin /Scripting at the first agent open and unloads
// it when it stops; it writes no KWin configuration. "@LANTERN_SERVICE@" is replaced by
// lanternd's bus name when it loads the script.

var LANTERN_SERVICE = "@LANTERN_SERVICE@";
var LANTERN_PATH = "/dev/lantern/AgentFocus";
var LANTERN_INTERFACE = "dev.lantern.AgentFocus";
// lanternd answers a poll within 20 s; no answer in 30 s means it is gone (a D-Bus error never
// reaches the callback): forget its windows and ask again.
var LANTERN_WATCHDOG_MS = 30000;

// `ws` is KWin's `workspace`, `call` its `callDBus`, `newTimer` makes a QTimer. Returns the
// state (for the tests). Windows are compared by `internalId`, never by identity: KWin need not
// hand out the same wrapper object for a window each time.
function lanternAgentFocus(ws, call, newTimer) {
    function same(a, b) {
        return !!a && !!b && a.internalId === b.internalId;
    }

    var state = {
        generation: "",
        pids: {},
        known: {},
        last: ws.activeWindow,
        polls: 0
    };
    var all = ws.windowList();
    for (var i = 0; i < all.length; i++) {
        state.known[all[i].internalId] = true;
    }

    function parsePids(text) {
        var pids = {};
        String(text).split(",").forEach(function (pid) {
            if (pid !== "") {
                pids[pid] = true;
            }
        });
        return pids;
    }

    function poll() {
        var done = false;
        state.polls += 1;
        var watchdog = newTimer();
        watchdog.singleShot = true;
        watchdog.interval = LANTERN_WATCHDOG_MS;
        watchdog.timeout.connect(function () {
            if (done) {
                return;
            }
            done = true;
            state.generation = "";
            state.pids = {};
            poll();
        });
        watchdog.start();
        call(LANTERN_SERVICE, LANTERN_PATH, LANTERN_INTERFACE, "AgentPids", state.generation,
            function (generation, pids) {
                if (done) {
                    return;
                }
                done = true;
                watchdog.stop();
                state.generation = String(generation);
                state.pids = parsePids(pids);
                poll();
            });
    }

    // The window that had focus before an agent's new one. KWin activates every new window
    // before `windowAdded`: an agent's window being added never counts (its own activation is
    // the one handed back), but any other new window does: his Lantern window that took the
    // focus by mapping is the window he has, and KWin sends no second `windowActivated` when it
    // is activated again (fix 7).
    ws.windowActivated.connect(function (window) {
        if (window && !state.known[window.internalId] && state.pids[String(window.pid)]) {
            return;
        }
        state.last = window;
    });

    ws.windowRemoved.connect(function (window) {
        delete state.known[window.internalId];
        if (same(state.last, window)) {
            state.last = null;
        }
    });

    ws.windowAdded.connect(function (window) {
        state.known[window.internalId] = true;
        if (!state.pids[String(window.pid)] || !same(ws.activeWindow, window)) {
            return;
        }
        var previous = state.last;
        if (!previous || same(previous, window) || !state.known[previous.internalId]) {
            return;
        }
        ws.activeWindow = previous;
    });

    poll();
    return state;
}

if (typeof workspace !== "undefined") {
    lanternAgentFocus(workspace, callDBus, function () { return new QTimer(); });
}
if (typeof module !== "undefined") {
    module.exports = { lanternAgentFocus: lanternAgentFocus };
}
