// EZSP (EmberZNet Serial Protocol) over ASH, protocol version 8 (EmberZNet 6.10).
// The first `version` command uses the legacy frame format [seq, fc, id]; after that
// v8 uses [seq, fc_lo, fc_hi=0x01, id_lo, id_hi]. One command at a time; responses
// are matched by sequence number; asynchronous callbacks go to the event channel.
use super::ash::{Ash, Up};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const PROTOCOL: u8 = 8;

// frame ids (EZSP v8)
pub const VERSION: u16 = 0x00;
pub const ADD_ENDPOINT: u16 = 0x02;
pub const NETWORK_INIT: u16 = 0x17;
pub const NETWORK_STATE: u16 = 0x18;
pub const STACK_STATUS_HANDLER: u16 = 0x19;
pub const START_SCAN: u16 = 0x1A;
pub const NETWORK_FOUND_HANDLER: u16 = 0x1B;
pub const SCAN_COMPLETE_HANDLER: u16 = 0x1C;
pub const JOIN_NETWORK: u16 = 0x1F;
pub const LEAVE_NETWORK: u16 = 0x20;
pub const CHILD_JOIN_HANDLER: u16 = 0x23;
pub const GET_EUI64: u16 = 0x26;
pub const GET_NODE_ID: u16 = 0x27;
pub const GET_NETWORK_PARAMETERS: u16 = 0x28;
pub const GET_PARENT_CHILD_PARAMETERS: u16 = 0x29;
pub const SEND_UNICAST: u16 = 0x34;
pub const MESSAGE_SENT_HANDLER: u16 = 0x3F;
pub const INCOMING_MESSAGE_HANDLER: u16 = 0x45;
pub const SET_CONFIGURATION_VALUE: u16 = 0x53;
pub const INVALID_COMMAND: u16 = 0x58;
pub const INCOMING_SENDER_EUI64_HANDLER: u16 = 0x62;
pub const SET_INITIAL_SECURITY_STATE: u16 = 0x68;
pub const GET_NEIGHBOR: u16 = 0x79;
pub const NEIGHBOR_COUNT: u16 = 0x7A;
pub const INCOMING_MTORR_HANDLER: u16 = 0x7D;
pub const GET_BOOTLOADER_VERSION: u16 = 0x91;
pub const SET_RADIO_POWER: u16 = 0x99;
pub const GET_VALUE: u16 = 0xAA;
pub const CLEAR_KEY_TABLE: u16 = 0xB1;
pub const READ_COUNTERS: u16 = 0xF1;

// EmberStatus values used here
pub const SUCCESS: u8 = 0x00;
pub const NETWORK_UP: u8 = 0x90;
pub const NETWORK_DOWN: u8 = 0x91;
pub const NOT_JOINED: u8 = 0x93;
pub const JOIN_FAILED: u8 = 0x94;
pub const NO_BEACONS: u8 = 0xAB;

pub fn status_name(s: u8) -> String {
    match s {
        0x00 => "SUCCESS".into(),
        0x90 => "NETWORK_UP".into(),
        0x91 => "NETWORK_DOWN".into(),
        0x93 => "NOT_JOINED".into(),
        0x94 => "JOIN_FAILED".into(),
        0xAB => "NO_BEACONS".into(),
        0x70 => "INVALID_CALL".into(),
        _ => format!("0x{s:02X}"),
    }
}

pub enum Event {
    /// asynchronous callback: frame id, parameters
    Cb(u16, Vec<u8>),
    /// request from the control socket and where to send the reply
    Control(serde_json::Value, Sender<serde_json::Value>),
    /// the serial link or the NCP failed
    LinkDown(String),
}

#[derive(Default)]
struct Slot {
    rsp: Option<(u8, u16, Vec<u8>)>,
}

pub struct Ezsp {
    ash: Arc<Ash>,
    extended: Arc<AtomicBool>,
    seq: Mutex<u8>,
    slot: Arc<(Mutex<Slot>, Condvar)>,
}

/// Little-endian reader; reading past the end yields zeros and sets `short`.
pub struct Rd<'a> {
    d: &'a [u8],
    pub short: bool,
}

impl<'a> Rd<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Rd { d, short: false }
    }
    pub fn u8(&mut self) -> u8 {
        match self.d.split_first() {
            Some((b, rest)) => {
                self.d = rest;
                *b
            }
            None => {
                self.short = true;
                0
            }
        }
    }
    pub fn i8(&mut self) -> i8 {
        self.u8() as i8
    }
    pub fn u16(&mut self) -> u16 {
        let lo = self.u8();
        u16::from_le_bytes([lo, self.u8()])
    }
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.u8()).collect()
    }
    /// EUI64 / extended PAN id: 8 bytes little endian, shown as aa:bb:.. (MSB first)
    pub fn eui(&mut self) -> [u8; 8] {
        let mut e = [0u8; 8];
        for b in e.iter_mut() {
            *b = self.u8();
        }
        e
    }
    pub fn lv(&mut self) -> Vec<u8> {
        let n = self.u8() as usize;
        self.bytes(n)
    }
}

