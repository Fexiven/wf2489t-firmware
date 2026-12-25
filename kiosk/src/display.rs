// Backlight: brightness from the ambient light sensor,
// manual level, screen off after N minutes without touch, wake on touch.
//
// Auto brightness, as on a phone: logarithmic in lux, from MIN at 0 lx to full at
// FULL_LUX and above. Light measured 5 times a second (brighter at once, darker
// after about half a second), changes fade at 50 Hz in about half a second.
//
// Screen off = bl_power 4 (backlight off, panel keeps running). While it is off the
// touchscreen is grabbed (EVIOCGRAB), so the wake-up touch does not reach the page;
// it is released when the finger lifts.
//
// One screen-off rule: off when nobody touched the screen AND the person sensor
// (wf2489t-person, /run/wf2489t-person/state) saw nobody for "Screen off after"
// minutes. A person entering the room (or near: the "Wake on" setting) turns it on;
// while one is seen the idle time does not run. Sensor off, stopped or stale
// (person::seen) = nobody: only touch and the timeout.
use crate::Kiosk;
use std::io::Read;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

const BL: &str = "/sys/class/backlight/backlight";
const MIN: f64 = 10.0;
const FULL_LUX: f64 = 400.0;
const EVIOCGRAB: u64 = 0x4004_4590;

pub fn rd(p: &str) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}
fn wr(p: &str, v: &str) {
    if let Err(e) = std::fs::write(p, v) { eprintln!("write {p}: {e}") }
}

pub struct Disp {
    pub max: f64,
    pub b: f64,   // current brightness (fractional, fades towards tgt)
    tgt: f64,
    set: i64,     // last value written
    pub on: bool,
    pub lux: Option<f64>,
    last_touch: Instant,
}

impl Disp {
    pub fn new() -> Disp {
        let max = rd(&format!("{BL}/max_brightness")).parse().unwrap_or(255.0);
        let b = rd(&format!("{BL}/brightness")).parse().unwrap_or(128.0);
        // a restart while the screen was off must not leave it dark: bl_power 4 is
        // off, and only a touch or a person wakes it (both act on "!on")
        let on = rd(&format!("{BL}/bl_power")) != "4";
        Disp { max, b, tgt: b, set: b as i64, on, lux: None, last_touch: Instant::now() }
    }
}

pub fn find_als() -> Option<(String, f64)> {
    let dir = std::fs::read_dir("/sys/bus/iio/devices").ok()?.flatten()
        .map(|e| e.path().to_string_lossy().into_owned())
        .find(|p| rd(&format!("{p}/name")) == "stk3310")?;
    let scale = rd(&format!("{dir}/in_illuminance_scale")).parse().ok()?;
    Some((dir, scale))
}

fn find_touch() -> Option<String> {
    std::fs::read_dir("/sys/class/input").ok()?.flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("event"))
        .find(|n| rd(&format!("/sys/class/input/{n}/device/name")).to_lowercase().contains("touch"))
        .map(|n| format!("/dev/input/{n}"))
}

impl Kiosk {
    pub fn percent(&self) -> u32 {
        let d = self.disp.lock().unwrap();
        (d.b / d.max * 100.0).round() as u32
    }
    /// Manual brightness (1..100 %); turns auto brightness off.
    pub fn set_percent(&self, p: f64, save: bool) {
        let mut d = self.disp.lock().unwrap();
        let v = (p.clamp(1.0, 100.0) * d.max / 100.0).round().max(1.0);
        d.tgt = v;
        d.b = v;
        drop(d);
        let mut c = self.conf.lock().unwrap();
        c.auto_brightness = false;
        c.brightness = v;
        if save { c.save() }
    }
    pub fn set_auto(&self, on: bool) {
        let b = self.disp.lock().unwrap().b.round();
        let mut c = self.conf.lock().unwrap();
        c.auto_brightness = on;
        if !on { c.brightness = b }
        c.save();
    }
    /// Backlight on/off. keep_grab: a touch woke it, release the touchscreen on lift.
    pub fn power(&self, on: bool, keep_grab: bool) {
        let mut d = self.disp.lock().unwrap();
        d.on = on;
        d.last_touch = Instant::now();
        drop(d);
        wr(&format!("{BL}/bl_power"), if on { "0" } else { "4" });
        if !on || !keep_grab { self.grab(!on) }
    }
    fn grab(&self, on: bool) {
        let fd = self.touch_fd.load(Ordering::Relaxed);
        if fd >= 0 && self.grabbed.swap(on, Ordering::Relaxed) != on {
            unsafe { libc::ioctl(fd, EVIOCGRAB as _, on as libc::c_int) };
        }
    }
    pub fn touch_found(&self) -> bool { self.touch_fd.load(Ordering::Relaxed) >= 0 }
}

