//! Golden wire vectors shared with the Java side (Task 2).
//!
//! Each `golden/*.bin` file is one complete encoded FRAME (u32 len, u8 kind, u32 stream, payload).
//! Regenerate with `LANTERN_WRITE_GOLDEN=1 cargo test -p lantern-proto --test golden`; otherwise the
//! test asserts the current encoding is byte-identical to the committed file.
//!
//! Fixed values:
//!
//! ```text
//! control_open.bin  : kind=Control(1), stream=0,
//!                     Control::Open { pkg: "com.android.settings", user: 0, w: 1280, h: 800, dpi: 160 }
//!                     payload = {"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160}
//! control_open_token.bin : kind=Control(1), stream=0, the same Open with
//!                     activation_token: Some("lantern-xdg-token-1")
//!                     payload = {"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160,"activation_token":"lantern-xdg-token-1"}
//! control_opened_moved.bin : kind=Control(1), stream=2,
//!                     Control::Opened { display: 19, task: 18475, codec: "h264", w: 1280, h: 800, moved: true }
//!                     payload = {"t":"opened","display":19,"task":18475,"codec":"h264","w":1280,"h":800,"moved":true}
//! control_focus.bin : kind=Control(1), stream=1, Control::Focus { activation_token: None }
//!                     payload = {"t":"focus"}
//! control_ime.bin   : kind=Control(1), stream=1, Control::Ime { op: Compose, text: "việ" }
//!                     payload = {"t":"ime","op":"compose","text":"việ"}  (raw UTF-8, no \u escapes)
//! control_app.bin   : kind=Control(1), stream=0,
//!                     Control::App { pkg: "com.android.settings", user: 10, label: "Settings",
//!                                    work: true, icon: "iVBORw0KGgo=" }
//!                     payload = {"t":"app","pkg":"com.android.settings","user":10,"label":"Settings","work":true,"icon":"iVBORw0KGgo="}
//! control_hello_keyboard_off.bin : kind=Control(1), stream=0,
//!                     Control::Hello { version: 1, token: "t", keyboard: false }
//!                     payload = {"t":"hello","version":1,"token":"t","keyboard":false}
//!                     (keyboard: true is omitted, so every other hello keeps its v1 bytes)
//! control_hello_screen_on.bin : kind=Control(1), stream=0,
//!                     Control::Hello { version: 1, token: "t", keyboard: true, screen_off: false }
//!                     payload = {"t":"hello","version":1,"token":"t","screen_off":false}
//!                     (the default setting: the phone's screen stays on; screen_off: true is omitted)
//! control_locked.bin : kind=Control(1), stream=0, Control::Locked { reason: Clipboard }
//!                     payload = {"t":"locked","reason":"clipboard"}
//! control_locked_session.bin : kind=Control(1), stream=0, Control::Locked { reason: Session }
//!                     payload = {"t":"locked","reason":"session"}
//! control_unlock_result.bin : kind=Control(1), stream=0,
//!                     Control::UnlockResult { ok: false, reason: Some("lock screen not reached") }
//!                     payload = {"t":"unlock_result","ok":false,"reason":"lock screen not reached"}
//!                     (There is never a golden for `unlock`: it carries the PIN.)
//! control_notif.bin : kind=Control(1), stream=0, K = "0123456789abcdef0123456789abcdef",
//!                     Control::Notif { key: K, pkg: "com.example.chat", user: 0,
//!                                      title: "Synthetic title", text: "Synthetic text ✓ <b>&",
//!                                      when: 1794960000000, silent: false }
//!                     payload = {"t":"notif","key":K,"pkg":"com.example.chat","user":0,"title":"Synthetic title","text":"Synthetic text ✓ <b>&","when":1794960000000}
//!                     (raw UTF-8, no \u escapes; silent: false is omitted)
//! control_notif_removed.bin : kind=Control(1), stream=0, Control::NotifRemoved { key: K }
//!                     payload = {"t":"notif_removed","key":K}
//! control_notif_open.bin : kind=Control(1), stream=0, Control::NotifOpen { key: K, win: 3 }
//!                     payload = {"t":"notif_open","key":K,"win":3}
//! control_notif_state.bin : kind=Control(1), stream=0,
//!                     Control::NotifState { state: Unavailable, msg: Some("notification access not granted") }
//!                     payload = {"t":"notif_state","state":"unavailable","msg":"notification access not granted"}
//! control_hello_notifications_off.bin : kind=Control(1), stream=0,
//!                     Control::Hello { version: 1, token: "t", keyboard: true, screen_off: true,
//!                                      notifications: false }
//!                     payload = {"t":"hello","version":1,"token":"t","notifications":false}
//!                     (notifications: true is omitted, so every other hello keeps its v1 bytes)
//! control_blur.bin  : kind=Control(1), stream=1, Control::Blur
//!                     payload = {"t":"blur"}  (host-only: window -> lanternd, never to the helper)
//! control_agent.bin : kind=Control(1), stream=0, Control::Agent
//!                     payload = {"t":"agent"}  (host-only: lantern mcp -> lanternd, first frame)
//! control_agent_call.bin : kind=Control(1), stream=0,
//!                     Control::AgentCall { id: 7, call: Tap { win: 3, x: 360, y: 512, size: Some([720, 1440]) } }
//!                     payload = {"t":"agent_call","id":7,"call":{"op":"tap","win":3,"x":360,"y":512,"size":[720,1440]}}
//!                     (host-only: lantern mcp -> lanternd)
//! control_agent_reply_err.bin : kind=Control(1), stream=0,
//!                     Control::AgentReply { id: 7, ok: None, err: Some(AgentError { code: "user_active",
//!                                           msg: "user is using this phone", retry_ms: Some(1800) }) }
//!                     payload = {"t":"agent_reply","id":7,"err":{"code":"user_active","msg":"user is using this phone","retry_ms":1800}}
//!                     (host-only: lanternd -> lantern mcp)
//! control_ui_tree.bin : kind=Control(1), stream=0, Control::UiTree { id: 41, win: 3 }
//!                     payload = {"t":"ui_tree","id":41,"win":3}  (lanternd -> helper)
//! control_ui_tree_result.bin : kind=Control(1), stream=0,
//!                     Control::UiTreeResult { id: 41, win: 3, w: 720, h: 1440, nodes: Some(N),
//!                                             truncated: true, error: None, code: None }
//!                     N (the string value, itself JSON) =
//!                     [{"i":0,"p":-1,"c":"android.widget.FrameLayout","b":[0,0,720,1440],"f":"n"},{"i":1,"p":0,"c":"android.widget.TextView","t":"Lantern test ✓ \"q\"","b":[24,96,696,160],"f":"cn"}]
//!                     payload = {"t":"ui_tree_result","id":41,"win":3,"w":720,"h":1440,"nodes":"<N as a JSON string>","truncated":true}
//!                     (helper -> lanternd; raw UTF-8 ✓, no \u escapes)
//!                     On the phone the helper's org.json writes `/` as `\/` (every resource
//!                     id has one), so its bytes then differ from this golden; the meaning is
//!                     the same (Control::decode reads `\/` as `/`). The Java test matches the
//!                     envelope with a test-only encoder, not the device's org.json.
//! control_shot.bin  : kind=Control(1), stream=3, Control::Shot { id: 42 }
//!                     payload = {"t":"shot","id":42}  (host-only: lanternd -> window)
//! control_shot_result_err.bin : kind=Control(1), stream=3,
//!                     Control::ShotResult { id: 42, w: 720, h: 1440, scale: 1, png: None,
//!                                           error: Some("no picture yet"), code: Some("no_picture") }
//!                     payload = {"t":"shot_result","id":42,"w":720,"h":1440,"scale":1,"error":"no picture yet","code":"no_picture"}
//!                     (host-only: window -> lanternd. No golden holds a PNG.)
//! control_ui_type.bin : kind=Control(1), stream=0,
//!                     Control::UiType { id: 43, win: 3, text: "việ ✓" }
//!                     payload = {"t":"ui_type","id":43,"win":3,"text":"việ ✓"}
//!                     (lanternd -> helper; raw UTF-8, no \u escapes; design amendment 21)
//! control_ui_type_result.bin : kind=Control(1), stream=0,
//!                     Control::UiTypeResult { id: 43, win: 3,
//!                                             error: Some("the field did not take the text"),
//!                                             code: Some("not_applied") }
//!                     payload = {"t":"ui_type_result","id":43,"win":3,"error":"the field did not take the text","code":"not_applied"}
//!                     (helper -> lanternd; `done` is the same without error and code)
//! control_locked_agent.bin : kind=Control(1), stream=0, Control::Locked { reason: Agent }
//!                     payload = {"t":"locked","reason":"agent"}
//!                     (helper -> lanternd: an agent's lock_query read the phone locked; Plan 8b)
//! control_lock_query.bin : kind=Control(1), stream=0, Control::LockQuery { id: 51 }
//!                     payload = {"t":"lock_query","id":51}  (lanternd -> helper)
//! control_lock_state.bin : kind=Control(1), stream=0,
//!                     Control::LockState { id: 51, state: Locked }
//!                     payload = {"t":"lock_state","id":51,"state":"locked"}  (helper -> lanternd)
//! control_clip_read.bin : kind=Control(1), stream=0, Control::ClipRead { id: 52 }
//!                     payload = {"t":"clip_read","id":52}  (lanternd -> helper)
//! control_clip_write.bin : kind=Control(1), stream=0,
//!                     Control::ClipWrite { id: 53, text: "Lantern test ✓ \"q\"" }
//!                     payload = {"t":"clip_write","id":53,"text":"Lantern test ✓ \"q\""}
//!                     (lanternd -> helper; raw UTF-8, no \u escapes)
//! control_clip_result.bin : kind=Control(1), stream=0,
//!                     Control::ClipResult { id: 52, text: Some("Lantern test ✓ \"q\""),
//!                                           sensitive: true, code: None, error: None }
//!                     payload = {"t":"clip_result","id":52,"text":"Lantern test ✓ \"q\"","sensitive":true}
//!                     (helper -> lanternd; sensitive: false is omitted)
//! control_clip_result_err.bin : kind=Control(1), stream=0,
//!                     Control::ClipResult { id: 53, text: None, sensitive: false,
//!                                           code: Some("locked"), error: Some("phone locked") }
//!                     payload = {"t":"clip_result","id":53,"code":"locked","error":"phone locked"}
//!                     (helper -> lanternd; a clip_write's success is the same without code and error)
//! control_agent_reply_unlock.bin : kind=Control(1), stream=0,
//!                     Control::AgentReply { id: 9, ok: Some(Unlock { serial: "20e9318",
//!                                           outcome: Waiting, detail: Some("no saved PIN") }), err: None }
//!                     payload = {"t":"agent_reply","id":9,"ok":{"op":"unlock","serial":"20e9318","outcome":"waiting","detail":"no saved PIN"}}
//!                     (host-only: lanternd -> lantern mcp)
//! input_pointer.bin : kind=Input(3), stream=1,
//!                     InputEvent::Pointer { action: Move(2), id: 7, x: 0.25, y: 0.75, buttons: 1, pressure: 0.5 }
//! input_key.bin     : kind=Input(3), stream=1,
//!                     InputEvent::Key { action: Down(0), keycode: 29 (KEYCODE_A), meta: 1 (META_SHIFT_ON), repeat: 0 }
//! video_key.bin     : kind=Video(2), stream=1,
//!                     VideoPacket { pts_us: 1_000_000, config: false, key: true,
//!                                   data: [00 00 00 01 65 88 84 00] }  (flags byte = 0x02)
//! audio_block.bin   : kind=Audio(4), stream=3,
//!                     AudioBlock { pts_us: 1_000_000, format: 1, samples: [1,0,2,0,255,255,0,128] }
//!                     payload = 00 00 00 00 00 0f 42 40 01 01 00 02 00 ff ff 00 80
//!                     (window audio; either direction on a window stream, never stream 0)
//! control_audio_state.bin : kind=Control(1), stream=3,
//!                     Control::AudioState { sound: On, mic: Unavailable, sound_msg: None,
//!                                           mic_msg: Some("the phone's limit of audio rules is reached") }
//!                     payload = {"t":"audio_state","sound":"on","mic":"unavailable","mic_msg":"the phone's limit of audio rules is reached"}
//!                     (helper -> lanternd)
//! control_recording.bin : kind=Control(1), stream=3, Control::Recording { on: true }
//!                     payload = {"t":"recording","on":true}  (helper -> lanternd)
//! control_open_audio_off.bin : kind=Control(1), stream=3,
//!                     Control::Open { pkg: "com.android.settings", user: 0, w: 1280, h: 800, dpi: 160,
//!                                     sound: false, mic: false }
//!                     payload = {"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160,"sound":false,"mic":false}
//!                     (lanternd -> helper; sound: true and mic: true are omitted, so every
//!                     other open keeps its v1 bytes)
//! control_pause.bin : kind=Control(1), stream=3, Control::Pause
//!                     payload = {"t":"pause"}  (window -> lanternd -> helper; a helper never sends it)
//! control_resume.bin : kind=Control(1), stream=3, Control::Resume
//!                     payload = {"t":"resume"}  (window -> lanternd -> helper; a helper never sends it)
//! ```