pub fn eui_str(e: &[u8; 8]) -> String {
    e.iter().rev().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// Classify one EZSP frame from the NCP: Some(seq, frame id, params, is_callback).
pub fn parse(f: &[u8], extended: bool) -> Option<(u8, u16, Vec<u8>, bool)> {
    if extended {
        if f.len() < 5 {
            return None;
        }
        let cb = (f[1] >> 3) & 3 != 0;
        Some((f[0], u16::from_le_bytes([f[3], f[4]]), f[5..].to_vec(), cb))
    } else {
        if f.len() < 3 {
            return None;
        }
        let cb = (f[1] >> 3) & 3 != 0;
        Some((f[0], f[2] as u16, f[3..].to_vec(), cb))
    }
}

pub fn encode(seq: u8, id: u16, params: &[u8], extended: bool) -> Vec<u8> {
    let mut f = if extended {
        vec![seq, 0x00, 0x01, id as u8, (id >> 8) as u8]
    } else {
        vec![seq, 0x00, id as u8]
    };
    f.extend_from_slice(params);
    f
}

impl Ezsp {
    /// Open the port, reset the ASH link and negotiate EZSP v8.
    /// Returns (ezsp, ncp reset code, stack type, stack version).
    pub fn open(path: &str, events: Sender<Event>) -> Result<(Ezsp, u8, u8, u16), String> {
        let (up_tx, up_rx) = channel::<Up>();
        let ash = Ash::open(path, up_tx)?;
        let extended = Arc::new(AtomicBool::new(false));
        let slot: Arc<(Mutex<Slot>, Condvar)> = Arc::default();
        {
            let (extended, slot) = (extended.clone(), slot.clone());
            std::thread::Builder::new().name("ezsp-rx".into()).spawn(move || {
                for up in up_rx {
                    match up {
                        Up::Data(f) => {
                            let Some((seq, id, params, cb)) = parse(&f, extended.load(Ordering::SeqCst)) else {
                                continue;
                            };
                            if cb {
                                let _ = events.send(Event::Cb(id, params));
                            } else {
                                let (m, cv) = &*slot;
                                m.lock().unwrap().rsp = Some((seq, id, params));
                                cv.notify_all();
                            }
                        }
                        Up::Fail(why) => {
                            let _ = events.send(Event::LinkDown(why));
                        }
                    }
                }
            }).map_err(|e| e.to_string())?;
        }
        let ez = Ezsp { ash, extended, seq: Mutex::new(0), slot };
        let code = ez.ash.reset()?;
        let r = ez.cmd(VERSION, &[PROTOCOL])?;
        let mut rd = Rd::new(&r);
        let (ver, stype, sver) = (rd.u8(), rd.u8(), rd.u16());
        if ver != PROTOCOL {
            return Err(format!("NCP speaks EZSP v{ver}, this program needs v{PROTOCOL}"));
        }
        ez.extended.store(true, Ordering::SeqCst);
        Ok((ez, code, stype, sver))
    }

    pub fn cmd(&self, id: u16, params: &[u8]) -> Result<Vec<u8>, String> {
        let mut seq = self.seq.lock().unwrap(); // one command at a time
        let s = *seq;
        *seq = seq.wrapping_add(1);
        let (m, cv) = &*self.slot;
        m.lock().unwrap().rsp = None;
        self.ash.send(&encode(s, id, params, self.extended.load(Ordering::SeqCst)))?;
        let end = Instant::now() + Duration::from_secs(5);
        let mut g = m.lock().unwrap();
        loop {
            if let Some((rs, rid, p)) = g.rsp.take() {
                if rs == s {
                    if rid == INVALID_COMMAND {
                        return Err(format!("NCP: invalid command 0x{id:02x} (status 0x{:02x})",
                            p.first().copied().unwrap_or(0)));
                    }
                    if rid != id {
                        return Err(format!("reply to 0x{id:02x} has frame id 0x{rid:02x}"));
                    }
                    return Ok(p);
                }
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("no reply to EZSP command 0x{id:02x}"));
            }
            g = cv.wait_timeout(g, left).unwrap().0;
        }
    }

    /// Command whose reply starts with a status byte; Err unless SUCCESS.
    pub fn cmd_ok(&self, id: u16, params: &[u8]) -> Result<Vec<u8>, String> {
        let r = self.cmd(id, params)?;
        match r.first() {
            Some(&SUCCESS) => Ok(r[1..].to_vec()),
            Some(&s) => Err(format!("EZSP 0x{id:02x}: {}", status_name(s))),
            None => Err(format!("EZSP 0x{id:02x}: empty reply")),
        }
    }

    pub fn status(&self, id: u16, params: &[u8]) -> Result<u8, String> {
        Ok(self.cmd(id, params)?.first().copied().unwrap_or(0xFF))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames() {
        // bellows: version(4) legacy, getMfgToken(MFG_STRING) in the v8 format
        assert_eq!(encode(0, VERSION, &[4], false), vec![0, 0, 0, 4]);
        assert_eq!(encode(1, 0x0B, &[1], true), vec![1, 0, 1, 0x0B, 0, 1]);
        let (seq, id, p, cb) = parse(&[0x01, 0x80, 0x01, 0x0b, 0x00, 0x10], true).unwrap();
        assert_eq!((seq, id, p, cb), (1, 0x0B, vec![0x10], false));
        // asynchronous callback: callback type bits = 0b10
        let (_, id, _, cb) = parse(&[0x05, 0x90, 0x01, 0x19, 0x00, 0x90], true).unwrap();
        assert_eq!((id, cb), (STACK_STATUS_HANDLER, true));
        let (seq, id, p, cb) = parse(&[0, 0x80, 0, 8, 2, 0x30, 0x6a], false).unwrap();
        assert_eq!((seq, id, p, cb), (0, VERSION, vec![8, 2, 0x30, 0x6a], false));
    }

    #[test]
    fn eui() {
        let mut r = Rd::new(&[0x55, 0x44, 0x33, 0xfe, 0xff, 0x22, 0x11, 0x00]);
        assert_eq!(eui_str(&r.eui()), "00:11:22:ff:fe:33:44:55");
    }
}
