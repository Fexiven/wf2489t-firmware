// ASH (Asynchronous Serial Host, Silicon Labs UG101) link layer to the EFR32 NCP.
// Frames: control byte + data + CRC-CCITT (big endian), byte stuffing, 0x7E flag.
// DATA frames carry randomized EZSP frames. One DATA frame in flight at a time
// (window 1): simple and plenty for a router. Software flow control (XON/XOFF) is
// done by the kernel tty (IXON/IXOFF); stuffing keeps 0x11/0x13 out of frames.
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::io::FromRawFd;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const FLAG: u8 = 0x7E;
const ESC: u8 = 0x7D;
const XON: u8 = 0x11;
const XOFF: u8 = 0x13;
const SUB: u8 = 0x18;
const CAN: u8 = 0x1A;
const RESERVED: [u8; 6] = [FLAG, ESC, XON, XOFF, SUB, CAN];

const ACK_TIMEOUT: Duration = Duration::from_millis(1600);
const MAX_TX_TRIES: usize = 5;

pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

/// XOR with the ASH pseudo-random sequence (same operation both ways).
pub fn randomize(data: &mut [u8]) {
    let mut r: u8 = 0x42;
    for b in data.iter_mut() {
        *b ^= r;
        r = if r & 1 != 0 { (r >> 1) ^ 0xB8 } else { r >> 1 };
    }
}

/// control + data + CRC, stuffed, with the trailing flag.
pub fn build(control: u8, data: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(data.len() + 3);
    f.push(control);
    f.extend_from_slice(data);
    let c = crc16(&f);
    f.push((c >> 8) as u8);
    f.push(c as u8);
    let mut out = Vec::with_capacity(f.len() * 2 + 1);
    for b in f {
        if RESERVED.contains(&b) {
            out.push(ESC);
            out.push(b ^ 0x20);
        } else {
            out.push(b);
        }
    }
    out.push(FLAG);
    out
}

pub fn data_frame(frm: u8, re_tx: bool, ack: u8, ezsp: &[u8]) -> Vec<u8> {
    let mut d = ezsp.to_vec();
    randomize(&mut d);
    build(((frm & 7) << 4) | ((re_tx as u8) << 3) | (ack & 7), &d)
}

pub fn ack_frame(ack: u8) -> Vec<u8> {
    build(0x80 | (ack & 7), &[])
}

pub fn nak_frame(ack: u8) -> Vec<u8> {
    build(0xA0 | (ack & 7), &[])
}

/// Byte stream -> frames (unstuffed, CRC checked). Bad frames are returned as Err.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
    esc: bool,
    discard: bool,
}

impl Decoder {
    pub fn push(&mut self, b: u8) -> Option<Result<Vec<u8>, ()>> {
        match b {
            CAN => {
                self.buf.clear();
                self.esc = false;
                self.discard = false;
                None
            }
            SUB => {
                self.discard = true;
                None
            }
            XON | XOFF => None,
            FLAG => {
                let f = std::mem::take(&mut self.buf);
                let bad = self.discard || self.esc;
                self.esc = false;
                self.discard = false;
                if f.is_empty() {
                    return None;
                }
                if bad || f.len() < 3 {
                    return Some(Err(()));
                }
                let n = f.len();
                let crc = u16::from_be_bytes([f[n - 2], f[n - 1]]);
                if crc16(&f[..n - 2]) != crc {
                    return Some(Err(()));
                }
                Some(Ok(f[..n - 2].to_vec()))
            }
            ESC => {
                self.esc = true;
                None
            }
            _ => {
                if self.buf.len() > 300 {
                    self.discard = true;
                } else if self.esc {
                    self.buf.push(b ^ 0x20);
                } else {
                    self.buf.push(b);
                }
                self.esc = false;
                None
            }
        }
    }
}

pub enum Up {
    Data(Vec<u8>),
    Fail(String),
}

#[derive(Default)]
struct St {
    tx_frm: u8,
    rx_ack: u8,
    acked: u8,
    nak: bool,
    reject: bool, // reject condition: a NAK was sent, no more until a good frame (ASH spec)
    rstack: Option<u8>,
    connected: bool,
    failed: Option<String>,
}

pub struct Ash {
    w: Mutex<File>,
    st: Mutex<St>,
    cv: Condvar,
    tx: Mutex<()>,
    up: Sender<Up>,
}

