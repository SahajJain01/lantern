//! The window's screenshot: lanternd's `shot{id}` on the window's stream is answered with the
//! last decoded frame as a PNG (`shot_result`), encoded by libavcodec's PNG encoder on the
//! window's own worker thread `lantern-shot`, never on the socket reader.
//!
//! The picture is the frame converted to RGB with the shader's own matrix and range
//! ([`render::colour_params`], [`render::yuv_to_rgb`]). A PNG over the cap
//! ([`MAX_SHOT_PNG`]) is halved (2×2 average) and encoded again, at most twice; the reply's
//! `scale` says by how much (1, 2 or 4). No pixel byte, PNG byte or base64 is ever logged or
//! formatted: logs carry ids, sizes and the libavcodec step and error code only.

use std::fmt;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use anyhow::{bail, Result};
use ffmpeg_sys_next as ff;
use lantern_proto::{code, Control, Frame, Kind, ShotPng, MAX_SHOT_PNG};

use super::decode::Nv12Frame;
use super::render::{colour_params, yuv_to_rgb};

/// The frame as RGB24 (`w*h*3` bytes, rows of `w*3`), each pixel converted as the shader does
/// (chroma of its 2×2 block), rounded `x*255 + 0.5`.
pub fn to_rgb(f: &Nv12Frame) -> Vec<u8> {
    let p = colour_params(f.colour);
    let (w, h) = (f.w as usize, f.h as usize);
    let (ys, uvs) = (f.y_stride as usize, f.uv_stride as usize);
    let mut out = Vec::with_capacity(w * h * 3);
    for row in 0..h {
        let yr = &f.y[row * ys..row * ys + w];
        let cr = &f.uv[(row / 2) * uvs..];
        for (col, &y) in yr.iter().enumerate() {
            let (u, v) = (cr[(col / 2) * 2], cr[(col / 2) * 2 + 1]);
            let rgb = yuv_to_rgb(p, y, u, v);
            out.extend(rgb.map(|x| (x * 255.0 + 0.5) as u8));
        }
    }
    out
}

/// Halves an RGB24 picture: each output pixel is the average (rounded) of its 2×2 block; on an
/// odd edge, of the pixels that exist. The size is `((w+1)/2, (h+1)/2)`.
pub fn halve(rgb: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (w as usize, h as usize);
    let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = Vec::with_capacity(hw * hh * 3);
    for oy in 0..hh {
        let rows = (2 * oy)..(2 * oy + 2).min(h);
        for ox in 0..hw {
            let cols = (2 * ox)..(2 * ox + 2).min(w);
            let n = (rows.len() * cols.len()) as u32;
            let mut sum = [0u32; 3];
            for y in rows.clone() {
                for x in cols.clone() {
                    let i = (y * w + x) * 3;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += rgb[i + c] as u32;
                    }
                }
            }
            out.extend(sum.map(|s| ((s + n / 2) / n) as u8));
        }
    }
    (out, hw as u32, hh as u32)
}

/// The libavcodec objects of one encode. Freed on drop, on every path.
struct Enc {
    ctx: *mut ff::AVCodecContext,
    frame: *mut ff::AVFrame,
    pkt: *mut ff::AVPacket,
}

impl Drop for Enc {
    fn drop(&mut self) {
        // SAFETY: each pointer is either null or owned by us; the free functions accept null
        // and null out their argument.
        unsafe {
            ff::av_packet_free(&mut self.pkt);
            ff::av_frame_free(&mut self.frame);
            ff::avcodec_free_context(&mut self.ctx);
        }
    }
}