use std::path::PathBuf;

use lantern_proto::*;

fn frame_bytes(kind: Kind, stream: u32, payload: Vec<u8>) -> Vec<u8> {
    let mut buf = Vec::new();
    write_frame(
        &mut buf,
        &Frame {
            kind,
            stream,
            payload,
        },
    )
    .unwrap();
    buf
}

fn vectors() -> Vec<(&'static str, Vec<u8>)> {
    let open = open_settings(None);
    let open_token = open_settings(Some("lantern-xdg-token-1"));
    let focus = Control::Focus {
        activation_token: None,
    };
    let opened_moved = opened(true);
    let pointer = InputEvent::Pointer {
        action: PointerAction::Move,
        id: 7,
        x: 0.25,
        y: 0.75,
        buttons: 1,
        pressure: 0.5,
    };
    let key = InputEvent::Key {
        action: KeyAction::Down,
        keycode: 29,
        meta: 1,
        repeat: 0,
    };
    let video = VideoPacket {
        pts_us: 1_000_000,
        config: false,
        key: true,
        data: vec![0, 0, 0, 1, 0x65, 0x88, 0x84, 0x00],
    };
    vec![
        (
            "control_open",
            frame_bytes(Kind::Control, 0, serde_json::to_vec(&open).unwrap()),
        ),
        (
            "control_open_token",
            frame_bytes(Kind::Control, 0, serde_json::to_vec(&open_token).unwrap()),
        ),
        (
            "control_opened_moved",
            frame_bytes(Kind::Control, 2, serde_json::to_vec(&opened_moved).unwrap()),
        ),
        (
            "control_focus",
            frame_bytes(Kind::Control, 1, serde_json::to_vec(&focus).unwrap()),
        ),
        (
            "input_pointer",
            frame_bytes(Kind::Input, 1, pointer.encode()),
        ),
        ("input_key", frame_bytes(Kind::Input, 1, key.encode())),
        ("video_key", frame_bytes(Kind::Video, 1, video.encode())),
        ("control_ime", frame_bytes(Kind::Control, 1, ime().encode())),
        ("control_app", frame_bytes(Kind::Control, 0, app().encode())),
        (
            "control_hello_keyboard_off",
            frame_bytes(Kind::Control, 0, hello_keyboard_off().encode()),
        ),
        (
            "control_hello_screen_on",
            frame_bytes(Kind::Control, 0, hello_screen_on().encode()),
        ),
        (
            "control_locked",
            frame_bytes(Kind::Control, 0, locked().encode()),
        ),
        (
            "control_locked_session",
            frame_bytes(Kind::Control, 0, locked_session().encode()),
        ),
        (
            "control_unlock_result",
            frame_bytes(Kind::Control, 0, unlock_result().encode()),
        ),
        (
            "control_notif",
            frame_bytes(Kind::Control, 0, notif().encode()),
        ),
        (
            "control_notif_removed",
            frame_bytes(Kind::Control, 0, notif_removed().encode()),
        ),
        (
            "control_notif_open",
            frame_bytes(Kind::Control, 0, notif_open().encode()),
        ),
        (
            "control_notif_state",
            frame_bytes(Kind::Control, 0, notif_state().encode()),
        ),
        (
            "control_hello_notifications_off",
            frame_bytes(Kind::Control, 0, hello_notifications_off().encode()),
        ),
        (
            "control_blur",
            frame_bytes(Kind::Control, 1, Control::Blur.encode()),
        ),
        (
            "control_agent",
            frame_bytes(Kind::Control, 0, Control::Agent.encode()),
        ),
        (
            "control_agent_call",
            frame_bytes(Kind::Control, 0, agent_call().encode()),
        ),
        (
            "control_agent_reply_err",
            frame_bytes(Kind::Control, 0, agent_reply_err().encode()),
        ),
        (
            "control_ui_tree",
            frame_bytes(Kind::Control, 0, ui_tree().encode()),
        ),
        (
            "control_ui_tree_result",
            frame_bytes(Kind::Control, 0, ui_tree_result().encode()),
        ),
        (
            "control_shot",
            frame_bytes(Kind::Control, 3, shot().encode()),
        ),
        (
            "control_ui_type",
            frame_bytes(Kind::Control, 0, ui_type().encode()),
        ),
        (
            "control_ui_type_result",
            frame_bytes(Kind::Control, 0, ui_type_result().encode()),
        ),
        (
            "control_shot_result_err",
            frame_bytes(Kind::Control, 3, shot_result_err().encode()),
        ),
        (
            "control_locked_agent",
            frame_bytes(Kind::Control, 0, locked_agent().encode()),
        ),
        (
            "control_lock_query",
            frame_bytes(Kind::Control, 0, lock_query().encode()),
        ),
        (
            "control_lock_state",
            frame_bytes(Kind::Control, 0, lock_state().encode()),
        ),
        (
            "control_clip_read",
            frame_bytes(Kind::Control, 0, clip_read().encode()),
        ),
        (
            "control_clip_write",
            frame_bytes(Kind::Control, 0, clip_write().encode()),
        ),
        (
            "control_clip_result",
            frame_bytes(Kind::Control, 0, clip_result().encode()),
        ),
        (
            "control_clip_result_err",
            frame_bytes(Kind::Control, 0, clip_result_err().encode()),
        ),
        (
            "control_agent_reply_unlock",
            frame_bytes(Kind::Control, 0, agent_reply_unlock().encode()),
        ),
        (
            "audio_block",
            frame_bytes(Kind::Audio, 3, audio_block().encode()),
        ),
        (
            "control_audio_state",
            frame_bytes(Kind::Control, 3, audio_state().encode()),
        ),
        (
            "control_recording",
            frame_bytes(Kind::Control, 3, Control::Recording { on: true }.encode()),
        ),
        (
            "control_open_audio_off",
            frame_bytes(Kind::Control, 3, open_audio_off().encode()),
        ),
        (
            "control_pause",
            frame_bytes(Kind::Control, 3, Control::Pause.encode()),
        ),
        (
            "control_resume",
            frame_bytes(Kind::Control, 3, Control::Resume.encode()),
        ),
    ]
}