/// Open the serial port raw at `baud` (115200 only) with XON/XOFF, exclusive.
fn open_serial(path: &str) -> Result<i32, String> {
    let c = std::ffi::CString::new(path).unwrap();
    unsafe {
        let fd = libc::open(c.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if fd < 0 {
            return Err(format!("open {path}: {}", std::io::Error::last_os_error()));
        }
        if libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) != 0 {
            libc::close(fd);
            return Err(format!("{path} is in use by another program"));
        }
        libc::ioctl(fd, libc::TIOCEXCL);
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut t) != 0 {
            libc::close(fd);
            return Err(format!("tcgetattr {path}: {}", std::io::Error::last_os_error()));
        }
        libc::cfmakeraw(&mut t);
        libc::cfsetispeed(&mut t, libc::B115200);
        libc::cfsetospeed(&mut t, libc::B115200);
        t.c_cflag |= libc::CLOCAL | libc::CREAD;
        t.c_cflag &= !(libc::CRTSCTS | libc::CSTOPB | libc::PARENB);
        t.c_iflag |= libc::IXON | libc::IXOFF;
        t.c_iflag &= !libc::IXANY;
        t.c_cc[libc::VSTART] = XON;
        t.c_cc[libc::VSTOP] = XOFF;
        t.c_cc[libc::VMIN] = 0;
        t.c_cc[libc::VTIME] = 1; // read() returns after 0.1 s without data
        if libc::tcsetattr(fd, libc::TCSANOW, &t) != 0 {
            libc::close(fd);
            return Err(format!("tcsetattr {path}: {}", std::io::Error::last_os_error()));
        }
        libc::tcflush(fd, libc::TCIOFLUSH);
        Ok(fd)
    }
}