/// Encodes an RGB24 picture as a PNG with libavcodec (`AV_CODEC_ID_PNG`, one frame, then a
/// flush). Errors name the step and the libavcodec error code only.
pub fn encode_png(rgb: &[u8], w: u32, h: u32) -> Result<Vec<u8>> {
    let row = w as usize * 3;
    if w == 0 || h == 0 || w > i32::MAX as u32 / 3 || h > i32::MAX as u32 {
        bail!("png encode: bad size");
    }
    if rgb.len() != row * h as usize {
        bail!("png encode: {} bytes is not {w}x{h} RGB24", rgb.len());
    }
    // SAFETY: plain libavcodec encoding. Every pointer is checked and owned by `Enc`, which
    // frees it on every path (it is built before the first fallible call). Rows are copied
    // within the frame's own `linesize`, which `av_frame_get_buffer` sized for `w` RGB24 pixels.
    unsafe {
        let codec = ff::avcodec_find_encoder(ff::AVCodecID::AV_CODEC_ID_PNG);
        if codec.is_null() {
            bail!("avcodec_find_encoder: no PNG encoder");
        }
        let e = Enc {
            ctx: ff::avcodec_alloc_context3(codec),
            frame: ff::av_frame_alloc(),
            pkt: ff::av_packet_alloc(),
        };
        if e.ctx.is_null() || e.frame.is_null() || e.pkt.is_null() {
            bail!("png encode: allocation failed");
        }
        (*e.ctx).width = w as i32;
        (*e.ctx).height = h as i32;
        (*e.ctx).pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_RGB24;
        (*e.ctx).time_base = ff::AVRational { num: 1, den: 1 };
        let r = ff::avcodec_open2(e.ctx, codec, ptr::null_mut());
        if r < 0 {
            bail!("avcodec_open2: libavcodec error {r}");
        }
        (*e.frame).format = ff::AVPixelFormat::AV_PIX_FMT_RGB24 as i32;
        (*e.frame).width = w as i32;
        (*e.frame).height = h as i32;
        let r = ff::av_frame_get_buffer(e.frame, 0);
        if r < 0 {
            bail!("av_frame_get_buffer: libavcodec error {r}");
        }
        let ls = (*e.frame).linesize[0];
        if ls < row as i32 || (*e.frame).data[0].is_null() {
            bail!("av_frame_get_buffer: unexpected linesize {ls}");
        }
        for y in 0..h as usize {
            let dst = (*e.frame).data[0].add(y * ls as usize);
            ptr::copy_nonoverlapping(rgb.as_ptr().add(y * row), dst, row);
        }
        (*e.frame).pts = 0;
        let r = ff::avcodec_send_frame(e.ctx, e.frame);
        if r < 0 {
            bail!("avcodec_send_frame: libavcodec error {r}");
        }
        let r = ff::avcodec_send_frame(e.ctx, ptr::null());
        if r < 0 {
            bail!("avcodec_send_frame(flush): libavcodec error {r}");
        }
        let mut png = Vec::new();
        loop {
            let r = ff::avcodec_receive_packet(e.ctx, e.pkt);
            if r == ff::AVERROR(libc::EAGAIN) || r == ff::AVERROR_EOF {
                break;
            }
            if r < 0 {
                bail!("avcodec_receive_packet: libavcodec error {r}");
            }
            let p = &*e.pkt;
            if p.size > 0 && !p.data.is_null() {
                png.extend_from_slice(std::slice::from_raw_parts(p.data, p.size as usize));
            }
            ff::av_packet_unref(e.pkt);
        }
        if png.is_empty() {
            bail!("avcodec_receive_packet: no packet");
        }
        Ok(png)
    }
}

/// Why a screenshot has no PNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShotError {
    /// Still over the cap at a quarter of the size.
    TooLarge,
    /// libavcodec failed: the step and its error code.
    Encode(String),
}

impl ShotError {
    /// The `shot_result.code`.
    fn code(&self) -> &'static str {
        match self {
            ShotError::TooLarge => code::TOO_LARGE,
            ShotError::Encode(_) => code::ENCODE_FAILED,
        }
    }
}

impl fmt::Display for ShotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShotError::TooLarge => f.write_str("picture too large even at a quarter of its size"),
            ShotError::Encode(e) => write!(f, "PNG encode failed: {e}"),
        }
    }
}