fn audio_block() -> AudioBlock {
    AudioBlock {
        pts_us: 1_000_000,
        format: AUDIO_FORMAT,
        samples: vec![1, 0, 2, 0, 255, 255, 0, 128],
    }
}

fn audio_state() -> Control {
    Control::AudioState {
        sound: AudioOn::On,
        mic: AudioOn::Unavailable,
        sound_msg: None,
        mic_msg: Some("the phone's limit of audio rules is reached".into()),
    }
}

fn open_audio_off() -> Control {
    Control::Open {
        pkg: "com.android.settings".into(),
        user: 0,
        w: 1280,
        h: 800,
        dpi: 160,
        activation_token: None,
        phone: None,
        sound: false,
        mic: false,
    }
}

const CLIP: &str = "Lantern test ✓ \"q\"";

fn locked_agent() -> Control {
    Control::Locked {
        reason: LockReason::Agent,
    }
}

fn lock_query() -> Control {
    Control::LockQuery { id: 51 }
}

fn lock_state() -> Control {
    Control::LockState {
        id: 51,
        state: LockRead::Locked,
    }
}

fn clip_read() -> Control {
    Control::ClipRead { id: 52 }
}

fn clip_write() -> Control {
    Control::ClipWrite {
        id: 53,
        text: ClipText::new(CLIP.into()),
    }
}

