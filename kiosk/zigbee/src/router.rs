// The router service: brings the stored network up, answers the coordinator's
// Basic/Identify reads on endpoint 1, keeps the status file current and serves the
// control socket. It never joins by itself: joining is the "join" command.
use super::ezsp::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

const PORT: &str = "/dev/ttyS6";
const RUN_DIR: &str = "/run/wf2489t-zigbee";
const STATE_DIR: &str = "/var/lib/wf2489t-zigbee";
const HEARTBEAT: Duration = Duration::from_secs(30);
const TX_POWER_DEFAULT: i8 = 8;
const TX_POWER_RANGE: std::ops::RangeInclusive<i64> = -10..=10;

const EP: u8 = 1;
const PROFILE_HA: u16 = 0x0104;
const DEVICE_ID: u16 = 0x0008; // range extender
const IN_CLUSTERS: [u16; 2] = [0x0000, 0x0003];
const MANUF: &str = "WF2489T";
const MODEL: &str = "WF2489T Router";
const ROUTER: u8 = 2;
const NODE_TYPES: [&str; 6] = ["unknown", "coordinator", "router", "end_device", "sleepy_end_device", "mobile_end_device"];

const COUNTERS: [&str; 41] = [
    "mac_rx_broadcast", "mac_tx_broadcast", "mac_rx_unicast", "mac_tx_unicast_success",
    "mac_tx_unicast_retry", "mac_tx_unicast_failed", "aps_data_rx_broadcast", "aps_data_tx_broadcast",
    "aps_data_rx_unicast", "aps_data_tx_unicast_success", "aps_data_tx_unicast_retry",
    "aps_data_tx_unicast_failed", "route_discovery_initiated", "neighbor_added", "neighbor_removed",
    "neighbor_stale", "join_indication", "child_removed", "ash_overflow_error", "ash_framing_error",
    "ash_overrun_error", "nwk_frame_counter_failure", "aps_frame_counter_failure", "utility",
    "aps_link_key_not_authorized", "nwk_decryption_failure", "aps_decryption_failure",
    "allocate_packet_buffer_failure", "relayed_unicast", "phy_to_mac_queue_limit_reached",
    "packet_validate_library_dropped", "nwk_retry_overflow", "phy_cca_fail", "broadcast_table_full",
    "pta_lo_pri_requested", "pta_hi_pri_requested", "pta_lo_pri_denied", "pta_hi_pri_denied",
    "pta_lo_pri_tx_aborted", "pta_hi_pri_tx_aborted", "address_conflict_sent",
];

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn log(s: &str) {
    println!("{s}"); // journald adds the time
    let _ = std::io::stdout().flush();
}

/// Local time as 2026-11-30T20:50:14+01:00
pub fn now() -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let off = tm.tm_gmtoff / 60;
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1,
            tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec, if off < 0 { '-' } else { '+' },
            off.abs() / 60, off.abs() % 60)
    }
}

fn dir(env: &str, default: &str) -> String {
    std::env::var(env).ok().and_then(|v| v.split(':').next().map(String::from))
        .filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string())
}

// ---------------------------------------------------------------------------------
// ZCL replies (Basic + Identify on endpoint 1)

fn zcl_str(s: &str) -> (u8, Vec<u8>) {
    let mut v = vec![s.len() as u8];
    v.extend_from_slice(s.as_bytes());
    (0x42, v)
}

fn attr(cluster: u16, id: u16) -> Option<(u8, Vec<u8>)> {
    match (cluster, id) {
        (0x0000, 0x0000) => Some((0x20, vec![3])), // ZCLVersion
        (0x0000, 0x0001) | (0x0000, 0x0002) | (0x0000, 0x0003) => Some((0x20, vec![1])),
        (0x0000, 0x0004) => Some(zcl_str(MANUF)),
        (0x0000, 0x0005) => Some(zcl_str(MODEL)),
        (0x0000, 0x0006) => Some(zcl_str("20261130")), // DateCode
        (0x0000, 0x0007) => Some((0x30, vec![1])),      // PowerSource: mains
        (0x0000, 0x4000) => Some(zcl_str("6.10.3")),    // SWBuildID
        (0x0003, 0x0000) => Some((0x21, vec![0, 0])),   // IdentifyTime
        _ => None,
    }
}