/// The frame as a PNG of at most `cap` bytes and its scale: 1, else halved (2), else halved
/// again (4); [`ShotError::TooLarge`] past that.
pub fn shot_png(f: &Nv12Frame, cap: usize) -> Result<(Vec<u8>, u32), ShotError> {
    let (mut rgb, mut w, mut h) = (to_rgb(f), f.w, f.h);
    let mut scale = 1;
    loop {
        let png = encode_png(&rgb, w, h).map_err(|e| ShotError::Encode(format!("{e:#}")))?;
        if png.len() <= cap {
            return Ok((png, scale));
        }
        if scale == 4 {
            return Err(ShotError::TooLarge);
        }
        tracing::debug!(scale, bytes = png.len(), cap, "shot over the cap; halving");
        (rgb, w, h) = halve(&rgb, w, h);
        scale *= 2;
    }
}

/// What the worker runs for one shot (tests hold it back with a gate).
type EncodeFn = Arc<dyn Fn(&Nv12Frame, usize) -> Result<(Vec<u8>, u32), ShotError> + Send + Sync>;

/// Runs the worker's body (tests wrap it to capture its logs).
type WorkerWrap = Box<dyn FnOnce(Box<dyn FnOnce() + Send>) + Send>;

/// One shot for the worker.
struct Job {
    win: u32,
    id: u64,
    frame: Arc<Nv12Frame>,
    cap: usize,
}

/// Answers `shot` requests with the latest frame (see the module docs).
///
/// [`ShotServer::request`] runs on the socket reader and never blocks: it answers `no_picture`
/// or `busy` itself and hands anything else to its one worker thread `lantern-shot` (started
/// with the first picture to encode, ended when the server is dropped).
pub struct ShotServer {
    out: mpsc::Sender<Frame>,
    latest: Mutex<Option<Arc<Nv12Frame>>>,
    /// A shot is being encoded (set by `request`, cleared by the worker before it replies).
    busy: Arc<AtomicBool>,
    cap: usize,
    encode: EncodeFn,
    wrap: Mutex<Option<WorkerWrap>>,
    worker: Mutex<Option<mpsc::SyncSender<Job>>>,
}

impl ShotServer {
    /// `out` is the window's writer: replies go there on the window's stream.
    pub fn new(out: mpsc::Sender<Frame>) -> Self {
        Self {
            out,
            latest: Mutex::new(None),
            busy: Arc::default(),
            cap: MAX_SHOT_PNG,
            encode: Arc::new(shot_png),
            wrap: Mutex::new(None),
            worker: Mutex::new(None),
        }
    }

    /// The cap on the PNG's size (tests; [`MAX_SHOT_PNG`] otherwise).
    pub fn set_cap(&mut self, cap: usize) {
        self.cap = cap;
    }

    #[cfg(test)]
    fn set_encoder(&mut self, e: EncodeFn) {
        self.encode = e;
    }

    #[cfg(test)]
    fn set_worker_wrap(&mut self, w: WorkerWrap) {
        *self.wrap.get_mut().unwrap() = Some(w);
    }

    /// Keeps `f` as the latest frame.
    pub fn frame(&self, f: Arc<Nv12Frame>) {
        *self.latest.lock().unwrap() = Some(f);
    }

    /// Answers `shot{id}` for window `win`. Never blocks: `no_picture` and `busy` are answered
    /// here, a picture is encoded on the worker.
    pub fn request(&self, win: u32, id: u64) {
        let Some(frame) = self.latest.lock().unwrap().clone() else {
            tracing::debug!(win, id, "shot: no picture yet");
            send_result(
                &self.out,
                win,
                id,
                (0, 0),
                Err(("no picture yet", code::NO_PICTURE)),
            );
            return;
        };
        let size = (frame.w, frame.h);
        if self.busy.swap(true, Ordering::AcqRel) {
            tracing::debug!(win, id, "shot: busy with another");
            let error = "busy with another screenshot";
            send_result(&self.out, win, id, size, Err((error, code::BUSY)));
            return;
        }
        let job = Job {
            win,
            id,
            frame,
            cap: self.cap,
        };
        let refused = match self.worker() {
            Some(worker) => worker.try_send(job).is_err(),
            None => true,
        };
        if refused {
            self.busy.store(false, Ordering::Release);
            tracing::warn!(win, id, "shot: the worker is gone");
            let error = "screenshot worker unavailable";
            send_result(&self.out, win, id, size, Err((error, code::ENCODE_FAILED)));
        }
    }

