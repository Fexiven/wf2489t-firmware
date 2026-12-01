// Settings-page side of the Zigbee router (the router itself is kiosk/zigbee/).
// Zigbee router service (wf2489t-zigbee.service, `/usr/bin/wf2489t-zigbee`): status from
// /run/wf2489t-zigbee/status.json, mode Off (stop + disable) / Router (enable + start).
// Changes go through `sudo -n systemctl` (rule in /etc/sudoers.d/wf2489t: only this unit).
use serde_json::{json, Value};
use std::process::Command;

const UNIT: &str = "wf2489t-zigbee.service";
const STATUS: &str = "/run/wf2489t-zigbee/status.json";

fn systemctl(args: &[&str]) -> Result<String, String> {
    let mut c = if args.first() == Some(&"show") { Command::new("systemctl") }
        else { let mut c = Command::new("sudo"); c.args(["-n", "systemctl"]); c };
    let o = c.args(args).output().map_err(|e| e.to_string())?;
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).trim().to_string()) }
    else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
}

pub fn status() -> Value {
    let show = systemctl(&["show", UNIT, "-p", "LoadState,ActiveState,UnitFileState"]).unwrap_or_default();
    let prop = |k: &str| show.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or("").to_string();
    if prop("LoadState") != "loaded" { return json!({"installed": false}) }
    let active = prop("ActiveState");
    let file: Value = std::fs::read_to_string(STATUS).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    json!({"installed": true, "active": active, "enabled": prop("UnitFileState") == "enabled",
           // stopped: no status, except "no radio found" (exit 3, unit failed, no restart)
           "status": if active == "inactive" || (active == "failed" && file["state"] != "no_radio") { Value::Null } else { file }})
}

pub fn set_mode(router: bool) -> Result<(), String> {
    let steps: [&str; 2] = if router { ["enable", "start"] } else { ["stop", "disable"] };
    for s in steps { systemctl(&[s, UNIT])?; }
    Ok(())
}

// Control socket of the router: one JSON object per line, one reply line.
// Request format: kiosk/zigbee/README.md.
const CONTROL: &str = "/run/wf2489t-zigbee/control";
// set_tx_power only through set_tx() below, with a level from the country table
const COMMANDS: [&str; 5] = ["status", "join", "leave", "neighbors", "info"];

pub const COUNTRIES: [&str; 6] = ["DE", "AT", "CH", "GB", "US", "00"];

/// Zigbee transmit power per region in dBm: (normal, maximum allowed).
/// EU (CE, ETSI EN 300 328: 10 dBm/MHz PSD, about +10 dBm in a 2 MHz 802.15.4 channel):
/// AT, CH, DE, GB (UKCA follows EN 300 328) and "00" (other: EU-safe).
/// US (FCC 15.247 allows much more) also +10 for now: the radio's chip variant is unknown,
/// an EFR32MG21A010 tops out at +10 dBm (an A020 could do +20).
const TX_POWER: [(&str, i64, i64); 2] = [("EU", 8, 10), ("US", 8, 10)];

pub fn tx_levels(country: &str) -> (i64, i64) {
    let region = if country == "US" { "US" } else { "EU" };
    TX_POWER.iter().find(|r| r.0 == region).map(|r| (r.1, r.2)).unwrap()
}

/// Transmit power Normal or Maximum allowed for this country (an integer for the router).
pub fn set_tx(country: &str, max: bool) -> Result<Value, String> {
    let (normal, maximum) = tx_levels(country);
    send("set_tx_power", json!({"dbm": if max { maximum } else { normal }}))
}

pub fn control(cmd: &str, args: Value) -> Result<Value, String> {
    if !COMMANDS.contains(&cmd) { return Err(format!("unknown command {cmd}")) }
    send(cmd, args)
}

fn send(cmd: &str, args: Value) -> Result<Value, String> {
    use std::io::{BufRead, BufReader, Write};
    let mut req = json!({"cmd": cmd});
    if let Some(a) = args.as_object() { req.as_object_mut().unwrap().extend(a.clone()) }
    let mut s = std::os::unix::net::UnixStream::connect(CONTROL)
        .map_err(|e| format!("router not reachable ({CONTROL}: {e})"))?;
    // join and leave take a while (README.md: up to ~95 s and ~30 s)
    let secs = match cmd { "join" => 120, "leave" => 40, _ => 10 };
    s.set_read_timeout(Some(std::time::Duration::from_secs(secs))).ok();
    writeln!(s, "{req}").map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(|e| format!("no reply: {e}"))?;
    serde_json::from_str(&line).map_err(|e| format!("bad reply: {e}"))
}