pub fn start(k: Arc<Kiosk>) {
    let k3 = k.clone();
    std::thread::spawn(move || person_loop(k3));
    let k2 = k.clone();
    std::thread::spawn(move || touch_loop(k2));
    std::thread::spawn(move || light_loop(k));
}

fn light_loop(k: Arc<Kiosk>) {
    let als = find_als();
    if als.is_none() { eprintln!("no light sensor: auto brightness off") }
    let mut avg = -1.0;
    let mut next_read = Instant::now();
    loop {
        let now = Instant::now();
        let (auto, manual, off_min) = {
            let c = k.conf.lock().unwrap();
            (c.auto_brightness, c.brightness, c.screen_off_min)
        };
        let mut d = k.disp.lock().unwrap();
        if now >= next_read {
            next_read = now + Duration::from_millis(200);
            if let Some((dir, scale)) = &als {
                let lux = rd(&format!("{dir}/in_illuminance_raw")).parse::<f64>().unwrap_or(0.0) * scale;
                d.lux = Some(lux);
                avg = if avg < 0.0 { lux } else { avg + if lux > avg { 0.6 } else { 0.25 } * (lux - avg) };
                if auto {
                    let f = ((1.0 + avg).ln() / (1.0 + FULL_LUX).ln()).min(1.0);
                    let t = MIN + (d.max - MIN) * f;
                    if (t - d.tgt).abs() >= 2.0 { d.tgt = t } // dead band against noise
                }
            }
            if !auto || als.is_none() { d.tgt = manual.clamp(1.0, d.max) }
        }
        let moving = (d.tgt - d.b).abs() > 0.5;
        d.b = if moving { d.b + 0.12 * (d.tgt - d.b) } else { d.tgt };
        let out = (d.b + 0.5) as i64;
        if out != d.set {
            wr(&format!("{BL}/brightness"), &out.to_string());
            d.set = out;
        }
        let idle_off = off_min > 0 && d.on && k.touch_found()
            && now.duration_since(d.last_touch) > Duration::from_secs(off_min as u64 * 60);
        drop(d);
        if idle_off { k.power(false, false) }
        std::thread::sleep(Duration::from_millis(if moving { 20 } else { 200 }));
    }
}

/// The person sensor's state file, read once a second.
fn person_loop(k: Arc<Kiosk>) {
    let mut was = false;
    loop {
        let wake = k.conf.lock().unwrap().person_wake.clone();
        let seen = crate::person::seen(if wake == "near" { "near" } else { "room" });
        if seen {
            let on = { let mut d = k.disp.lock().unwrap(); d.last_touch = Instant::now(); d.on };
            if !was && !on { k.power(true, false) } // only when someone comes in
        }
        was = seen;
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn touch_loop(k: Arc<Kiosk>) {
    // the touchscreen can go away (driver reset): look for it again every 5 s
    let mut missing_logged = false;
    loop {
        match find_touch().map(|d| (std::fs::File::open(&d), d)) {
            Some((Ok(f), dev)) => { missing_logged = false; read_touch(&k, f, &dev) }
            Some((Err(e), dev)) if !missing_logged => { eprintln!("{dev}: {e}: screen timeout off"); missing_logged = true }
            None if !missing_logged => { eprintln!("no touchscreen: screen timeout off"); missing_logged = true }
            _ => {}
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn read_touch(k: &Kiosk, mut f: std::fs::File, dev: &str) {
    k.touch_fd.store(std::os::fd::AsRawFd::as_raw_fd(&f), Ordering::Relaxed);
    // the screen was off when we started: keep the wake-up touch from the page
    if !k.disp.lock().unwrap().on { k.grab(true) }
    let mut ev = [0u8; 24]; // struct input_event on 64-bit: timeval, type, code, value
    while f.read_exact(&mut ev).is_ok() {
        let (typ, code) = (u16::from_ne_bytes([ev[16], ev[17]]), u16::from_ne_bytes([ev[18], ev[19]]));
        let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
        if typ != 1 || code != 0x14a { continue } // EV_KEY BTN_TOUCH
        if value == 1 {
            let on = { let mut d = k.disp.lock().unwrap(); d.last_touch = Instant::now(); d.on };
            if !on { k.power(true, true) }
        } else if value == 0 && k.disp.lock().unwrap().on {
            k.grab(false);
        }
    }
    eprintln!("{dev}: read failed, looking for the touchscreen again");
    // no touch device = no way to wake the screen: no timeout, and the screen on
    k.touch_fd.store(-1, Ordering::Relaxed);
    k.grabbed.store(false, Ordering::Relaxed);
    if !k.disp.lock().unwrap().on { k.power(true, false) }
}
