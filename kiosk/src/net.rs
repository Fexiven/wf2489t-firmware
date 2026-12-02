// Network status (read-only) from /sys, `ip` and `iw dev X link`.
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

/// Wi-Fi as status only: the networks come from the install (tools/install-root.sh
/// WIFI=FILE, wpa_supplicant@wlan0 + systemd-networkd, its country= sets the Wi-Fi
/// region); the app never scans, connects or reconfigures wlan0.
pub fn wifi_status() -> String {
    match interfaces().into_iter().find(|i| i["wifi"] == true) {
        None => "no Wi-Fi adapter".into(),
        Some(i) => match i["ssid"].as_str() {
            Some(ssid) => format!("{}: connected to {ssid}", i["name"].as_str().unwrap_or("")),
            None => format!("{}: not connected", i["name"].as_str().unwrap_or("")),
        },
    }
}