/// Reply payload for a ZCL frame to endpoint 1, or None if no reply is due.
pub fn zcl_reply(cluster: u16, m: &[u8]) -> Option<Vec<u8>> {
    if m.len() < 3 {
        return None;
    }
    let fc = m[0];
    let mfg = fc & 0x04 != 0;
    let hdr = if mfg { 5 } else { 3 };
    if m.len() < hdr {
        return None;
    }
    let (seq, cmd, payload) = (m[hdr - 2], m[hdr - 1], &m[hdr..]);
    let frame_type = fc & 0x03;
    let mut out = vec![0x18 | (fc & 0x04)]; // global, server->client, no default response
    if mfg {
        out.extend_from_slice(&m[1..3]);
    }
    out.push(seq);
    if frame_type == 0 && cmd == 0x00 {
        out.push(0x01); // Read Attributes Response
        for c in payload.chunks_exact(2) {
            let id = u16::from_le_bytes([c[0], c[1]]);
            out.extend_from_slice(c);
            match if mfg { None } else { attr(cluster, id) } {
                Some((typ, val)) => {
                    out.push(0x00);
                    out.push(typ);
                    out.extend(val);
                }
                None => out.push(0x86), // UNSUPPORTED_ATTRIBUTE
            }
        }
        return Some(out);
    }
    if fc & 0x10 != 0 {
        return None; // sender does not want a default response
    }
    if frame_type == 0 && cmd == 0x0B {
        return None; // a Default Response is never answered with one
    }
    let status = match (frame_type, cluster) {
        (1, 0x0003) => 0x00, // Identify commands: accepted (nothing to show)
        (1, _) => 0x81,      // UNSUP_CLUSTER_COMMAND
        _ => 0x82,           // UNSUP_GENERAL_COMMAND
    };
    out.extend_from_slice(&[0x0B, cmd, status]);
    Some(out)
}

// ---------------------------------------------------------------------------------

struct Net {
    channel: u8,
    pan: u16,
    ext: [u8; 8],
    allow: bool,
    profile: u8,
    update_id: u8,
}

struct Router {
    ez: Ezsp,
    ev: Receiver<Event>,
    status: Value,
    status_file: String,
    config_file: String,
    tx_power: i8,
    info: Value,
    rx_count: u64,
    tag: u8,
}

fn load_config(path: &str) -> i8 {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["tx_power"].as_i64()).filter(|p| TX_POWER_RANGE.contains(p))
        .map(|p| p as i8).unwrap_or(TX_POWER_DEFAULT)
}

