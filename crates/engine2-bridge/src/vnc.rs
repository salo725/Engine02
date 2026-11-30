//! Pure-Rust RFB (VNC) client - the guest screen bridge.
//!
//! Engine02 renders the Android screen inside the Rust UI by talking RFB 3.8
//! to QEMU's built-in VNC server (`-vnc 127.0.0.1:N`). We negotiate Raw
//! encoding with a fixed little-endian BGRX 32bpp pixel format, which keeps
//! the decoder trivial and avoids any dependency on libvncclient.
//!
//! All RFB integers are big-endian EXCEPT the pixel-format fields, which are
//! little-endian per RFC 6143.

use anyhow::{anyhow, bail, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// X11 keysyms used for keyboard forwarding.
pub const KEY_SPACE: u32 = 0x0020;
pub const KEY_TAB: u32 = 0xff09;
pub const KEY_ENTER: u32 = 0xff0d;
pub const KEY_ESCAPE: u32 = 0xff1b;
pub const KEY_BACKSPACE: u32 = 0xff08;
pub const KEY_LEFT: u32 = 0xff51;
pub const KEY_UP: u32 = 0xff52;
pub const KEY_RIGHT: u32 = 0xff53;
pub const KEY_DOWN: u32 = 0xff54;
pub const KEY_SHIFT: u32 = 0xffe1;
pub const KEY_CTRL: u32 = 0xffe3;
pub const KEY_ALT: u32 = 0xffe9;

/// Map a lowercase letter/digit to its keysym (ASCII range).
pub fn ascii_keysym(c: u8) -> u32 {
    c as u32
}

/// Map an `egui::Key`-agnostic name (used by keymap profiles) to a keysym.
pub fn named_keysym(name: &str) -> Option<u32> {
    let n = name.to_ascii_lowercase();
    let k = match n.as_str() {
        "space" => KEY_SPACE,
        "enter" | "return" => KEY_ENTER,
        "escape" | "esc" => KEY_ESCAPE,
        "tab" => KEY_TAB,
        "backspace" => KEY_BACKSPACE,
        "left" => KEY_LEFT,
        "up" => KEY_UP,
        "right" => KEY_RIGHT,
        "down" => KEY_DOWN,
        "shift" => KEY_SHIFT,
        "ctrl" | "control" => KEY_CTRL,
        "alt" => KEY_ALT,
        s if s.len() == 1 => s.as_bytes()[0] as u32,
        _ => return None,
    };
    Some(k)
}

/// Convert a Raw-encoded BGRX 32bpp buffer into RGBA.
pub fn bgrx_to_rgba(src: &[u8]) -> Vec<u8> {
    let n = src.len() / 4;
    let mut out = Vec::with_capacity(n * 4);
    for px in src.chunks_exact(4) {
        out.push(px[2]); // R
        out.push(px[1]); // G
        out.push(px[0]); // B
        out.push(255); // A
    }
    out
}

/// A decoded framebuffer rectangle in RGBA.
#[derive(Debug, Clone)]
pub struct VncRect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub enum VncMessage {
    Update(Vec<VncRect>),
    Bell,
    CutText(String),
    /// No data available within the read timeout.
    Idle,
}

/// Input the UI can inject into the guest.
#[derive(Debug, Clone)]
pub enum ToVnc {
    Pointer { mask: u8, x: u16, y: u16 },
    Key { down: bool, keysym: u32 },
    Refresh,
}

pub struct VncSession {
    stream: TcpStream,
    pub width: u16,
    pub height: u16,
    #[allow(dead_code)]
    name: String,
}

impl VncSession {
    /// Connect and negotiate RFB 3.8 with security type None.
    pub fn connect(addr: &str, timeout: Duration) -> Result<Self> {
        let mut s = TcpStream::connect(addr).map_err(|e| anyhow!("VNC connect {addr}: {e}"))?;
        s.set_read_timeout(Some(timeout))?;
        s.set_write_timeout(Some(timeout))?;
        let _ = s.set_nodelay(true);

        let mut ver = [0u8; 12];
        s.read_exact(&mut ver)?;
        s.write_all(b"RFB 003.008\n")?;

        // Security types offered.
        let mut n = [0u8; 1];
        s.read_exact(&mut n)?;
        let n = n[0] as usize;
        if n == 0 {
            bail!("VNC server refused the connection");
        }
        let mut types = vec![0u8; n];
        s.read_exact(&mut types)?;
        if !types.contains(&1) {
            bail!("VNC: no 'None' security type offered (got {types:?})");
        }
        s.write_all(&[1u8])?;
        // RFB 3.8 sends a SecurityResult after the client picks a type.
        let mut res = [0u8; 4];
        s.read_exact(&mut res)?;
        if u32::from_be_bytes(res) != 0 {
            bail!("VNC security negotiation failed");
        }

        // ClientInit: share the desktop.
        s.write_all(&[1u8])?;
        // ServerInit.
        let mut hdr = [0u8; 24];
        s.read_exact(&mut hdr)?;
        let width = u16::from_be_bytes([hdr[0], hdr[1]]);
        let height = u16::from_be_bytes([hdr[2], hdr[3]]);
        let name_len = u32::from_be_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
        let mut nameb = vec![0u8; name_len as usize];
        s.read_exact(&mut nameb)?;

        let mut sess = Self {
            stream: s,
            width,
            height,
            name: String::from_utf8_lossy(&nameb).into_owned(),
        };
        sess.set_pixel_format()?;
        sess.set_encodings_raw()?;
        Ok(sess)
    }

    /// Request BGRX 32bpp little-endian (u16 fields of the pixel format are LE).
    fn set_pixel_format(&mut self) -> Result<()> {
        let mut m = Vec::with_capacity(20);
        m.push(0u8);
        m.extend_from_slice(&[0u8, 0, 0]);
        m.push(32); // bits-per-pixel
        m.push(24); // depth
        m.push(0); // big-endian flag
        m.push(1); // true-colour flag
        m.extend_from_slice(&255u16.to_le_bytes()); // red-max
        m.extend_from_slice(&255u16.to_le_bytes()); // green-max
        m.extend_from_slice(&255u16.to_le_bytes()); // blue-max
        m.push(16); // red-shift
        m.push(8); // green-shift
        m.push(0); // blue-shift
        m.extend_from_slice(&[0u8, 0, 0]);
        self.stream.write_all(&m)?;
        Ok(())
    }

    /// Only Raw encoding; we never asked for pseudo-encodings so none arrive.
    fn set_encodings_raw(&mut self) -> Result<()> {
        let mut m = vec![2u8, 0];
        m.extend_from_slice(&1u16.to_be_bytes());
        m.extend_from_slice(&0i32.to_be_bytes());
        self.stream.write_all(&m)?;
        Ok(())
    }

    pub fn request_framebuffer(&mut self, incremental: bool) -> Result<()> {
        let mut m = vec![3u8, incremental as u8];
        m.extend_from_slice(&0u16.to_be_bytes());
        m.extend_from_slice(&0u16.to_be_bytes());
        m.extend_from_slice(&self.width.to_be_bytes());
        m.extend_from_slice(&self.height.to_be_bytes());
        self.stream.write_all(&m)?;
        Ok(())
    }

    pub fn send_pointer(&mut self, mask: u8, x: u16, y: u16) -> Result<()> {
        let mut m = vec![5u8, mask];
        m.extend_from_slice(&x.to_be_bytes());
        m.extend_from_slice(&y.to_be_bytes());
        self.stream.write_all(&m)?;
        Ok(())
    }

    pub fn send_key(&mut self, down: bool, keysym: u32) -> Result<()> {
        let mut m = vec![4u8, down as u8, 0u8, 0u8];
        m.extend_from_slice(&keysym.to_be_bytes());
        self.stream.write_all(&m)?;
        Ok(())
    }

    /// Read and decode the next message from the server.
    pub fn read_message(&mut self) -> Result<VncMessage> {
        let mut t = [0u8; 1];
        match self.stream.read_exact(&mut t) {
            Ok(()) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                return Ok(VncMessage::Idle)
            }
            Err(e) => return Err(e.into()),
        }
        match t[0] {
            0 => {
                let mut h = [0u8; 3];
                self.stream.read_exact(&mut h)?;
                let n = u16::from_be_bytes([h[1], h[2]]) as usize;
                let mut rects = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    let mut rh = [0u8; 12];
                    self.stream.read_exact(&mut rh)?;
                    let x = u16::from_be_bytes([rh[0], rh[1]]);
                    let y = u16::from_be_bytes([rh[2], rh[3]]);
                    let w = u16::from_be_bytes([rh[4], rh[5]]);
                    let hh = u16::from_be_bytes([rh[6], rh[7]]);
                    let enc = i32::from_be_bytes([rh[8], rh[9], rh[10], rh[11]]);
                    if enc != 0 {
                        bail!("VNC: unexpected encoding {enc} (only Raw is supported)");
                    }
                    let px = w as usize * hh as usize * 4;
                    let mut buf = vec![0u8; px];
                    self.stream.read_exact(&mut buf)?;
                    rects.push(VncRect {
                        x,
                        y,
                        w,
                        h: hh,
                        rgba: bgrx_to_rgba(&buf),
                    });
                }
                Ok(VncMessage::Update(rects))
            }
            1 => {
                // SetColourMapEntries (never sent in true-colour mode, but be safe).
                let mut h = [0u8; 5];
                self.stream.read_exact(&mut h)?;
                let ncol = u16::from_be_bytes([h[3], h[4]]) as usize;
                let mut skip = vec![0u8; ncol * 6];
                self.stream.read_exact(&mut skip)?;
                Ok(VncMessage::Bell)
            }
            2 => Ok(VncMessage::Bell),
            3 => {
                let mut l = [0u8; 4];
                self.stream.read_exact(&mut l)?;
                let len = u32::from_be_bytes(l) as usize;
                let mut b = vec![0u8; len];
                self.stream.read_exact(&mut b)?;
                Ok(VncMessage::CutText(
                    String::from_utf8_lossy(&b).into_owned(),
                ))
            }
            o => bail!("VNC: unknown message type {o}"),
        }
    }
}