    /// The worker's queue, starting the worker the first time.
    fn worker(&self) -> Option<mpsc::SyncSender<Job>> {
        let mut worker = self.worker.lock().unwrap();
        if worker.is_none() {
            let (tx, rx) = mpsc::sync_channel::<Job>(1);
            let (out, busy, encode) = (self.out.clone(), self.busy.clone(), self.encode.clone());
            let body: Box<dyn FnOnce() + Send> = Box::new(move || work(rx, out, busy, encode));
            let wrap = self.wrap.lock().unwrap().take();
            let spawned = std::thread::Builder::new()
                .name("lantern-shot".into())
                .spawn(move || match wrap {
                    Some(wrap) => wrap(body),
                    None => body(),
                });
            match spawned {
                Ok(_) => *worker = Some(tx),
                Err(error) => {
                    tracing::warn!(%error, "could not start the shot worker");
                    return None;
                }
            }
        }
        worker.clone()
    }
}

/// The worker: one shot at a time until the server is dropped.
fn work(
    rx: mpsc::Receiver<Job>,
    out: mpsc::Sender<Frame>,
    busy: Arc<AtomicBool>,
    encode: EncodeFn,
) {
    while let Ok(job) = rx.recv() {
        let started = std::time::Instant::now();
        let size = (job.frame.w, job.frame.h);
        // A panic must not leave the server busy forever (its message is not formatted: it
        // could name pixel data in a future bug).
        let res =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| encode(&job.frame, job.cap)))
                .unwrap_or_else(|_| Err(ShotError::Encode("panic while encoding".into())));
        drop(job.frame);
        let ms = started.elapsed().as_millis() as u64;
        let (win, id) = (job.win, job.id);
        match &res {
            Ok((png, scale)) => {
                tracing::info!(
                    win,
                    id,
                    w = size.0,
                    h = size.1,
                    scale,
                    bytes = png.len(),
                    ms,
                    "shot"
                )
            }
            Err(error) => {
                tracing::warn!(win, id, w = size.0, h = size.1, ms, %error, "shot failed")
            }
        }
        busy.store(false, Ordering::Release);
        match res {
            Ok((png, scale)) => send_png(&out, win, id, size, png, scale),
            Err(e) => send_result(&out, win, id, size, Err((&e.to_string(), e.code()))),
        }
    }
}

fn send_png(
    out: &mpsc::Sender<Frame>,
    win: u32,
    id: u64,
    size: (u32, u32),
    png: Vec<u8>,
    scale: u32,
) {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(png);
    send_result(out, win, id, size, Ok((ShotPng::new(b64), scale)));
}

