// RGB LED ring (/sys/class/leds/rgb:status, multicolor: multi_intensity "r g b" and
// brightness; group video may write them, udev rule 70-wf2489t-led.rules).
// U-Boot lights it during boot; from the app's start on it shows the saved setting.
//
// Setting (app config "led"): on/off, colour, brightness, and two automatic modes:
//   dim   = scale the brightness with the room light (the backlight's lux reading)
//   flash = full brightness for 2 s when the person sensor starts seeing someone
// Brightness changes fade in about a quarter of a second; the colour changes at once.
use crate::display::rd;
use crate::Kiosk;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LED: &str = "/sys/class/leds/rgb:status";
/// the earlier wf2489t-mqtt service's state ("on|off,brightness,red,green,blue"):
/// the first setting of a tablet that had it
const OLD_STATE: &str = "/var/lib/wf2489t-led/state";
const FULL_LUX: f64 = 400.0;
const FLASH: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct LedConf {
    pub on: bool,
    pub rgb: [u8; 3],
    pub brightness: u8, // 1..255
    pub dim: bool,
    pub flash: bool,
}

impl Default for LedConf {
    fn default() -> Self {
        let mut c = LedConf { on: false, rgb: [255, 255, 255], brightness: 255, dim: false, flash: false };
        let old = rd(OLD_STATE);
        let v: Vec<&str> = old.split(',').collect();
        if let [s, b, r, g, bl] = v[..] {
            if let (Ok(b), Ok(r), Ok(g), Ok(bl)) = (b.parse(), r.parse(), g.parse(), bl.parse()) {
                c = LedConf { on: s == "on", rgb: [r, g, bl], brightness: b, ..c };
            }
        }
        c.brightness = c.brightness.max(1);
        c
    }
}

/// write one attribute; the first failure is logged (it is retried on every change)
fn wr(p: &str, v: &str) -> bool {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let r = std::fs::write(format!("{LED}/{p}"), v);
    if let Err(e) = &r {
        if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) { eprintln!("write {LED}/{p}: {e}") }
    }
    r.is_ok()
}

pub fn present() -> bool { std::path::Path::new(LED).exists() }

pub fn start(k: Arc<Kiosk>) {
    if !present() { eprintln!("no LED ring ({LED})"); return }
    std::thread::spawn(move || run(k));
}

fn run(k: Arc<Kiosk>) {
    let max: f64 = rd(&format!("{LED}/max_brightness")).parse().unwrap_or(255.0);
    let mut rgb: Option<[u8; 3]> = None; // last colour written
    let (mut b, mut set) = (0.0f64, -1i64); // current (fading) and last written brightness
    let mut lux = -1.0f64;                 // smoothed room light
    let (mut seen, mut flash_until, mut next_person) = (false, Instant::now(), Instant::now());
    loop {
        let now = Instant::now();
        let c = k.conf.lock().unwrap().led.clone();
        if c.flash && now >= next_person {
            next_person = now + Duration::from_secs(1);
            let s = crate::person::seen("room");
            if s && !seen { flash_until = now + FLASH }
            seen = s;
        }
        if !c.flash { flash_until = now }
        if rgb != Some(c.rgb) {
            let [r, g, bl] = c.rgb;
            if wr("multi_intensity", &format!("{r} {g} {bl}")) { rgb = Some(c.rgb) }
        }
        let mut tgt = if c.on { c.brightness as f64 / 255.0 * max } else { 0.0 };
        if c.on && c.dim {
            if let Some(l) = k.disp.lock().unwrap().lux {
                lux = if lux < 0.0 { l } else { lux + 0.1 * (l - lux) };
                let f = ((1.0 + lux).ln() / (1.0 + FULL_LUX).ln()).clamp(0.05, 1.0);
                tgt = (tgt * f).max(1.0);
            }
        }
        if now < flash_until { tgt = max }
        let moving = (tgt - b).abs() > 0.5;
        b = if moving { b + 0.2 * (tgt - b) } else { tgt };
        let out = b.round() as i64;
        if out != set && wr("brightness", &out.to_string()) { set = out }
        std::thread::sleep(Duration::from_millis(if moving { 20 } else { 200 }));
    }
}

/// HA's JSON light state
pub fn state_json(c: &LedConf) -> serde_json::Value {
    serde_json::json!({"state": if c.on { "ON" } else { "OFF" }, "brightness": c.brightness, "color_mode": "rgb",
        "color": {"r": c.rgb[0], "g": c.rgb[1], "b": c.rgb[2]}})
}

/// A JSON light command from HA: {"state": "ON"|"OFF", "brightness": 0-255, "color": {"r","g","b"}}
pub fn command(k: &Kiosk, msg: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(msg) else { eprintln!("led_ring/set: not JSON: {msg}"); return };
    let mut c = k.conf.lock().unwrap();
    let byte = |x: &serde_json::Value| x.as_f64().map(|f| f.round().clamp(0.0, 255.0) as u8);
    if let Some(s) = v["state"].as_str() { c.led.on = s == "ON" }
    if let Some(b) = byte(&v["brightness"]) {
        if b == 0 { c.led.on = false } else { c.led.brightness = b }
    }
    let col = &v["color"];
    if let (Some(r), Some(g), Some(b)) = (byte(&col["r"]), byte(&col["g"]), byte(&col["b"])) { c.led.rgb = [r, g, b] }
    c.save();
}