// ---------------------------------------------------------------------------

/// Live guest framebuffer shared between the VNC reader thread and the UI.
pub struct FrameBuf {
    pub w: u16,
    pub h: u16,
    pub rgba: Vec<u8>,
    dirty: AtomicBool,
}

impl FrameBuf {
    pub fn new_empty() -> Self {
        Self {
            w: 0,
            h: 0,
            rgba: Vec::new(),
            dirty: AtomicBool::new(false),
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Relaxed)
    }

    pub fn clear_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::Relaxed)
    }

    pub fn apply(&mut self, rect: &VncRect) {
        if self.w == 0 || self.h == 0 || self.rgba.len() != self.w as usize * self.h as usize * 4 {
            return;
        }
        let (w, h) = (self.w as usize, self.h as usize);
        for row in 0..rect.h as usize {
            let gy = rect.y as usize + row;
            if gy >= h {
                break;
            }
            let src = (row * rect.w as usize) * 4;
            let dst = (gy * w + rect.x as usize) * 4;
            let span = (rect.w as usize * 4)
                .min(self.rgba.len() - dst.min(self.rgba.len()))
                .min(rect.rgba.len() - src);
            if span > 0 && dst + span <= self.rgba.len() {
                self.rgba[dst..dst + span].copy_from_slice(&rect.rgba[src..src + span]);
            }
        }
    }
}