fn clip_result() -> Control {
    Control::ClipResult {
        id: 52,
        text: Some(ClipText::new(CLIP.into())),
        sensitive: true,
        code: None,
        error: None,
    }
}

fn clip_result_err() -> Control {
    Control::ClipResult {
        id: 53,
        text: None,
        sensitive: false,
        code: Some(code::LOCKED.into()),
        error: Some("phone locked".into()),
    }
}

fn agent_reply_unlock() -> Control {
    Control::AgentReply {
        id: 9,
        ok: Some(AgentResult::Unlock {
            serial: "20e9318".into(),
            outcome: UnlockOutcome::Waiting,
            detail: Some(unlock_detail::NO_SAVED_PIN.into()),
        }),
        err: None,
    }
}

fn agent_call() -> Control {
    Control::AgentCall {
        id: 7,
        call: AgentCall::Tap {
            win: 3,
            x: 360,
            y: 512,
            size: Some([720, 1440]),
        },
    }
}

fn agent_reply_err() -> Control {
    Control::AgentReply {
        id: 7,
        ok: None,
        err: Some(AgentError {
            code: "user_active".into(),
            msg: "user is using this phone".into(),
            retry_ms: Some(1800),
        }),
    }
}

fn ui_tree() -> Control {
    Control::UiTree { id: 41, win: 3 }
}

