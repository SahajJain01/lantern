//! Agent input, pure parts: the captured video size, points to the input path's normalized
//! form, gesture plans (one touch pointer, id 1), the keys that act on the whole phone, Sahaj's
//! activity per phone, and which window frames count as his input.
//!
//! Nothing here sends, logs or awaits.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lantern_proto::{Control, Frame, InputEvent, KeyAction, Kind, PointerAction};
use tokio::time::Instant;

/// `plan`'s error for a duration outside `10..=5000` ms.
pub const MS_ERROR: &str = "ms must be 10..5000";
/// `plan`'s error for a point outside the captured video.
pub const OUTSIDE_ERROR: &str = "the end point is outside the window's captured area";
/// A tap's up comes this long after its down.
pub const TAP_MS: u64 = 50;
/// A swipe moves once every this long.
pub const MOVE_EVERY_MS: u32 = 16;

/// The touch pointer every agent gesture uses.
const POINTER: u64 = 1;

/// The captured video size of a `w`×`h` display: each side aligned down to 16, never below 16
/// and never above the side itself (`DisplayHandle.videoWidth/videoHeight` with
/// `Encoder.Policy.align`, which the helper scales input by).
pub fn video_size(w: u32, h: u32) -> (u32, u32) {
    let align = |v: u32| v.min(16.max(v & !15));
    (align(w), align(h))
}

/// Window pixel `(x, y)` of a `w`×`h` display as the input path's `0..1` coordinates of the
/// captured video; `None` outside it.
pub fn to_norm(x: i32, y: i32, w: u32, h: u32) -> Option<(f32, f32)> {
    let (vw, vh) = video_size(w, h);
    let inside = |v: i32, max: u32| v >= 0 && (v as u32) < max;
    if !inside(x, vw) || !inside(y, vh) {
        return None;
    }
    Some((x as f32 / vw as f32, y as f32 / vh as f32))
}

/// An agent gesture at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    Tap,
    LongPress { ms: u32 },
    Swipe { to: (i32, i32), ms: u32 },
    Scroll { dx: i32, dy: i32 },
}

/// One input event of a gesture, `after` its start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    pub after: Duration,
    pub event: InputEvent,
}

fn pointer(action: PointerAction, (x, y): (f32, f32)) -> InputEvent {
    InputEvent::Pointer {
        action,
        id: POINTER,
        x,
        y,
        buttons: 0,
        pressure: if action == PointerAction::Up {
            0.0
        } else {
            1.0
        },
    }
}

/// The pointer cancel at `at` (normalized) that ends an agent gesture early.
pub fn cancel(at: (f32, f32)) -> InputEvent {
    pointer(PointerAction::Cancel, at)
}

fn step(ms: u64, event: InputEvent) -> Step {
    Step {
        after: Duration::from_millis(ms),
        event,
    }
}

/// The steps of gesture `g` at window pixel `at` on a display of `size`: a tap is a down and
/// an up 50 ms later; a long press holds `ms`; a swipe moves every 16 ms along the line and is
/// up at `ms`; a scroll is one scroll event.
pub fn plan(g: &Gesture, at: (i32, i32), size: (u32, u32)) -> Result<Vec<Step>, &'static str> {
    let norm = |(x, y): (i32, i32)| to_norm(x, y, size.0, size.1).ok_or(OUTSIDE_ERROR);
    let from = norm(at)?;
    let check_ms = |ms: u32| {
        if (10..=5000).contains(&ms) {
            Ok(u64::from(ms))
        } else {
            Err(MS_ERROR)
        }
    };
    Ok(match *g {
        Gesture::Tap => vec![
            step(0, pointer(PointerAction::Down, from)),
            step(TAP_MS, pointer(PointerAction::Up, from)),
        ],
        Gesture::LongPress { ms } => {
            let ms = check_ms(ms)?;
            vec![
                step(0, pointer(PointerAction::Down, from)),
                step(ms, pointer(PointerAction::Up, from)),
            ]
        }
        Gesture::Swipe { to: end, ms } => {
            let ms = check_ms(ms)?;
            let to = norm(end)?;
            let moves = (ms as u32 - 1) / MOVE_EVERY_MS;
            let mut steps = vec![step(0, pointer(PointerAction::Down, from))];
            for k in 1..=moves {
                let f = k as f32 / moves as f32;
                let at = (from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
                let at = if k == moves { to } else { at };
                let after = u64::from(k * MOVE_EVERY_MS);
                steps.push(step(after, pointer(PointerAction::Move, at)));
            }
            steps.push(step(ms, pointer(PointerAction::Up, to)));
            steps
        }
        Gesture::Scroll { dx, dy } => vec![step(
            0,
            InputEvent::Scroll {
                x: from.0,
                y: from.1,
                h: dx as f32,
                v: dy as f32,
            },
        )],
    })
}