fn write_atomic(path: &str, text: &str, mode: u32) -> std::io::Result<()> {
    let tmp = format!("{path}.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
    std::fs::rename(&tmp, path)
}

fn write_status(path: &str, status: &mut Value) {
    status["updated"] = json!(now());
    if let Err(e) = write_atomic(path, &format!("{status}\n"), 0o644) {
        log(&format!("cannot write {path}: {e}"));
    }
}

fn empty_status() -> Value {
    json!({"state": "starting", "node_id": null, "ieee": null, "channel": null, "pan_id": null,
           "ext_pan": null, "tx_power": null, "last_rx": null, "error": null, "updated": null})
}

impl Router {
    fn set(&mut self, kv: Value) {
        if let (Some(s), Some(n)) = (self.status.as_object_mut(), kv.as_object()) {
            for (k, v) in n {
                s.insert(k.clone(), v.clone());
            }
        }
        write_status(&self.status_file, &mut self.status);
    }

    fn state(&self) -> &str {
        self.status["state"].as_str().unwrap_or("")
    }

    /// Read the network state from the NCP into the status (also the heartbeat).
    fn refresh(&mut self) -> Result<(), String> {
        let st = self.ez.cmd(NETWORK_STATE, &[])?;
        if st.first() != Some(&2) {
            self.set(json!({"state": "not_joined", "node_id": null, "channel": null, "pan_id": null,
                            "ext_pan": null, "tx_power": null}));
            return Ok(());
        }
        let p = self.ez.cmd(GET_NETWORK_PARAMETERS, &[])?;
        let mut r = Rd::new(&p);
        let (_status, ntype) = (r.u8(), r.u8());
        let (ext, pan, tx, ch) = (r.eui(), r.u16(), r.i8(), r.u8());
        let nid = Rd::new(&self.ez.cmd(GET_NODE_ID, &[])?).u16();
        let joined = ntype == ROUTER;
        self.set(json!({
            "state": if joined { "joined" } else { "not_joined" },
            "node_id": format!("0x{nid:04X}"), "channel": ch, "pan_id": format!("0x{pan:04X}"),
            "ext_pan": eui_str(&ext), "tx_power": tx,
            "error": if joined { Value::Null } else {
                json!(format!("stored network is a {} network, not a router one",
                    NODE_TYPES.get(ntype as usize).unwrap_or(&"unknown")))
            },
        }));
        Ok(())
    }

    /// Handle an event that needs no special context. Returns Err on link failure.
    fn common(&mut self, ev: Event, busy: bool) -> Result<Option<(u16, Vec<u8>)>, String> {
        match ev {
            Event::LinkDown(why) => Err(why),
            Event::Control(req, reply) => {
                if busy {
                    let _ = reply.send(json!({"ok": false, "error": "busy"}));
                } else {
                    let r = self.control(&req);
                    let _ = reply.send(r);
                }
                Ok(None)
            }
            Event::Cb(id, p) => {
                match id {
                    INCOMING_MESSAGE_HANDLER => self.incoming(&p),
                    INCOMING_MTORR_HANDLER => {
                        self.status["last_rx"] = json!(now());
                        self.rx_count += 1;
                        log(&format!("route request from 0x{:04x}", Rd::new(&p).u16()));
                    }
                    STACK_STATUS_HANDLER => {
                        let s = p.first().copied().unwrap_or(0);
                        log(&format!("stack status {}", status_name(s)));
                        if s == NETWORK_DOWN && self.state() == "joined" {
                            self.set(json!({"state": "not_joined"}));
                        } else if s == NETWORK_UP && !busy {
                            self.refresh()?;
                        }
                    }
                    MESSAGE_SENT_HANDLER => {
                        let mut r = Rd::new(&p);
                        let (_t, dest) = (r.u8(), r.u16());
                        let _aps = r.bytes(11);
                        let (_tag, st) = (r.u8(), r.u8());
                        if st != SUCCESS {
                            log(&format!("message to 0x{dest:04x} not delivered: {}", status_name(st)));
                        }
                    }
                    INCOMING_SENDER_EUI64_HANDLER | CHILD_JOIN_HANDLER => {}
                    _ => log(&format!("callback 0x{id:02x} {}", hex(&p))),
                }
                Ok(Some((id, p)))
            }
        }
    }

    fn incoming(&mut self, p: &[u8]) {
        let mut r = Rd::new(p);
        let mtype = r.u8();
        let (profile, cluster, src_ep, dst_ep) = (r.u16(), r.u16(), r.u8(), r.u8());
        let _opts = r.u16();
        let _group = r.u16();
        let _seq = r.u8();
        let (lqi, rssi, sender) = (r.u8(), r.i8(), r.u16());
        let _bidx = r.u8();
        let _aidx = r.u8();
        let msg = r.lv();
        self.status["last_rx"] = json!(now());
        self.rx_count += 1;
        log(&format!("RX from=0x{sender:04x} prof=0x{profile:04x} cluster=0x{cluster:04x} ep {src_ep}->{dst_ep} \
                      lqi={lqi} rssi={rssi} data={}", hex(&msg)));
        // unicast (0) or unicast reply (1), ZCL to our endpoint
        if r.short || mtype > 1 || profile == 0 || dst_ep != EP {
            return;
        }
        let Some(reply) = zcl_reply(cluster, &msg) else { return };
        self.tag = self.tag.wrapping_add(1);
        let mut q = vec![0x00]; // OUTGOING_DIRECT
        q.extend_from_slice(&sender.to_le_bytes());
        q.extend_from_slice(&profile.to_le_bytes());
        q.extend_from_slice(&cluster.to_le_bytes());
        q.push(dst_ep);
        q.push(src_ep);
        q.extend_from_slice(&0x0140u16.to_le_bytes()); // APS retry + route discovery
        q.extend_from_slice(&[0, 0, 0]); // group id, sequence
        q.push(self.tag);
        q.push(reply.len() as u8);
        q.extend_from_slice(&reply);
        match self.ez.status(SEND_UNICAST, &q) {
            Ok(s) => log(&format!("TX to=0x{sender:04x} cluster=0x{cluster:04x} data={} -> {}", hex(&reply), status_name(s))),
            Err(e) => log(&format!("TX to=0x{sender:04x} failed: {e}")),
        }
    }

    /// Process events until `f` returns Some, the timeout passes or a stop is requested.
    fn wait_for<T>(&mut self, timeout: Duration, mut f: impl FnMut(u16, &[u8]) -> Option<T>) -> Result<Option<T>, String> {
        let end = Instant::now() + timeout;
        loop {
            if STOP.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let ev = match self.ev.recv_timeout(left.min(Duration::from_secs(1))) {
                Ok(ev) => ev,
                Err(_) => continue,
            };
            if let Some((id, p)) = self.common(ev, true)? {
                if let Some(v) = f(id, &p) {
                    return Ok(Some(v));
                }
            }
        }
    }

    fn wait_stack(&mut self, want: &[u8], timeout: Duration) -> Result<Option<u8>, String> {
        self.wait_for(timeout, |id, p| {
            let s = p.first().copied().unwrap_or(0);
            (id == STACK_STATUS_HANDLER && want.contains(&s)).then_some(s)
        })
    }

    fn setup(&mut self) -> Result<(), String> {
        for (cfg, val) in [(0x0Cu8, 2u16), (0x0D, 5)] { // stack profile 2 (Zigbee PRO), security level 5
            let s = self.ez.status(SET_CONFIGURATION_VALUE, &[cfg, val as u8, (val >> 8) as u8])?;
            if s != 0 {
                return Err(format!("setConfigurationValue 0x{cfg:02x}: status 0x{s:02x}"));
            }
        }
        let mut q = vec![EP];
        q.extend_from_slice(&PROFILE_HA.to_le_bytes());
        q.extend_from_slice(&DEVICE_ID.to_le_bytes());
        q.extend_from_slice(&[0, IN_CLUSTERS.len() as u8, 0]);
        for c in IN_CLUSTERS {
            q.extend_from_slice(&c.to_le_bytes());
        }
        let s = self.ez.status(ADD_ENDPOINT, &q)?;
        if s != 0 {
            return Err(format!("addEndpoint: status 0x{s:02x}"));
        }
        let s = self.ez.status(NETWORK_INIT, &[0, 0])?;
        log(&format!("networkInit: {}", status_name(s)));
        if s == SUCCESS && self.wait_stack(&[NETWORK_UP], Duration::from_secs(20))?.is_none() {
            log("network did not come up within 20 s");
        }
        self.refresh()?;
        if self.state() == "joined" {
            self.apply_tx_power()?;
        }
        Ok(())
    }

    fn apply_tx_power(&mut self) -> Result<(), String> {
        let s = self.ez.status(SET_RADIO_POWER, &[self.tx_power as u8])?;
        log(&format!("setRadioPower {} dBm: {}", self.tx_power, status_name(s)));
        if s != SUCCESS {
            return Err(format!("setRadioPower: {}", status_name(s)));
        }
        self.status["tx_power"] = json!(self.tx_power);
        Ok(())
    }

    // ---- control commands -------------------------------------------------------

    fn control(&mut self, req: &Value) -> Value {
        let cmd = req["cmd"].as_str().unwrap_or("");
        log(&format!("control: {cmd}"));
        let r = match cmd {
            "status" => Ok(self.status_reply()),
            "info" => self.info_reply(),
            "neighbors" => self.neighbors(),
            "set_tx_power" => self.set_tx_power(&req["dbm"]),
            "join" => self.join(),
            "leave" => self.leave(),
            _ => Err(format!("unknown command {cmd:?}")),
        };
        match r {
            Ok(mut v) => {
                v["ok"] = json!(true);
                v
            }
            Err(e) => json!({"ok": false, "error": e}),
        }
    }

    fn status_reply(&self) -> Value {
        let mut v = self.status.clone();
        v["rx_count"] = json!(self.rx_count);
        v
    }

    fn info_reply(&mut self) -> Result<Value, String> {
        let mut v = self.info.clone();
        let s = &self.status;
        for k in ["state", "node_id", "ieee", "channel", "pan_id", "ext_pan", "tx_power"] {
            v[k] = s[k].clone();
        }
        if self.ez.cmd(NETWORK_STATE, &[])?.first() == Some(&2) {
            let p = self.ez.cmd(GET_NETWORK_PARAMETERS, &[])?;
            let ntype = p.get(1).copied().unwrap_or(0);
            v["node_type"] = json!(NODE_TYPES.get(ntype as usize).unwrap_or(&"unknown"));
            let pc = self.ez.cmd(GET_PARENT_CHILD_PARAMETERS, &[])?;
            v["child_count"] = json!(pc.first().copied().unwrap_or(0));
            v["neighbor_count"] = json!(self.ez.cmd(NEIGHBOR_COUNT, &[])?.first().copied().unwrap_or(0));
        } else {
            v["node_type"] = Value::Null;
        }
        let c = self.ez.cmd(READ_COUNTERS, &[])?;
        let mut counters = serde_json::Map::new();
        for (i, ch) in c.chunks_exact(2).enumerate() {
            let name = COUNTERS.get(i).map(|s| s.to_string()).unwrap_or(format!("counter_{i}"));
            counters.insert(name, json!(u16::from_le_bytes([ch[0], ch[1]])));
        }
        v["counters"] = Value::Object(counters);
        v["rx_count"] = json!(self.rx_count);
        Ok(v)
    }

    fn neighbors(&mut self) -> Result<Value, String> {
        let n = self.ez.cmd(NEIGHBOR_COUNT, &[])?.first().copied().unwrap_or(0);
        let mut list = vec![];
        for i in 0..n {
            let p = self.ez.cmd(GET_NEIGHBOR, &[i])?;
            let mut r = Rd::new(&p);
            if r.u8() != SUCCESS {
                continue;
            }
            let (id, lqi, inc, outc, age) = (r.u16(), r.u8(), r.u8(), r.u8(), r.u8());
            list.push(json!({"node_id": format!("0x{id:04X}"), "ieee": eui_str(&r.eui()), "lqi": lqi,
                             "in_cost": inc, "out_cost": outc, "age": age}));
        }
        Ok(json!({"neighbors": list}))
    }

    fn set_tx_power(&mut self, dbm: &Value) -> Result<Value, String> {
        let d = dbm.as_i64().filter(|d| TX_POWER_RANGE.contains(d))
            .ok_or(format!("dbm must be an integer from {} to {}", TX_POWER_RANGE.start(), TX_POWER_RANGE.end()))?;
        self.tx_power = d as i8;
        if self.state() == "joined" {
            self.apply_tx_power()?;
        }
        write_atomic(&self.config_file, &format!("{}\n", json!({"tx_power": d})), 0o644)
            .map_err(|e| format!("cannot save {}: {e}", self.config_file))?;
        self.set(json!({}));
        Ok(json!({"tx_power": d}))
    }

    fn leave(&mut self) -> Result<Value, String> {
        if self.ez.cmd(NETWORK_STATE, &[])?.first() != Some(&2) {
            return Err("not joined".into());
        }
        let s = self.ez.status(LEAVE_NETWORK, &[])?;
        log(&format!("leaveNetwork: {}", status_name(s)));
        if s != SUCCESS {
            return Err(format!("leaveNetwork: {}", status_name(s)));
        }
        if self.wait_stack(&[NETWORK_DOWN], Duration::from_secs(30))?.is_none() {
            log("no NETWORK_DOWN within 30 s");
        }
        let s = self.ez.status(CLEAR_KEY_TABLE, &[])?;
        log(&format!("clearKeyTable: {}", status_name(s)));
        self.refresh()?;
        self.set(json!({"error": null}));
        Ok(json!({"state": self.state()}))
    }

    fn join(&mut self) -> Result<Value, String> {
        if self.state() == "joined" {
            return Err("already joined; leave first".into());
        }
        if self.ez.cmd(NETWORK_STATE, &[])?.first() == Some(&2) {
            log("a non-router network is stored, leaving it first");
            self.leave()?;
        }
        let mut q = vec![0x01]; // active scan
        q.extend_from_slice(&0x07FF_F800u32.to_le_bytes()); // channels 11-26
        q.push(3);
        let s = self.ez.status(START_SCAN, &q)?;
        if s != SUCCESS {
            return Err(format!("startScan: {}", status_name(s)));
        }
        let mut nets: Vec<Net> = vec![];
        let done = self.wait_for(Duration::from_secs(30), |id, p| {
            let mut r = Rd::new(p);
            if id == NETWORK_FOUND_HANDLER {
                let n = Net { channel: r.u8(), pan: r.u16(), ext: r.eui(), allow: r.u8() != 0,
                              profile: r.u8(), update_id: r.u8() };
                if !nets.iter().any(|x| x.ext == n.ext) || n.allow {
                    nets.retain(|x| x.ext != n.ext);
                    nets.push(n);
                }
            } else if id == SCAN_COMPLETE_HANDLER {
                let (ch, st) = (r.u8(), r.u8());
                return Some(if st == SUCCESS { Ok(()) } else { Err(format!("scan failed on channel {ch}: {}", status_name(st))) });
            }
            None
        })?;
        match done {
            None => return Err("scan did not finish".into()),
            Some(Err(e)) => return Err(e),
            Some(Ok(())) => {}
        }
        let found: Vec<Value> = nets.iter().map(|n| json!({"channel": n.channel, "pan_id": format!("0x{:04X}", n.pan),
            "ext_pan": eui_str(&n.ext), "permit_join": n.allow})).collect();
        log(&format!("scan: {}", Value::Array(found.clone())));
        let open: Vec<&Net> = nets.iter().filter(|n| n.allow && n.profile == 2).collect();
        if open.len() != 1 {
            let e = format!("{} networks with permit-join open (need exactly 1)", open.len());
            self.set(json!({"state": "not_joined", "error": e}));
            return Err(e);
        }
        let n = open[0];
        let mut sec = 0x0904u16.to_le_bytes().to_vec(); // global TC link key, preconfigured key, require encrypted key
        sec.extend_from_slice(b"ZigBeeAlliance09");
        sec.extend_from_slice(&[0u8; 16 + 1 + 8]); // network key, key sequence, TC EUI64
        let s = self.ez.status(SET_INITIAL_SECURITY_STATE, &sec)?;
        if s != SUCCESS {
            return Err(format!("setInitialSecurityState: {}", status_name(s)));
        }
        let mut q = vec![ROUTER];
        q.extend_from_slice(&n.ext);
        q.extend_from_slice(&n.pan.to_le_bytes());
        q.push(self.tx_power as u8);
        q.push(n.channel);
        q.push(0); // MAC association
        q.extend_from_slice(&[0, 0]); // nwk manager id
        q.push(n.update_id);
        q.extend_from_slice(&[0, 0, 0, 0]); // channels
        let (ch, pan, ext) = (n.channel, n.pan, eui_str(&n.ext));
        log(&format!("joining ch={ch} pan=0x{pan:04x} ext={ext}"));
        let s = self.ez.status(JOIN_NETWORK, &q)?;
        if s != SUCCESS {
            return Err(format!("joinNetwork: {}", status_name(s)));
        }
        let r = self.wait_stack(&[NETWORK_UP, NETWORK_DOWN, NOT_JOINED, JOIN_FAILED, NO_BEACONS], Duration::from_secs(60))?;
        log(&format!("join result: {}", r.map(status_name).unwrap_or("timeout".into())));
        if r != Some(NETWORK_UP) {
            let e = format!("join failed: {}", r.map(status_name).unwrap_or("timeout".into()));
            self.set(json!({"state": "not_joined", "error": e}));
            return Err(e);
        }
        self.apply_tx_power()?;
        self.refresh()?;
        Ok(json!({"state": self.state(), "node_id": self.status["node_id"], "channel": ch,
                  "pan_id": format!("0x{pan:04X}"), "ext_pan": ext}))
    }
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

// ---------------------------------------------------------------------------------
// control socket

fn kiosk_gid() -> Option<libc::gid_t> {
    let name = std::ffi::CString::new("kiosk").unwrap();
    let g = unsafe { libc::getgrnam(name.as_ptr()) };
    (!g.is_null()).then(|| unsafe { (*g).gr_gid })
}

fn serve_socket(path: String, tx: Sender<Event>) -> Result<(), String> {
    let _ = std::fs::remove_file(&path);
    let l = UnixListener::bind(&path).map_err(|e| format!("bind {path}: {e}"))?;
    if let Some(gid) = kiosk_gid() {
        let c = std::ffi::CString::new(path.clone()).unwrap();
        unsafe { libc::chown(c.as_ptr(), 0, gid) };
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660)).map_err(|e| e.to_string())?;
    std::thread::Builder::new().name("control".into()).spawn(move || {
        // one client at a time: commands never overlap
        for s in l.incoming().flatten() {
            let _ = handle_client(s, &tx);
        }
    }).map_err(|e| e.to_string())?;
    Ok(())
}

fn handle_client(s: UnixStream, tx: &Sender<Event>) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    s.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut w = s.try_clone()?;
    let mut line = String::new();
    BufReader::new(std::io::Read::take(s, 4096)).read_line(&mut line)?; // at most 4 KiB
    let reply = match serde_json::from_str::<Value>(&line) {
        Ok(req) if req["cmd"].is_string() => {
            let (rtx, rrx) = channel();
            if tx.send(Event::Control(req, rtx)).is_err() {
                json!({"ok": false, "error": "router is stopping"})
            } else {
                rrx.recv_timeout(Duration::from_secs(150))
                    .unwrap_or_else(|_| json!({"ok": false, "error": "timeout"}))
            }
        }
        _ => json!({"ok": false, "error": "expected one JSON object with \"cmd\" per line"}),
    };
    writeln!(w, "{reply}")
}