const NODES: &str = r#"[{"i":0,"p":-1,"c":"android.widget.FrameLayout","b":[0,0,720,1440],"f":"n"},{"i":1,"p":0,"c":"android.widget.TextView","t":"Lantern test ✓ \"q\"","b":[24,96,696,160],"f":"cn"}]"#;

fn ui_tree_result() -> Control {
    Control::UiTreeResult {
        id: 41,
        win: 3,
        w: 720,
        h: 1440,
        nodes: Some(UiTreeJson::new(NODES.into())),
        truncated: true,
        error: None,
        code: None,
    }
}

fn ui_type() -> Control {
    Control::UiType {
        id: 43,
        win: 3,
        text: UiText::new("việ ✓".into()),
    }
}

fn ui_type_result() -> Control {
    Control::UiTypeResult {
        id: 43,
        win: 3,
        error: Some("the field did not take the text".into()),
        code: Some(code::NOT_APPLIED.into()),
    }
}

fn shot() -> Control {
    Control::Shot { id: 42 }
}

fn shot_result_err() -> Control {
    Control::ShotResult {
        id: 42,
        w: 720,
        h: 1440,
        scale: 1,
        png: None,
        error: Some("no picture yet".into()),
        code: Some("no_picture".into()),
    }
}

const K: &str = "0123456789abcdef0123456789abcdef";