/// A key's down and up (meta 0, repeat 0).
pub fn key_steps(keycode: u32) -> Vec<Step> {
    let key = |action| InputEvent::Key {
        action,
        keycode,
        meta: 0,
        repeat: 0,
    };
    vec![step(0, key(KeyAction::Down)), step(0, key(KeyAction::Up))]
}

/// Keys that act on the whole phone, not a window (Decision 9), and anything outside 1..=316.
pub fn key_refused(keycode: u32) -> bool {
    const REFUSED: &[u32] = &[
        3, 5, 6, 24, 25, 26, 27, 64, 65, 79, 80, 83, 84, 91, 120, 164, 176, 187, 205, 207, 208,
        209, 210, 219, 220, 221, 222, 223, 224, 231, 276, 284, 312,
    ];
    !(1..=316).contains(&keycode)
        || REFUSED.contains(&keycode)
        || (85..=90).contains(&keycode)
        || (126..=130).contains(&keycode)
        || (272..=275).contains(&keycode)
        || (280..=283).contains(&keycode)
}

/// What his window holds pressed on a phone: a pointer (by window and pointer id) or a key (by
/// window and keycode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Held {
    Pointer { win: u32, id: u64 },
    Key { win: u32, keycode: u32 },
}

impl Held {
    fn win(&self) -> u32 {
        match *self {
            Held::Pointer { win, .. } | Held::Key { win, .. } => win,
        }
    }
}

#[derive(Default)]
struct Activity {
    /// His last input per phone.
    last: HashMap<String, Instant>,
    /// Per phone, what his windows hold pressed now (F1): a still mouse button sends no
    /// frames, so "in use" cannot be only "a frame came lately".
    held: HashMap<String, HashSet<Held>>,
}

/// When Sahaj last used each phone (any of its windows), and what he holds pressed on it, by
/// serial.
#[derive(Clone, Default)]
pub struct UserActivity(Arc<Mutex<Activity>>);

impl UserActivity {
    fn state(&self) -> std::sync::MutexGuard<'_, Activity> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// His input on phone `serial` at `at` (an older time never moves it back).
    pub fn mark(&self, serial: &str, at: Instant) {
        let mut state = self.state();
        let last = state.last.entry(serial.to_owned()).or_insert(at);
        *last = (*last).max(at);
    }

    /// His input `event` from window `win` of phone `serial`: a pointer down (per pointer id)
    /// or key down is held until its up; a pointer cancel releases every pointer of `win`.
    pub fn track(&self, serial: &str, win: u32, event: &InputEvent) {
        let mut state = self.state();
        let held = state.held.entry(serial.to_owned()).or_default();
        match *event {
            InputEvent::Pointer {
                action,
                id,
                buttons,
                ..
            } => match action {
                PointerAction::Down => {
                    held.insert(Held::Pointer { win, id });
                }
                // The window sends id 0 for every mouse button, and an `Up` with the buttons
                // still down when one of a chord is released: held until the last.
                PointerAction::Up if buttons != 0 => {}
                PointerAction::Up => {
                    held.remove(&Held::Pointer { win, id });
                }
                PointerAction::Cancel => {
                    held.retain(|h| !matches!(h, Held::Pointer { win: w, .. } if *w == win));
                }
                PointerAction::Move | PointerAction::HoverMove => {}
            },
            InputEvent::Key {
                action, keycode, ..
            } => {
                let key = Held::Key { win, keycode };
                if action == KeyAction::Down {
                    held.insert(key);
                } else {
                    held.remove(&key);
                }
            }
            InputEvent::Scroll { .. } => {}
        }
        if held.is_empty() {
            state.held.remove(serial);
        }
    }

    /// Window `win` was released: nothing of it stays held.
    pub fn forget_window(&self, win: u32) {
        let mut state = self.state();
        for held in state.held.values_mut() {
            held.retain(|h| h.win() != win);
        }
        state.held.retain(|_, held| !held.is_empty());
    }