// ---------------------------------------------------------------------------------

fn client_join(sock: &str) -> Option<i32> {
    let mut s = UnixStream::connect(sock).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(150))).ok();
    writeln!(s, "{}", json!({"cmd": "join"})).ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    print!("{line}");
    let ok = serde_json::from_str::<Value>(&line).ok().and_then(|v| v["ok"].as_bool()).unwrap_or(false);
    Some(if ok { 0 } else { 1 })
}

/// exit code when the radio does not answer at the first open (no radio fitted)
pub const EXIT_NO_RADIO: i32 = 3;

pub fn main(args: &[String]) -> i32 {
    let join_once = args.iter().any(|a| a == "--join");
    let run = dir("RUNTIME_DIRECTORY", RUN_DIR);
    let state = dir("STATE_DIRECTORY", STATE_DIR);
    let sock = format!("{run}/control");
    if join_once {
        if let Some(code) = client_join(&sock) {
            return code;
        }
        log("router service not running, joining standalone");
    }
    unsafe {
        let h = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::signal(libc::SIGTERM, h);
        libc::signal(libc::SIGINT, h);
    }
    let _ = std::fs::create_dir_all(&run);
    let _ = std::fs::create_dir_all(&state);
    let status_file = format!("{run}/status.json");
    let mut status = empty_status();
    write_status(&status_file, &mut status);
    let (tx, rx) = channel();
    let code = match start(&status_file, &format!("{state}/config.json"), tx.clone(), rx, &sock, join_once) {
        Ok(()) => 0,
        Err(e) => {
            log(&format!("error: {e}"));
            let mut s = std::fs::read_to_string(&status_file).ok()
                .and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(empty_status);
            // no RSTACK at the first open: no radio fitted, don't restart
            let no_radio = e.contains("no RSTACK") && s["ieee"].is_null();
            s["state"] = json!(if no_radio { "no_radio" } else { "error" });
            s["error"] = json!(e);
            write_status(&status_file, &mut s);
            if no_radio { EXIT_NO_RADIO } else { 1 }
        }
    };
    let _ = std::fs::remove_file(&sock);
    if code == 0 {
        let mut s = std::fs::read_to_string(&status_file).ok()
            .and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(empty_status);
        s["state"] = json!("off");
        s["error"] = Value::Null;
        write_status(&status_file, &mut s);
    }
    code
}