fn notif() -> Control {
    Control::Notif {
        key: K.into(),
        pkg: "com.example.chat".into(),
        user: 0,
        title: NotifText::new("Synthetic title".into()),
        text: NotifText::new("Synthetic text ✓ <b>&".into()),
        when: 1_794_960_000_000,
        silent: false,
    }
}

fn notif_removed() -> Control {
    Control::NotifRemoved { key: K.into() }
}

fn notif_open() -> Control {
    Control::NotifOpen {
        key: K.into(),
        win: 3,
    }
}

fn notif_state() -> Control {
    Control::NotifState {
        state: CompanionState::Unavailable,
        msg: Some("notification access not granted".into()),
    }
}

fn hello_notifications_off() -> Control {
    Control::Hello {
        version: 1,
        token: "t".into(),
        keyboard: true,
        screen_off: true,
        notifications: false,
    }
}

fn locked() -> Control {
    Control::Locked {
        reason: LockReason::Clipboard,
    }
}

fn locked_session() -> Control {
    Control::Locked {
        reason: LockReason::Session,
    }
}

fn unlock_result() -> Control {
    Control::UnlockResult {
        ok: false,
        reason: Some("lock screen not reached".into()),
    }
}

fn ime() -> Control {
    Control::Ime {
        op: ImeOp::Compose,
        text: "việ".into(),
    }
}

fn hello_keyboard_off() -> Control {
    Control::Hello {
        version: 1,
        token: "t".into(),
        keyboard: false,
        screen_off: true,
        notifications: true,
    }
}

fn hello_screen_on() -> Control {
    Control::Hello {
        version: 1,
        token: "t".into(),
        keyboard: true,
        screen_off: false,
        notifications: true,
    }
}

fn app() -> Control {
    Control::App {
        pkg: "com.android.settings".into(),
        user: 10,
        label: "Settings".into(),
        work: true,
        icon: "iVBORw0KGgo=".into(),
    }
}

fn open_settings(activation_token: Option<&str>) -> Control {
    Control::Open {
        pkg: "com.android.settings".into(),
        user: 0,
        w: 1280,
        h: 800,
        dpi: 160,
        activation_token: activation_token.map(str::to_owned),
        phone: None,
        sound: true,
        mic: true,
    }
}

fn opened(moved: bool) -> Control {
    Control::Opened {
        display: 19,
        task: 18475,
        codec: "h264".into(),
        w: 1280,
        h: 800,
        moved,
        label: None,
        work: false,
    }
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("golden")
        .join(format!("{name}.bin"))
}

#[test]
fn golden_vectors() {
    let write = std::env::var("LANTERN_WRITE_GOLDEN").as_deref() == Ok("1");
    for (name, bytes) in vectors() {
        let path = golden_path(name);
        if write {
            std::fs::write(&path, &bytes).unwrap();
            continue;
        }
        let want = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(
            bytes,
            want,
            "{name} encoding differs from {}",
            path.display()
        );
    }
}

