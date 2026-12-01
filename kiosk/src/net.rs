// Network status (read-only) from /sys, `ip` and `iw dev X link`; the regulatory domain
// of the Country setting with `iw reg`.
use crate::display::rd;
use serde_json::{json, Value};
use std::process::Command;

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(cmd).args(args).output().map_err(|e| format!("{cmd}: {e}"))?;
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into_owned()) }
    else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
}

pub fn interfaces() -> Vec<Value> {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/net").map(|d| d.flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != "lo").collect()).unwrap_or_default();
    names.sort();
    names.iter().map(|n| {
        let addr = run("ip", &["-4", "-br", "addr", "show", "dev", n]).unwrap_or_default();
        let wifi = std::path::Path::new(&format!("/sys/class/net/{n}/wireless")).exists();
        // SSID, signal, frequency from `iw dev X link` (works as a normal user)
        let link = if wifi { run("iw", &["dev", n, "link"]).unwrap_or_default() } else { String::new() };
        let field = |key: &str| link.lines().find_map(|l| l.trim().strip_prefix(key)).map(|v| v.trim().to_string());
        json!({
            "name": n,
            "wifi": wifi,
            "ssid": field("SSID:"),
            "signal": field("signal:"),
            "freq": field("freq:").and_then(|f| f.parse::<f64>().ok()),
            "state": rd(&format!("/sys/class/net/{n}/operstate")),
            "ip": addr.split_whitespace().nth(2).unwrap_or(""),
            "mac": rd(&format!("/sys/class/net/{n}/address")),
            // link speed in Mbit/s (-1 or missing when down)
            "speed": rd(&format!("/sys/class/net/{n}/speed")).parse::<i64>().ok().filter(|s| *s > 0),
        })
    }).collect()
}

/// Default IPv4 gateway (`ip -4 route show default`: "default via X dev Y ...").
pub fn gateway() -> String {
    run("ip", &["-4", "route", "show", "default"]).unwrap_or_default().split_whitespace()
        .skip_while(|w| *w != "via").nth(1).unwrap_or("").to_string()
}

fn wifi_dev() -> Option<String> {
    interfaces().into_iter().find(|i| i["wifi"] == true).and_then(|i| i["name"].as_str().map(String::from))
}

/// Wi-Fi as status only: the networks come from the install (tools/install-root.sh
/// WIFI=FILE, wpa_supplicant@wlan0 + systemd-networkd); the app never scans, connects
/// or reconfigures wlan0 (bcmdhd on the BCM4381 can hang the network stack then).
pub fn wifi_status() -> String {
    match interfaces().into_iter().find(|i| i["wifi"] == true) {
        None => "no Wi-Fi adapter".into(),
        Some(i) => match i["ssid"].as_str() {
            Some(ssid) => format!("{}: connected to {ssid}", i["name"].as_str().unwrap_or("")),
            None => format!("{}: not connected", i["name"].as_str().unwrap_or("")),
        },
    }
}

/// Wi-Fi regulatory domain for the Country setting: `sudo -n iw reg set CC` (the sudo
/// rule allows exactly the 6 codes). Called once at app start, and only when there is a
/// Wi-Fi adapter: never at runtime (a country change applies at the next app start),
/// because a regulatory change makes the driver reconfigure wlan0, and bcmdhd (BCM4381)
/// can then hang the network stack (RTNL).
pub fn set_reg(country: &str) {
    if wifi_dev().is_none() { return }
    match Command::new("sudo").args(["-n", "/usr/sbin/iw", "reg", "set", country]).output() {
        Ok(o) if o.status.success() => eprintln!("Wi-Fi regulatory domain {country}"),
        Ok(o) => eprintln!("iw reg set {country}: {}", String::from_utf8_lossy(&o.stderr).trim()),
        Err(e) => eprintln!("iw reg set {country}: {e}"),
    }
}

/// Wi-Fi regulatory domain in use (`iw reg get`, "country DE: DFS-ETSI"). The last
/// "country" line wins: a self-managed driver (bcmdhd) lists its own after the global one.
pub fn reg_country() -> String {
    run("iw", &["reg", "get"]).unwrap_or_default().lines()
        .filter_map(|l| l.strip_prefix("country ")).last().map(|r| r.split(':').next().unwrap_or("").to_string())
        .unwrap_or_default()
}