impl Ash {
    pub fn open(path: &str, up: Sender<Up>) -> Result<Arc<Ash>, String> {
        let fd = open_serial(path)?;
        let wfd = unsafe { libc::dup(fd) };
        if wfd < 0 {
            return Err("dup failed".into());
        }
        let ash = Arc::new(Ash {
            w: Mutex::new(unsafe { File::from_raw_fd(wfd) }),
            st: Mutex::new(St::default()),
            cv: Condvar::new(),
            tx: Mutex::new(()),
            up,
        });
        let a = ash.clone();
        let mut r = unsafe { File::from_raw_fd(fd) };
        std::thread::Builder::new().name("ash-rx".into()).spawn(move || {
            let mut dec = Decoder::default();
            let mut buf = [0u8; 256];
            loop {
                match r.read(&mut buf) {
                    Ok(n) => {
                        for &b in &buf[..n] {
                            match dec.push(b) {
                                Some(Ok(f)) => a.frame(&f),
                                Some(Err(())) => a.bad_frame(),
                                None => {}
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        a.fail(format!("serial read: {e}"));
                        return;
                    }
                }
            }
        }).map_err(|e| e.to_string())?;
        Ok(ash)
    }

    fn write(&self, bytes: &[u8]) {
        let mut w = self.w.lock().unwrap();
        if let Err(e) = w.write_all(bytes) {
            drop(w);
            self.fail(format!("serial write: {e}"));
        }
    }

    fn fail(&self, why: String) {
        let mut st = self.st.lock().unwrap();
        if st.failed.is_none() {
            st.failed = Some(why.clone());
            let _ = self.up.send(Up::Fail(why));
        }
        self.cv.notify_all();
    }

    fn bad_frame(&self) {
        let mut st = self.st.lock().unwrap();
        if st.reject { return }
        st.reject = true;
        let ack = st.rx_ack;
        drop(st);
        self.write(&nak_frame(ack));
    }

    fn frame(&self, f: &[u8]) {
        let c = f[0];
        if c & 0x80 == 0 {
            // DATA
            let frm = (c >> 4) & 7;
            let re_tx = c & 0x08 != 0;
            let mut st = self.st.lock().unwrap();
            st.acked = c & 7;
            if frm == st.rx_ack {
                st.reject = false;
                st.rx_ack = (frm + 1) & 7;
                let ack = st.rx_ack;
                self.cv.notify_all();
                drop(st);
                self.write(&ack_frame(ack));
                let mut d = f[1..].to_vec();
                randomize(&mut d);
                let _ = self.up.send(Up::Data(d));
            } else {
                let ack = st.rx_ack;
                // a retransmission of a frame we already have: just ACK it again;
                // out of sequence: NAK, but only once per reject condition
                let nak = !re_tx && !st.reject;
                if nak { st.reject = true }
                self.cv.notify_all();
                drop(st);
                if re_tx { self.write(&ack_frame(ack)) } else if nak { self.write(&nak_frame(ack)) }
            }
            return;
        }
        let mut st = self.st.lock().unwrap();
        match c & 0xE0 {
            0x80 => st.acked = c & 7,
            0xA0 => {
                st.acked = c & 7;
                st.nak = true;
            }
            _ => match c {
                0xC1 => {
                    let code = f.get(2).copied().unwrap_or(0);
                    if st.connected {
                        drop(st);
                        self.fail(format!("NCP reset itself (reset code 0x{code:02x})"));
                        return;
                    }
                    st.rstack = Some(code);
                }
                0xC2 => {
                    let code = f.get(2).copied().unwrap_or(0);
                    drop(st);
                    self.fail(format!("NCP reported ASH error 0x{code:02x}"));
                    return;
                }
                _ => {}
            },
        }
        self.cv.notify_all();
    }

    /// RST -> RSTACK. Returns the NCP reset code. Resets the frame counters.
    pub fn reset(&self) -> Result<u8, String> {
        for _ in 0..3 {
            {
                let mut st = self.st.lock().unwrap();
                *st = St { failed: st.failed.take(), ..St::default() };
                if let Some(f) = &st.failed {
                    return Err(f.clone());
                }
            }
            let mut rst = vec![CAN; 32];
            rst.extend(build(0xC0, &[]));
            self.write(&rst);
            let end = Instant::now() + Duration::from_secs(5);
            let mut st = self.st.lock().unwrap();
            while st.rstack.is_none() && st.failed.is_none() {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                st = self.cv.wait_timeout(st, left).unwrap().0;
            }
            if let Some(code) = st.rstack {
                st.connected = true;
                return Ok(code);
            }
        }
        Err("NCP does not answer the ASH reset (no RSTACK)".into())
    }

    /// Send one EZSP frame and wait until the NCP acknowledges it.
    pub fn send(&self, ezsp: &[u8]) -> Result<(), String> {
        let _g = self.tx.lock().unwrap();
        let frm = self.st.lock().unwrap().tx_frm;
        let want = (frm + 1) & 7;
        for attempt in 0..MAX_TX_TRIES {
            let ack = {
                let mut st = self.st.lock().unwrap();
                if let Some(f) = &st.failed {
                    return Err(f.clone());
                }
                st.nak = false;
                st.rx_ack
            };
            self.write(&data_frame(frm, attempt > 0, ack, ezsp));
            let end = Instant::now() + ACK_TIMEOUT;
            let mut st = self.st.lock().unwrap();
            loop {
                if st.acked == want {
                    st.tx_frm = want;
                    return Ok(());
                }
                if let Some(f) = &st.failed {
                    return Err(f.clone());
                }
                if st.nak {
                    break;
                }
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                st = self.cv.wait_timeout(st, left).unwrap().0;
            }
        }
        let why = "NCP does not acknowledge frames".to_string();
        self.fail(why.clone());
        Err(why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    // Byte strings recorded from bellows 1.3.0 talking to this NCP.
    #[test]
    fn rst() {
        assert_eq!(build(0xC0, &[]), hex("c038bc7e"));
    }

    #[test]
    fn data_and_ack() {
        assert_eq!(data_frame(0, false, 0, &hex("00000004")), hex("004221a850ed2c7e"));
        // 0x11 in the randomized data is stuffed as 7d 31
        assert_eq!(data_frame(1, false, 1, &hex("000001000008")), hex("7d314221a9542a1d8cdf7e"));
        assert_eq!(ack_frame(1), hex("8160597e"));
        assert_eq!(ack_frame(2), hex("82503a7e"));
    }

    #[test]
    fn decode() {
        let mut d = Decoder::default();
        let mut out = vec![];
        for b in hex("1ac1020b0a527e0142a1a85c2825d8e12b7e") {
            if let Some(f) = d.push(b) {
                out.push(f.unwrap());
            }
        }
        assert_eq!(out[0], hex("c1020b")); // RSTACK v2, reset code 0x0b (software)
        let mut data = out[1][1..].to_vec();
        randomize(&mut data);
        assert_eq!(out[1][0], 0x01);
        assert_eq!(data, hex("0080000802306a")); // version response: v8, stack 2, 0x6a30
    }

    #[test]
    fn bad_crc() {
        let mut d = Decoder::default();
        let mut r = None;
        for b in hex("8160587e") {
            r = d.push(b).or(r);
        }
        assert!(matches!(r, Some(Err(()))));
    }
}