    /// Phone `serial`'s session ended: nothing on it stays held.
    pub fn forget_phone(&self, serial: &str) {
        self.state().held.remove(serial);
    }

    /// `Some(time left)` while he holds anything pressed on `serial` (the whole `pause`), or
    /// while `now` is within `pause` of his last input on it.
    pub fn busy(&self, serial: &str, now: Instant, pause: Duration) -> Option<Duration> {
        let state = self.state();
        if state.held.get(serial).is_some_and(|h| !h.is_empty()) {
            return Some(pause);
        }
        let until = *state.last.get(serial)? + pause;
        (now < until).then(|| until - now)
    }
}

/// Whether a window's frame is his input (Decision 7): pointer down, up, move and cancel,
/// scroll, key, and `ime`; not a hover move, `focus`, `blur`, `resize` or `close`.
pub fn counts_as_his_input(frame: &Frame) -> bool {
    match frame.kind {
        Kind::Input => match InputEvent::decode(&frame.payload) {
            Ok(InputEvent::Pointer { action, .. }) => action != PointerAction::HoverMove,
            Ok(InputEvent::Scroll { .. } | InputEvent::Key { .. }) => true,
            Err(_) => false,
        },
        Kind::Control => matches!(Control::decode(&frame.payload), Ok(Control::Ime { .. })),
        Kind::Video | Kind::Audio => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn pointer_of(s: &Step) -> (PointerAction, u64, f32, f32, u32, f32) {
        match s.event {
            InputEvent::Pointer {
                action,
                id,
                x,
                y,
                buttons,
                pressure,
            } => (action, id, x, y, buttons, pressure),
            _ => panic!("not a pointer event"),
        }
    }

    #[test]
    fn video_size_aligns_down() {
        assert_eq!(video_size(721, 1447), (720, 1440));
        assert_eq!(video_size(720, 1440), (720, 1440));
        // Below 16 a side keeps its own size (never 0).
        assert_eq!(video_size(10, 15), (10, 15));
        assert_eq!(video_size(17, 31), (16, 16));
    }

    #[test]
    fn to_norm_maps_and_refuses_outside() {
        assert_eq!(to_norm(360, 720, 720, 1440), Some((0.5, 0.5)));
        assert_eq!(to_norm(720, 0, 721, 1440), None);
        assert!(to_norm(719, 0, 721, 1440).is_some());
        assert_eq!(to_norm(-1, 0, 720, 1440), None);
        assert_eq!(to_norm(0, -1, 720, 1440), None);
        assert_eq!(to_norm(0, 1440, 720, 1447), None);
        // A 10-wide display keeps width 10.
        assert_eq!(to_norm(5, 0, 10, 10), Some((0.5, 0.0)));
        assert_eq!(to_norm(10, 0, 10, 10), None);
    }

    #[test]
    fn tap_plan() {
        let steps = plan(&Gesture::Tap, (360, 720), (720, 1440)).unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].after, ms(0));
        assert_eq!(
            pointer_of(&steps[0]),
            (PointerAction::Down, 1, 0.5, 0.5, 0, 1.0)
        );
        assert_eq!(steps[1].after, ms(50));
        assert_eq!(
            pointer_of(&steps[1]),
            (PointerAction::Up, 1, 0.5, 0.5, 0, 0.0)
        );
        assert_eq!(
            plan(&Gesture::Tap, (720, 0), (720, 1440)),
            Err(OUTSIDE_ERROR)
        );
    }

    #[test]
    fn swipe_plan_moves_every_16_ms() {
        let g = Gesture::Swipe {
            to: (360, 0),
            ms: 300,
        };
        let steps = plan(&g, (0, 720), (720, 1440)).unwrap();
        assert_eq!(steps.len(), 20, "down, 18 moves, up");
        assert_eq!(pointer_of(&steps[0]).0, PointerAction::Down);
        for (k, s) in steps[1..19].iter().enumerate() {
            assert_eq!(s.after, ms(16 * (k as u64 + 1)));
            let (action, id, ..) = pointer_of(s);
            assert_eq!((action, id), (PointerAction::Move, 1));
        }
        let last_move = pointer_of(&steps[18]);
        assert_eq!((last_move.2, last_move.3), (0.5, 0.0), "last move at `to`");
        assert_eq!(steps[19].after, ms(300));
        assert_eq!(
            pointer_of(&steps[19]),
            (PointerAction::Up, 1, 0.5, 0.0, 0, 0.0)
        );
        // The x of the moves grows along the line.
        let xs: Vec<f32> = steps.iter().map(|s| pointer_of(s).2).collect();
        assert!(xs.windows(2).all(|w| w[0] <= w[1]));
        let outside = Gesture::Swipe {
            to: (720, 0),
            ms: 300,
        };
        assert_eq!(plan(&outside, (0, 0), (720, 1440)), Err(OUTSIDE_ERROR));
    }

    #[test]
    fn long_press_plan() {
        let steps = plan(&Gesture::LongPress { ms: 2000 }, (0, 0), (720, 1440)).unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(
            pointer_of(&steps[0]),
            (PointerAction::Down, 1, 0.0, 0.0, 0, 1.0)
        );
        assert_eq!(steps[1].after, ms(2000));
        assert_eq!(
            pointer_of(&steps[1]),
            (PointerAction::Up, 1, 0.0, 0.0, 0, 0.0)
        );
        let scroll = plan(&Gesture::Scroll { dx: -1, dy: 3 }, (360, 720), (720, 1440)).unwrap();
        assert_eq!(
            scroll,
            [Step {
                after: ms(0),
                event: InputEvent::Scroll {
                    x: 0.5,
                    y: 0.5,
                    h: -1.0,
                    v: 3.0
                }
            }]
        );
    }

    #[test]
    fn ms_out_of_range() {
        for g in [
            Gesture::LongPress { ms: 9 },
            Gesture::LongPress { ms: 5001 },
            Gesture::Swipe { to: (1, 1), ms: 0 },
            Gesture::Swipe {
                to: (1, 1),
                ms: 5001,
            },
        ] {
            assert_eq!(plan(&g, (0, 0), (720, 1440)), Err(MS_ERROR), "{g:?}");
        }
        for ms in [10, 5000] {
            assert!(plan(&Gesture::LongPress { ms }, (0, 0), (720, 1440)).is_ok());
            let swipe = Gesture::Swipe { to: (1, 1), ms };
            assert!(plan(&swipe, (0, 0), (720, 1440)).is_ok());
        }
    }

    #[test]
    fn phone_wide_keys_are_refused() {
        let mut listed = vec![
            3, 5, 6, 24, 25, 26, 27, 79, 80, 83, 84, 91, 120, 164, 176, 187, 219, 220, 221, 222,
            223, 224, 231, 276, 284, 64, 65, 205, 207, 208, 209, 210, 312,
        ];
        listed.extend(85..=90);
        listed.extend(126..=130);
        listed.extend(272..=275);
        listed.extend(280..=283);
        listed.extend([0, 317, u32::MAX]);
        for k in listed {
            assert!(key_refused(k), "{k} must be refused");
        }
        for k in [4, 66, 61, 67, 111, 122, 1, 316] {
            assert!(!key_refused(k), "{k} must be allowed");
        }
    }

    #[test]
    fn pause_window() {
        let user = UserActivity::default();
        let t = Instant::now();
        let pause = Duration::from_secs(3);
        assert_eq!(user.busy("a", t, pause), None);
        user.mark("a", t);
        assert_eq!(
            user.busy("a", t + ms(2900), pause),
            Some(ms(100)),
            "0.1 s left"
        );
        assert_eq!(user.busy("a", t + ms(3000), pause), None);
        assert_eq!(user.busy("b", t, pause), None, "per phone");
        // An older mark never moves it back; a clone shares the memory.
        user.clone().mark("a", t - ms(1000));
        assert_eq!(user.busy("a", t + ms(2900), pause), Some(ms(100)));
    }

    /// F1: a pointer or key he holds keeps the phone busy past the pause, until its up, its
    /// cancel, its window's release or the session's end; other phones are not affected.
    #[test]
    fn held_input_keeps_the_phone_busy() {
        let user = UserActivity::default();
        let t = Instant::now();
        let pause = Duration::from_secs(3);
        let later = t + Duration::from_secs(60);
        let his_ptr = |action| InputEvent::Pointer {
            action,
            id: 0,
            x: 0.1,
            y: 0.1,
            buttons: u32::from(matches!(action, PointerAction::Down | PointerAction::Move)),
            pressure: 1.0,
        };
        let his_key = |action| InputEvent::Key {
            action,
            keycode: 29,
            meta: 0,
            repeat: 0,
        };
        // Pointer down .. up.
        user.mark("a", t);
        user.track("a", 1, &his_ptr(PointerAction::Down));
        assert_eq!(user.busy("a", later, pause), Some(pause), "held: busy");
        assert_eq!(user.busy("b", later, pause), None, "another phone");
        user.track("a", 1, &his_ptr(PointerAction::Move));
        assert_eq!(user.busy("a", later, pause), Some(pause));
        user.track("a", 2, &his_ptr(PointerAction::Up));
        assert_eq!(
            user.busy("a", later, pause),
            Some(pause),
            "another window's up"
        );
        user.track("a", 1, &his_ptr(PointerAction::Up));
        assert_eq!(user.busy("a", later, pause), None, "released");
        // Cancel releases every pointer of that window.
        user.track("a", 1, &his_ptr(PointerAction::Down));
        user.track("a", 1, &his_ptr(PointerAction::Cancel));
        assert_eq!(user.busy("a", later, pause), None, "cancelled");
        // A key down .. up.
        user.track("a", 1, &his_key(KeyAction::Down));
        assert_eq!(user.busy("a", later, pause), Some(pause), "key held");
        user.track("a", 1, &his_key(KeyAction::Up));
        assert_eq!(user.busy("a", later, pause), None, "key released");
        // Window release and session end clear what is held.
        user.track("a", 1, &his_ptr(PointerAction::Down));
        user.track("a", 3, &his_key(KeyAction::Down));
        user.forget_window(1);
        assert_eq!(user.busy("a", later, pause), Some(pause), "w3 still holds");
        user.forget_window(3);
        assert_eq!(user.busy("a", later, pause), None, "window release");
        user.track("a", 1, &his_ptr(PointerAction::Down));
        user.track("b", 4, &his_ptr(PointerAction::Down));
        user.forget_phone("a");
        assert_eq!(user.busy("a", later, pause), None, "session end");
        assert_eq!(
            user.busy("b", later, pause),
            Some(pause),
            "other phone kept"
        );
    }

    #[test]
    fn counts_as_his_input_table() {
        let input = |e: InputEvent| Frame {
            kind: Kind::Input,
            stream: 1,
            payload: e.encode(),
        };
        let ctl = |c: Control| Frame {
            kind: Kind::Control,
            stream: 1,
            payload: c.encode(),
        };
        for (action, his) in [
            (PointerAction::Down, true),
            (PointerAction::Up, true),
            (PointerAction::Move, true),
            (PointerAction::Cancel, true),
            (PointerAction::HoverMove, false),
        ] {
            assert_eq!(
                counts_as_his_input(&input(pointer(action, (0.1, 0.1)))),
                his,
                "{action:?}"
            );
        }
        let scroll = InputEvent::Scroll {
            x: 0.0,
            y: 0.0,
            h: 0.0,
            v: 1.0,
        };
        assert!(counts_as_his_input(&input(scroll)));
        assert!(counts_as_his_input(&input(key_steps(4)[0].event)));
        let ime = Control::Ime {
            op: lantern_proto::ImeOp::Commit,
            text: "x".into(),
        };
        assert!(counts_as_his_input(&ctl(ime)));
        for c in [
            Control::Focus {
                activation_token: None,
            },
            Control::Blur,
            Control::Resize { w: 1, h: 1, dpi: 1 },
            Control::Close,
        ] {
            assert!(!counts_as_his_input(&ctl(c)));
        }
        let video = Frame {
            kind: Kind::Video,
            stream: 1,
            payload: vec![0; 4],
        };
        assert!(!counts_as_his_input(&video));
        let junk = Frame {
            kind: Kind::Input,
            stream: 1,
            payload: vec![9],
        };
        assert!(!counts_as_his_input(&junk));
    }

    /// The window's own video pause is not his input: it never stops an agent.
    #[test]
    fn pause_and_resume_are_not_his_input() {
        for c in [Control::Pause, Control::Resume] {
            let frame = Frame {
                kind: Kind::Control,
                stream: 1,
                payload: c.encode(),
            };
            assert!(!counts_as_his_input(&frame));
        }
    }
}