fn start(status_file: &str, config_file: &str, tx: Sender<Event>, rx: Receiver<Event>, sock: &str,
         join_once: bool) -> Result<(), String> {
    let (ez, reset, stype, sver) = Ezsp::open(PORT, tx.clone())?;
    log(&format!("NCP up (reset code 0x{reset:02x}), EZSP v{PROTOCOL}, stack type {stype}, stack 0x{sver:04x}"));
    let mut r = Router { ez, ev: rx, status: empty_status(), status_file: status_file.to_string(),
                         config_file: config_file.to_string(), tx_power: load_config(config_file),
                         info: json!({}), rx_count: 0, tag: 0 };
    let eui = r.ez.cmd(GET_EUI64, &[])?;
    r.status["ieee"] = json!(eui_str(&Rd::new(&eui).eui()));
    let v = r.ez.cmd_ok(GET_VALUE, &[0x11])?; // VERSION_INFO: build, major, minor, patch, special
    let mut vr = Rd::new(&v);
    let _len = vr.u8();
    let build = vr.u16();
    let (ma, mi, pa, sp) = (vr.u8(), vr.u8(), vr.u8(), vr.u8());
    let b = Rd::new(&r.ez.cmd(GET_BOOTLOADER_VERSION, &[])?).u16();
    r.info = json!({
        "emberznet": format!("{ma}.{mi}.{pa}.{sp} build {build}"), "ezsp_protocol": PROTOCOL,
        "bootloader": if b == 0xFFFF { Value::Null } else {
            json!(format!("{}.{}.{} (0x{b:04X})", b >> 12, (b >> 8) & 0xF, b & 0xFF)) },
        "port": PORT,
    });
    log(&format!("EmberZNet {}", r.info["emberznet"].as_str().unwrap_or("?")));
    r.setup()?;
    if join_once {
        let res = r.control(&json!({"cmd": "join"}));
        log(&format!("{res}"));
        if res["ok"] != json!(true) {
            return Err(res["error"].as_str().unwrap_or("join failed").to_string());
        }
        // stay a little so the coordinator's interview gets answers
        let _ = r.wait_for(Duration::from_secs(30), |_, _| None::<()>);
        return Ok(());
    }
    serve_socket(sock.to_string(), tx)?;
    log(&format!("running, state {}", r.state()));
    let mut beat = Instant::now();
    while !STOP.load(Ordering::SeqCst) {
        if let Ok(ev) = r.ev.recv_timeout(Duration::from_secs(1)) {
            r.common(ev, false)?;
        }
        if beat.elapsed() >= HEARTBEAT {
            beat = Instant::now();
            r.refresh()?; // also checks that the NCP still answers
        }
    }
    log("stopping");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hx(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    // requests and replies recorded from the Python router talking to Zigbee2MQTT
    #[test]
    fn zcl() {
        assert_eq!(zcl_reply(0, &hx("10b6000500")).unwrap(), hx("18b601050000420e5746323438395420526f75746572"));
        assert_eq!(zcl_reply(0, &hx("10b7000400")).unwrap(), hx("18b701040000420757463234383954"));
        assert_eq!(zcl_reply(0, &hx("10ba000100")).unwrap(), hx("18ba010100002001"));
        assert_eq!(zcl_reply(0, &hx("10bd000600")).unwrap(), hx("18bd0106000042083230323631313330"));
        assert_eq!(zcl_reply(0, &hx("10be000040")).unwrap(), hx("18be010040004206362e31302e33"));
        assert_eq!(zcl_reply(3, &hx("01bf000300")).unwrap(), hx("18bf0b0000"));
        assert_eq!(zcl_reply(0, &hx("10c0001000")).unwrap(), hx("18c001100086"));
    }
}