/// Handle to the background VNC reader thread.
pub struct VncHandle {
    pub frame: Arc<Mutex<FrameBuf>>,
    pub input: Sender<ToVnc>,
    pub stop: Arc<AtomicBool>,
}

/// Spawn the VNC reader thread: it connects (with retries), decodes updates
/// into the shared [`FrameBuf`] and forwards UI input into the guest.
pub fn spawn(addr: String, log: Sender<String>, stop_flag: Arc<AtomicBool>) -> VncHandle {
    let frame = Arc::new(Mutex::new(FrameBuf::new_empty()));
    let (input_tx, input_rx) = std::sync::mpsc::channel::<ToVnc>();
    let frame2 = frame.clone();

    std::thread::Builder::new()
        .name("engine2-vnc".into())
        .spawn({
            let stop2 = stop_flag.clone();
            move || {
                vnc_thread_main(addr, frame2, input_rx, log, stop2);
            }
        })
        .ok();

    VncHandle {
        frame,
        input: input_tx,
        stop: stop_flag,
    }
}

fn vnc_thread_main(
    addr: String,
    frame: Arc<Mutex<FrameBuf>>,
    input_rx: Receiver<ToVnc>,
    log: Sender<String>,
    stop: Arc<AtomicBool>,
) {
    let _ = log.send(format!("VNC: connecting to {addr}"));
    let mut sess = None;
    for _ in 0..40 {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match VncSession::connect(&addr, Duration::from_secs(2)) {
            Ok(s) => {
                sess = Some(s);
                break;
            }
            Err(e) => {
                let _ = log.send(format!("VNC retry: {e}"));
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
    let Some(mut sess) = sess else {
        let _ = log.send("VNC: giving up, guest screen unavailable".into());
        return;
    };
    {
        let _ = log.send(format!(
            "VNC: connected, guest screen {}x{}",
            sess.width, sess.height
        ));
        let mut f = frame.lock().unwrap();
        *f = FrameBuf {
            w: sess.width,
            h: sess.height,
            rgba: vec![0u8; sess.width as usize * sess.height as usize * 4],
            dirty: AtomicBool::new(true),
        };
    }
    if sess.request_framebuffer(false).is_err() {
        let _ = log.send("VNC: initial update request failed".into());
        return;
    }
    let mut last_request = Instant::now();

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // Drain pending input events.
        while let Ok(msg) = input_rx.try_recv() {
            let r = match msg {
                ToVnc::Pointer { mask, x, y } => sess.send_pointer(mask, x, y),
                ToVnc::Key { down, keysym } => sess.send_key(down, keysym),
                ToVnc::Refresh => sess.request_framebuffer(false),
            };
            if let Err(e) = r {
                let _ = log.send(format!("VNC input error: {e}"));
            }
        }
        match sess.read_message() {
            Ok(VncMessage::Update(rects)) => {
                {
                    let mut f = frame.lock().unwrap();
                    for r in &rects {
                        f.apply(r);
                    }
                    f.dirty.store(true, Ordering::Relaxed);
                }
                last_request = Instant::now();
                if sess.request_framebuffer(true).is_err() {
                    break;
                }
            }
            Ok(VncMessage::Idle) => {
                if last_request.elapsed() > Duration::from_millis(500) {
                    let _ = sess.request_framebuffer(true);
                    last_request = Instant::now();
                }
            }
            Ok(_) => {}
            Err(e) => {
                let _ = log.send(format!("VNC stopped: {e}"));
                break;
            }
        }
    }
    let _ = log.send("VNC: reader thread exited".into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_conversion() {
        // BGRX: B,G,R,X
        let src = [1u8, 2, 3, 0, 10, 20, 30, 0];
        let out = bgrx_to_rgba(&src);
        assert_eq!(out, vec![3, 2, 1, 255, 30, 20, 10, 255]);
    }

    #[test]
    fn keysyms() {
        assert_eq!(named_keysym("w"), Some('w' as u32));
        assert_eq!(named_keysym("enter"), Some(KEY_ENTER));
        assert_eq!(named_keysym("left"), Some(KEY_LEFT));
        assert_eq!(named_keysym("bogus"), None);
    }

    #[test]
    fn frame_apply() {
        let mut f = FrameBuf {
            w: 4,
            h: 4,
            rgba: vec![0u8; 4 * 4 * 4],
            dirty: AtomicBool::new(false),
        };
        let rect = VncRect {
            x: 1,
            y: 1,
            w: 2,
            h: 1,
            rgba: vec![255u8; 2 * 4],
        };
        f.apply(&rect);
        assert_eq!(f.rgba[20], 255);
        assert_eq!(f.rgba[0], 0);
    }
}