/// Sends `shot_result{id}` on stream `win`: the PNG and its scale, or `(error, code)`.
fn send_result(
    out: &mpsc::Sender<Frame>,
    win: u32,
    id: u64,
    (w, h): (u32, u32),
    res: std::result::Result<(ShotPng, u32), (&str, &str)>,
) {
    let c = match res {
        Ok((png, scale)) => Control::ShotResult {
            id,
            w,
            h,
            scale,
            png: Some(png),
            error: None,
            code: None,
        },
        Err((error, c)) => Control::ShotResult {
            id,
            w,
            h,
            scale: 1,
            png: None,
            error: Some(error.to_owned()),
            code: Some(c.to_owned()),
        },
    };
    let _ = out.send(Frame {
        kind: Kind::Control,
        stream: win,
        payload: c.encode(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::decode::{Colour, Matrix};
    use base64::Engine as _;
    use std::time::Duration;

    const SECRET: &str = "zq7-agent-secret-5813";
    const WAIT: Duration = Duration::from_secs(10);

    /// A frame of `w`×`h` with Y, U and V from the closures (U/V per 2×2 block).
    fn frame_with(
        w: u32,
        h: u32,
        colour: Colour,
        y: impl Fn(u32, u32) -> u8,
        uv: impl Fn(u32, u32) -> (u8, u8),
    ) -> Nv12Frame {
        // Strides wider than the picture, as decoders give them.
        let (ys, uvs) = (w + 7, w.div_ceil(2) * 2 + 5);
        let mut f = Nv12Frame {
            w,
            h,
            y: vec![0xEE; (ys * h) as usize],
            uv: vec![0xEE; (uvs * h.div_ceil(2)) as usize],
            y_stride: ys,
            uv_stride: uvs,
            colour,
        };
        for r in 0..h {
            for c in 0..w {
                f.y[(r * ys + c) as usize] = y(c, r);
            }
        }
        for r in 0..h.div_ceil(2) {
            for c in 0..w.div_ceil(2) {
                let (u, v) = uv(c, r);
                f.uv[(r * uvs + 2 * c) as usize] = u;
                f.uv[(r * uvs + 2 * c + 1) as usize] = v;
            }
        }
        f
    }

    /// Deterministic noise (an LCG), so oversize tests are reproducible.
    fn noise(seed: u32) -> impl Fn(u32, u32) -> u8 {
        move |x, y| {
            let mut s = seed ^ x.wrapping_mul(0x9E37_79B9) ^ y.wrapping_mul(0x85EB_CA6B);
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            s ^= s >> 15;
            s = s.wrapping_mul(0x2C1B_3C6D);
            (s >> 16) as u8
        }
    }

    /// Decodes a PNG with libavcodec's PNG decoder to RGB24 (`w`, `h`, rows of `w*3`).
    fn decode_png(png: &[u8]) -> (u32, u32, Vec<u8>) {
        struct D {
            ctx: *mut ff::AVCodecContext,
            pkt: *mut ff::AVPacket,
            frame: *mut ff::AVFrame,
        }
        impl Drop for D {
            fn drop(&mut self) {
                // SAFETY: owned pointers (or null); the free functions accept null.
                unsafe {
                    ff::av_frame_free(&mut self.frame);
                    ff::av_packet_free(&mut self.pkt);
                    ff::avcodec_free_context(&mut self.ctx);
                }
            }
        }
        // SAFETY: plain libavcodec decoding; every pointer is checked and freed by `D`.
        unsafe {
            let codec = ff::avcodec_find_decoder(ff::AVCodecID::AV_CODEC_ID_PNG);
            assert!(!codec.is_null(), "no PNG decoder");
            let d = D {
                ctx: ff::avcodec_alloc_context3(codec),
                pkt: ff::av_packet_alloc(),
                frame: ff::av_frame_alloc(),
            };
            assert!(!d.ctx.is_null() && !d.pkt.is_null() && !d.frame.is_null());
            assert!(ff::avcodec_open2(d.ctx, codec, ptr::null_mut()) >= 0);
            assert!(ff::av_new_packet(d.pkt, png.len() as i32) >= 0);
            ptr::copy_nonoverlapping(png.as_ptr(), (*d.pkt).data, png.len());
            assert!(ff::avcodec_send_packet(d.ctx, d.pkt) >= 0, "send_packet");
            ff::av_packet_unref(d.pkt);
            assert!(
                ff::avcodec_receive_frame(d.ctx, d.frame) >= 0,
                "receive_frame"
            );
            let f = &*d.frame;
            assert_eq!(f.format, ff::AVPixelFormat::AV_PIX_FMT_RGB24 as i32);
            let (w, h) = (f.width as u32, f.height as u32);
            let mut out = Vec::with_capacity((w * h * 3) as usize);
            for row in 0..h as usize {
                let p = f.data[0].add(row * f.linesize[0] as usize);
                out.extend_from_slice(std::slice::from_raw_parts(p, w as usize * 3));
            }
            (w, h, out)
        }
    }

    fn ihdr(png: &[u8]) -> (u32, u32, u8, u8) {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
        assert_eq!(&png[12..16], b"IHDR");
        let be = |o: usize| u32::from_be_bytes(png[o..o + 4].try_into().unwrap());
        (be(16), be(20), png[24], png[25])
    }

    fn shot_result(frame: &Frame) -> Control {
        assert_eq!(frame.kind, Kind::Control);
        Control::decode(&frame.payload).expect("a control")
    }

    #[test]
    fn rgb_matches_the_shader() {
        let ys = [16u8, 100, 200, 235];
        for colour in [
            Colour {
                matrix: Matrix::Bt601,
                full_range: false,
            },
            Colour {
                matrix: Matrix::Bt709,
                full_range: true,
            },
        ] {
            let (u, v) = (90u8, 240u8);
            let f = frame_with(2, 2, colour, |x, y| ys[(y * 2 + x) as usize], |_, _| (u, v));
            let rgb = to_rgb(&f);
            assert_eq!(rgb.len(), 2 * 2 * 3);
            let p = colour_params(colour);
            for (i, &y) in ys.iter().enumerate() {
                let want = yuv_to_rgb(p, y, u, v).map(|x| (x * 255.0 + 0.5) as u8);
                assert_eq!(rgb[i * 3..i * 3 + 3], want, "{colour:?} pixel {i}");
            }
        }
    }

    #[test]
    fn png_roundtrip() {
        let (w, h) = (64u32, 48u32);
        let mut rgb = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgb.extend_from_slice(&[(x * 4) as u8, (y * 5) as u8, ((x + y) * 2) as u8]);
            }
        }
        let png = encode_png(&rgb, w, h).expect("encode");
        assert_eq!(ihdr(&png), (64, 48, 8, 2), "IHDR w, h, depth, colour type");
        let (dw, dh, back) = decode_png(&png);
        assert_eq!((dw, dh), (w, h));
        assert!(back == rgb, "decoded RGB differs");
        // A wrong size is refused, not read out of bounds.
        assert!(encode_png(&rgb, w + 1, h).is_err());
        assert!(encode_png(&[], 0, 0).is_err());
    }

    #[test]
    fn oversize_png_is_halved_and_scaled() {
        let f = frame_with(512, 512, Colour::default(), noise(1), |x, y| {
            (noise(2)(x, y), noise(3)(x, y))
        });
        let cap = 64 << 10;
        let (png, scale) = shot_png(&f, cap).expect("fits after halving");
        assert!(scale == 2 || scale == 4, "scale {scale}");
        assert!(png.len() <= cap, "{} bytes over the cap", png.len());
        let side = 512u32.div_ceil(scale);
        assert_eq!(ihdr(&png).0, side);
        assert_eq!(ihdr(&png).1, side);
        // The full-size picture is over the cap: scale 1 would have been wrong.
        assert!(encode_png(&to_rgb(&f), 512, 512).unwrap().len() > cap);
        assert_eq!(shot_png(&f, 100), Err(ShotError::TooLarge));
        // A small picture under the cap stays at scale 1.
        let small = frame_with(16, 16, Colour::default(), |_, _| 128, |_, _| (128, 128));
        assert_eq!(shot_png(&small, MAX_SHOT_PNG).unwrap().1, 1);
    }

    #[test]
    fn halve_odd_sizes() {
        // 3×3, channel value = 10 * index (+ channel); index = y*3 + x.
        let mut rgb = Vec::new();
        for i in 0..9u8 {
            rgb.extend_from_slice(&[10 * i, 10 * i + 1, 10 * i + 2]);
        }
        let (out, w, h) = halve(&rgb, 3, 3);
        assert_eq!((w, h), (2, 2));
        let px = |i: usize| [out[i * 3], out[i * 3 + 1], out[i * 3 + 2]];
        // Top-left: indices 0,1,3,4 → mean 20.
        assert_eq!(px(0), [20, 21, 22]);
        // Top-right (odd column): indices 2,5 → mean 35.
        assert_eq!(px(1), [35, 36, 37]);
        // Bottom-left (odd row): indices 6,7 → mean 65.
        assert_eq!(px(2), [65, 66, 67]);
        // Bottom-right corner: index 8 alone.
        assert_eq!(px(3), [80, 81, 82]);
        // Rounding: 1,2 → 2 (1.5 rounds up); 1×1 stays.
        assert_eq!(halve(&[1, 1, 1, 2, 2, 2], 2, 1), (vec![2, 2, 2], 1, 1));
        assert_eq!(halve(&[7, 8, 9], 1, 1), (vec![7, 8, 9], 1, 1));
    }

    #[test]
    fn server_replies_by_id_and_stream() {
        let (tx, rx) = mpsc::channel();
        let server = ShotServer::new(tx);
        server.request(3, 5);
        let got = rx.recv_timeout(WAIT).expect("a reply");
        assert_eq!(got.stream, 3);
        assert_eq!(
            shot_result(&got),
            Control::ShotResult {
                id: 5,
                w: 0,
                h: 0,
                scale: 1,
                png: None,
                error: Some("no picture yet".into()),
                code: Some(code::NO_PICTURE.into()),
            }
        );
        let f = frame_with(
            40,
            30,
            Colour::default(),
            |x, y| (x * 5 + y) as u8,
            |_, _| (120, 140),
        );
        let want_rgb = to_rgb(&f);
        server.frame(Arc::new(f));
        server.request(3, 6);
        let got = rx.recv_timeout(WAIT).expect("a reply");
        assert_eq!(got.stream, 3);
        let Control::ShotResult {
            id,
            w,
            h,
            scale,
            png: Some(png),
            error: None,
            code: None,
        } = shot_result(&got)
        else {
            panic!("not a PNG result: {:?}", shot_result(&got));
        };
        assert_eq!((id, w, h, scale), (6, 40, 30, 1));
        let png = base64::engine::general_purpose::STANDARD
            .decode(png.expose())
            .expect("base64");
        let (dw, dh, rgb) = decode_png(&png);
        assert_eq!((dw, dh), (40, 30));
        assert!(rgb == want_rgb, "decoded picture differs");
        // Exactly one reply per request: once the server is gone, nothing else arrives.
        drop(server);
        assert!(matches!(
            rx.recv_timeout(WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn too_large_and_encode_failed_have_their_codes() {
        let (tx, rx) = mpsc::channel();
        let mut server = ShotServer::new(tx);
        server.set_cap(10);
        let f = frame_with(8, 6, Colour::default(), |_, _| 50, |_, _| (128, 128));
        server.frame(Arc::new(f));
        server.request(2, 9);
        let Control::ShotResult {
            id,
            w,
            h,
            png,
            code: c,
            error,
            ..
        } = shot_result(&rx.recv_timeout(WAIT).unwrap())
        else {
            panic!("not a shot_result");
        };
        assert_eq!((id, w, h, png), (9, 8, 6, None));
        assert_eq!(c.as_deref(), Some(code::TOO_LARGE));
        assert!(error.is_some());
        // An empty (0×0) frame cannot be encoded: encode_failed.
        server.set_cap(MAX_SHOT_PNG);
        server.frame(Arc::new(Nv12Frame {
            w: 0,
            h: 0,
            y: vec![],
            uv: vec![],
            y_stride: 0,
            uv_stride: 0,
            colour: Colour::default(),
        }));
        server.request(2, 10);
        let Control::ShotResult { id, code: c, .. } = shot_result(&rx.recv_timeout(WAIT).unwrap())
        else {
            panic!("not a shot_result");
        };
        assert_eq!((id, c.as_deref()), (10, Some(code::ENCODE_FAILED)));
    }

    #[test]
    fn encode_runs_off_the_reader_thread() {
        let (tx, rx) = mpsc::channel();
        let mut server = ShotServer::new(tx);
        // The worker's frame source is held at a gate until the test opens it (a bounded wait,
        // so encoding on the caller's thread fails the test instead of hanging it).
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let gate_rx = Mutex::new(gate_rx);
        let (seen_tx, seen_rx) = mpsc::channel();
        server.set_encoder(Arc::new(move |f: &Nv12Frame, cap: usize| {
            let me = std::thread::current();
            let _ = seen_tx.send((me.id(), me.name().map(str::to_owned)));
            let _ = gate_rx.lock().unwrap().recv_timeout(Duration::from_secs(3));
            shot_png(f, cap)
        }));
        server.frame(Arc::new(frame_with(
            16,
            16,
            Colour::default(),
            |_, _| 90,
            |_, _| (128, 128),
        )));
        let caller = std::thread::current().id();
        server.request(4, 1);
        // `request` returned while the encode is held: it runs on the worker.
        let (on, name) = seen_rx.recv_timeout(WAIT).expect("the worker started");
        assert_ne!(on, caller, "the encode ran on the caller's (reader) thread");
        assert_eq!(name.as_deref(), Some("lantern-shot"));
        // A second request while the first encodes: `busy` at once, on the caller's thread.
        server.request(4, 2);
        let busy = rx
            .try_recv()
            .expect("busy is answered before request returns");
        assert_eq!(busy.stream, 4);
        let Control::ShotResult {
            id,
            w,
            h,
            png,
            code: c,
            ..
        } = shot_result(&busy)
        else {
            panic!("not a shot_result");
        };
        assert_eq!(
            (id, w, h, png, c.as_deref()),
            (2, 16, 16, None, Some(code::BUSY))
        );
        gate_tx.send(()).unwrap();
        let done = rx.recv_timeout(WAIT).expect("the held shot finishes");
        let Control::ShotResult { id, png, .. } = shot_result(&done) else {
            panic!("not a shot_result");
        };
        assert_eq!(id, 1);
        assert!(png.is_some());
        // Not busy any more: the next request is encoded.
        gate_tx.send(()).unwrap();
        server.request(4, 3);
        let next = rx.recv_timeout(WAIT).expect("a third reply");
        assert!(matches!(
            shot_result(&next),
            Control::ShotResult {
                id: 3,
                png: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn shot_logs_no_pixels() {
        let secret = SECRET.as_bytes();
        // The Y plane spells the secret, row after row; the chroma too.
        let f = frame_with(
            secret.len() as u32,
            8,
            Colour::default(),
            |x, _| secret[x as usize],
            |x, _| (secret[x as usize], secret[x as usize + 1]),
        );
        let (tx, rx) = mpsc::channel();
        let mut server = ShotServer::new(tx);
        // The worker's log lines go to this test's capture too.
        let (log_tx, log_rx) = mpsc::channel();
        server.set_worker_wrap(Box::new(move |body| {
            crate::test_log::logs(|log| {
                let _ = log_tx.send(log.clone());
                body()
            })
        }));
        crate::test_log::logs(|log| {
            server.request(7, 1); // no picture yet
            server.frame(Arc::new(f));
            server.set_cap(100); // too large
            server.request(7, 2);
            // The worker starts with the first picture to encode.
            let worker_log = log_rx.recv_timeout(WAIT).expect("the worker's log");
            let _ = rx.recv_timeout(WAIT).unwrap();
            let _ = rx.recv_timeout(WAIT).unwrap();
            server.set_cap(MAX_SHOT_PNG);
            server.request(7, 3);
            let reply = rx.recv_timeout(WAIT).unwrap();
            let c = shot_result(&reply);
            let Control::ShotResult { png: Some(png), .. } = &c else {
                panic!("no PNG");
            };
            let b64 = png.expose().to_owned();
            let raw = base64::engine::general_purpose::STANDARD
                .decode(&b64)
                .unwrap();
            // Every Debug of the reply: sizes only.
            let debug = format!("{c:?} {png:?}");
            assert!(debug.contains(&format!("ShotPng({} bytes)", b64.len())));
            drop(server); // the worker ends; its log is complete
            let all = format!("{}{}{debug}", log.text(), worker_log.text());
            assert!(
                log.text().contains("shot: no picture yet"),
                "{}",
                log.text()
            );
            // The worker's lines were captured: the too-large failure and the shot's sizes.
            let worker = worker_log.text();
            assert!(worker.contains("shot failed"), "{worker}");
            assert!(worker.contains(&format!("bytes={}", raw.len())), "{worker}");
            assert!(!all.contains(SECRET), "the frame's bytes leaked");
            // The base64 past its fixed PNG header, and any run of the PNG's body bytes.
            assert!(!all.contains(&b64[24..]), "the PNG's base64 leaked");
            assert!(
                !all.contains(&b64[24..64]),
                "a piece of the PNG's base64 leaked"
            );
            let body = format!("{:?}", &raw[33..49]);
            assert!(!all.contains(&body[1..body.len() - 1]), "PNG bytes leaked");
            let secret_bytes = format!("{:?}", &secret[..8]);
            assert!(
                !all.contains(&secret_bytes[1..secret_bytes.len() - 1]),
                "pixel bytes leaked"
            );
        });
    }
}