#[test]
fn golden_files_decode() {
    if std::env::var("LANTERN_WRITE_GOLDEN").as_deref() == Ok("1") {
        return; // files may be mid-rewrite by golden_vectors
    }
    for (name, _) in vectors() {
        let bytes = std::fs::read(golden_path(name)).unwrap();
        let f = read_frame(&mut &bytes[..]).unwrap().expect("one frame");
        match name {
            "control_open" => assert_eq!(
                serde_json::from_slice::<Control>(&f.payload).unwrap(),
                open_settings(None)
            ),
            "control_open_token" => assert_eq!(
                serde_json::from_slice::<Control>(&f.payload).unwrap(),
                open_settings(Some("lantern-xdg-token-1"))
            ),
            "control_opened_moved" => assert_eq!(
                serde_json::from_slice::<Control>(&f.payload).unwrap(),
                opened(true)
            ),
            "control_focus" => {
                assert_eq!(f.payload, br#"{"t":"focus"}"#);
                assert_eq!(
                    serde_json::from_slice::<Control>(&f.payload).unwrap(),
                    Control::Focus {
                        activation_token: None
                    }
                );
            }
            "input_pointer" | "input_key" => {
                InputEvent::decode(&f.payload).unwrap();
            }
            "video_key" => assert!(VideoPacket::decode(&f.payload).unwrap().key),
            "control_ime" => {
                assert_eq!(
                    f.payload,
                    r#"{"t":"ime","op":"compose","text":"việ"}"#.as_bytes()
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), ime());
            }
            "control_app" => {
                assert_eq!(
                    f.payload,
                    br#"{"t":"app","pkg":"com.android.settings","user":10,"label":"Settings","work":true,"icon":"iVBORw0KGgo="}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), app());
            }
            "control_hello_keyboard_off" => {
                assert_eq!(
                    f.payload,
                    br#"{"t":"hello","version":1,"token":"t","keyboard":false}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), hello_keyboard_off());
            }
            "control_hello_screen_on" => {
                assert_eq!(
                    f.payload,
                    br#"{"t":"hello","version":1,"token":"t","screen_off":false}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), hello_screen_on());
            }
            "control_locked" => {
                assert_eq!(f.payload, br#"{"t":"locked","reason":"clipboard"}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), locked());
            }
            "control_locked_session" => {
                assert_eq!(f.payload, br#"{"t":"locked","reason":"session"}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), locked_session());
            }
            "control_unlock_result" => {
                assert_eq!(
                    f.payload,
                    br#"{"t":"unlock_result","ok":false,"reason":"lock screen not reached"}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), unlock_result());
            }
            "control_notif" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    format!(
                        r#"{{"t":"notif","key":"{K}","pkg":"com.example.chat","user":0,"title":"Synthetic title","text":"Synthetic text ✓ <b>&","when":1794960000000}}"#
                    )
                    .as_bytes()
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), notif());
            }
            "control_notif_removed" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    format!(r#"{{"t":"notif_removed","key":"{K}"}}"#).as_bytes()
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), notif_removed());
            }
            "control_notif_open" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    format!(r#"{{"t":"notif_open","key":"{K}","win":3}}"#).as_bytes()
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), notif_open());
            }
            "control_notif_state" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    br#"{"t":"notif_state","state":"unavailable","msg":"notification access not granted"}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), notif_state());
            }
            "control_hello_notifications_off" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    br#"{"t":"hello","version":1,"token":"t","notifications":false}"#
                );
                assert_eq!(
                    Control::decode(&f.payload).unwrap(),
                    hello_notifications_off()
                );
            }
            "control_blur" => {
                assert_eq!(f.stream, 1);
                assert_eq!(f.payload, br#"{"t":"blur"}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), Control::Blur);
            }
            "control_agent" => {
                assert_eq!(f.stream, 0);
                assert_eq!(f.payload, br#"{"t":"agent"}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), Control::Agent);
            }
            "control_agent_call" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    br#"{"t":"agent_call","id":7,"call":{"op":"tap","win":3,"x":360,"y":512,"size":[720,1440]}}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), agent_call());
            }
            "control_agent_reply_err" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    br#"{"t":"agent_reply","id":7,"err":{"code":"user_active","msg":"user is using this phone","retry_ms":1800}}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), agent_reply_err());
            }
            "control_ui_tree" => {
                assert_eq!(f.stream, 0);
                assert_eq!(f.payload, br#"{"t":"ui_tree","id":41,"win":3}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), ui_tree());
            }
            "control_ui_tree_result" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    r#"{"t":"ui_tree_result","id":41,"win":3,"w":720,"h":1440,"nodes":"[{\"i\":0,\"p\":-1,\"c\":\"android.widget.FrameLayout\",\"b\":[0,0,720,1440],\"f\":\"n\"},{\"i\":1,\"p\":0,\"c\":\"android.widget.TextView\",\"t\":\"Lantern test ✓ \\\"q\\\"\",\"b\":[24,96,696,160],\"f\":\"cn\"}]","truncated":true}"#
                        .as_bytes()
                );
                let c = Control::decode(&f.payload).unwrap();
                assert_eq!(c, ui_tree_result());
                let Control::UiTreeResult {
                    nodes: Some(nodes), ..
                } = c
                else {
                    unreachable!()
                };
                let nodes = nodes.parse().unwrap();
                assert_eq!(nodes.len(), 2);
                assert_eq!(
                    nodes[1].t.as_ref().unwrap().expose(),
                    "Lantern test ✓ \"q\""
                );
            }
            "control_ui_type" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    r#"{"t":"ui_type","id":43,"win":3,"text":"việ ✓"}"#.as_bytes()
                );
                let c = Control::decode(&f.payload).unwrap();
                assert_eq!(c, ui_type());
                let Control::UiType { text, .. } = c else {
                    unreachable!()
                };
                assert_eq!(text.expose(), "việ ✓");
            }
            "control_ui_type_result" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    br#"{"t":"ui_type_result","id":43,"win":3,"error":"the field did not take the text","code":"not_applied"}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), ui_type_result());
            }
            "control_shot" => {
                assert_eq!(f.stream, 3);
                assert_eq!(f.payload, br#"{"t":"shot","id":42}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), shot());
            }
            "control_shot_result_err" => {
                assert_eq!(f.stream, 3);
                assert_eq!(
                    f.payload,
                    br#"{"t":"shot_result","id":42,"w":720,"h":1440,"scale":1,"error":"no picture yet","code":"no_picture"}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), shot_result_err());
            }
            "control_locked_agent" => {
                assert_eq!(f.stream, 0);
                assert_eq!(f.payload, br#"{"t":"locked","reason":"agent"}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), locked_agent());
            }
            "control_lock_query" => {
                assert_eq!(f.stream, 0);
                assert_eq!(f.payload, br#"{"t":"lock_query","id":51}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), lock_query());
            }
            "control_lock_state" => {
                assert_eq!(f.stream, 0);
                assert_eq!(f.payload, br#"{"t":"lock_state","id":51,"state":"locked"}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), lock_state());
            }
            "control_clip_read" => {
                assert_eq!(f.stream, 0);
                assert_eq!(f.payload, br#"{"t":"clip_read","id":52}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), clip_read());
            }
            "control_clip_write" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    r#"{"t":"clip_write","id":53,"text":"Lantern test ✓ \"q\""}"#.as_bytes()
                );
                let c = Control::decode(&f.payload).unwrap();
                assert_eq!(c, clip_write());
                let Control::ClipWrite { text, .. } = c else {
                    unreachable!()
                };
                assert_eq!(text.expose(), CLIP);
            }
            "control_clip_result" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    r#"{"t":"clip_result","id":52,"text":"Lantern test ✓ \"q\"","sensitive":true}"#
                        .as_bytes()
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), clip_result());
            }
            "control_clip_result_err" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    br#"{"t":"clip_result","id":53,"code":"locked","error":"phone locked"}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), clip_result_err());
            }
            "control_agent_reply_unlock" => {
                assert_eq!(f.stream, 0);
                assert_eq!(
                    f.payload,
                    br#"{"t":"agent_reply","id":9,"ok":{"op":"unlock","serial":"20e9318","outcome":"waiting","detail":"no saved PIN"}}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), agent_reply_unlock());
            }
            "audio_block" => {
                assert_eq!(f.kind, Kind::Audio);
                assert_eq!(f.stream, 3);
                assert_eq!(
                    f.payload,
                    [0, 0, 0, 0, 0, 0x0f, 0x42, 0x40, 1, 1, 0, 2, 0, 255, 255, 0, 128]
                );
                assert_eq!(AudioBlock::decode(&f.payload).unwrap(), audio_block());
            }
            "control_audio_state" => {
                assert_eq!(f.stream, 3);
                assert_eq!(
                    f.payload,
                    br#"{"t":"audio_state","sound":"on","mic":"unavailable","mic_msg":"the phone's limit of audio rules is reached"}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), audio_state());
            }
            "control_recording" => {
                assert_eq!(f.stream, 3);
                assert_eq!(f.payload, br#"{"t":"recording","on":true}"#);
                assert_eq!(
                    Control::decode(&f.payload).unwrap(),
                    Control::Recording { on: true }
                );
            }
            "control_open_audio_off" => {
                assert_eq!(f.stream, 3);
                assert_eq!(
                    f.payload,
                    br#"{"t":"open","pkg":"com.android.settings","user":0,"w":1280,"h":800,"dpi":160,"sound":false,"mic":false}"#
                );
                assert_eq!(Control::decode(&f.payload).unwrap(), open_audio_off());
            }
            "control_pause" => {
                assert_eq!(f.stream, 3);
                assert_eq!(f.payload, br#"{"t":"pause"}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), Control::Pause);
            }
            "control_resume" => {
                assert_eq!(f.stream, 3);
                assert_eq!(f.payload, br#"{"t":"resume"}"#);
                assert_eq!(Control::decode(&f.payload).unwrap(), Control::Resume);
            }
            _ => unreachable!(),
        }
    }
}
