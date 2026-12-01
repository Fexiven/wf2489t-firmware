// WF2489T kiosk: Home Assistant in a WebKitGTK window (Tauri 2), a gear button that
// opens a bundled settings page (second window), backlight and LED ring control, MQTT device.
mod conf;
mod display;
mod led;
mod mqtt;
mod net;
mod person;
mod zigbee_ui;

use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicI32};
use std::sync::{Arc, Mutex};
use tauri::ipc::CapabilityBuilder;
use tauri::{AppHandle, Manager, State, Theme, WebviewUrl, WebviewWindowBuilder};

/// package version (date of the last commit, set by the build), else the crate version
pub const VERSION: &str = match option_env!("WF2489T_VERSION") { Some(v) => v, None => env!("CARGO_PKG_VERSION") };

pub struct Kiosk {
    pub conf: Mutex<conf::Conf>,
    pub disp: Mutex<display::Disp>,
    pub touch_fd: AtomicI32,
    pub grabbed: AtomicBool,
    pub mqtt: Mutex<String>, // "off", "connecting", "connected" or the last error (mqtt.rs)
}

impl Kiosk {
    pub fn set_mqtt(&self, s: &str) { *self.mqtt.lock().unwrap() = s.to_string() }
}

// the gear button and the tap fix, injected into every page of the Home Assistant window
const INIT_JS: &str = concat!(include_str!("gear.js"), include_str!("tap.js"));

const CONNECTING: &str = "<html><body style='background:#111;color:#ccc;font:24px sans-serif;display:flex;\
align-items:center;justify-content:center;height:90vh'>Connecting to Home Assistant…</body></html>";

/// An http(s) URL with a host (other schemes and opaque origins are refused).
fn http_url(url: &str) -> Option<tauri::Url> {
    url.parse::<tauri::Url>().ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
}

/// Let pages from this URL's origin call `open_settings` (and nothing else); once per origin.
fn allow_origin(app: &AppHandle, url: &str) {
    static DONE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let Some(u) = http_url(url) else { return };
    let origin = u.origin().ascii_serialization();
    let mut done = DONE.lock().unwrap();
    if done.contains(&origin) { return }
    done.push(origin.clone());
    let cap = CapabilityBuilder::new(format!("ha-{origin}")).remote(format!("{origin}/*"))
        .window("main").permission("allow-open-settings");
    if let Err(e) = app.add_capability(cap) { eprintln!("capability {origin}: {e}") }
}

pub fn navigate(app: &AppHandle, url: &str) {
    let (Some(w), Some(u)) = (app.get_webview_window("main"), http_url(url)) else {
        eprintln!("not an http(s) URL, ignored: {url}");
        return;
    };
    let _ = w.navigate(u);
}

pub fn reload_home(app: &AppHandle) {
    let url = app.state::<Arc<Kiosk>>().conf.lock().unwrap().ha_url();
    navigate(app, &url);
}

// WebKit signals: reload after a web process crash, "connecting" page + retry every
// 10 s when HA cannot be reached, and a hang check (no JS answer in 30 s -> restart).
fn webkit_hooks(app: &AppHandle) {
    use webkit2gtk::{glib, WebViewExt};
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.with_webview(|pv| { pv.inner().connect_web_process_terminated(|wv, _| wv.reload()); });
    }
    let w = app.get_webview_window("main").unwrap();
    let app = app.clone();
    let _ = w.with_webview(move |pv| {
        let wv = pv.inner();
        let a = app.clone();
        wv.connect_web_process_terminated(move |_, reason| {
            eprintln!("web process terminated ({reason:?}), reloading");
            let a = a.clone();
            glib::timeout_add_seconds_local_once(2, move || reload_home(&a));
        });
        let a = app.clone();
        wv.connect_load_failed(move |wv, _, uri, err| {
            if err.matches(webkit2gtk::NetworkError::Cancelled) { return false }
            eprintln!("load {uri} failed: {err}, retry in 10 s");
            wv.load_alternate_html(CONNECTING, uri, None);
            let a = a.clone();
            glib::timeout_add_seconds_local_once(10, move || reload_home(&a));
            true
        });
        let answered = std::rc::Rc::new(std::cell::Cell::new(true));
        glib::timeout_add_seconds_local(30, move || {
            if !answered.get() {
                eprintln!("web page hangs, restarting the web process");
                wv.terminate_web_process();
            }
            answered.set(false);
            let ans = answered.clone();
            wv.evaluate_javascript("1", None, None, None::<&webkit2gtk::gio::Cancellable>, move |_| ans.set(true));
            glib::ControlFlow::Continue
        });
    });
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.show();
        let _ = w.maximize();
        let _ = w.set_focus();
        let _ = w.eval("window.onOpen && onOpen()");
    }
}

#[tauri::command]
fn close_settings(app: AppHandle) {
    if let Some(w) = app.get_webview_window("settings") { let _ = w.hide(); }
    if let Some(w) = app.get_webview_window("main") { let _ = w.set_focus(); }
}

// async: runs off the GTK main thread (it calls ip, iw, reads sysfs)
#[tauri::command]
async fn get_state(k: State<'_, Arc<Kiosk>>) -> Result<Value, String> {
    let c = k.conf.lock().unwrap().clone();
    let (on, lux) = { let d = k.disp.lock().unwrap(); (d.on, d.lux) };
    let temp = std::fs::read_dir("/sys/class/thermal").into_iter().flatten().flatten()
        .filter_map(|e| display::rd(&format!("{}/temp", e.path().display())).parse::<f64>().ok())
        .fold(0.0, f64::max) / 1000.0;
    let up: f64 = display::rd("/proc/uptime").split(' ').next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let (tx_normal, tx_max) = zigbee_ui::tx_levels(&c.country);
    Ok(json!({
        "country": c.country.clone(), "tx_normal": tx_normal, "tx_max": tx_max, "wifi_reg": net::reg_country(),
        "brightness": k.percent(), "auto": c.auto_brightness, "lux": lux, "on": on,
        "timeout": c.screen_off_min, "touch": k.touch_found(),
        "url": c.ha_url(), "pin": !c.pin.is_empty(),
        "net": net::interfaces(), "wifi": net::wifi_status(),
        "host": display::rd("/etc/hostname"), "temp": temp, "uptime_h": up / 3600.0,
        "version": VERSION, "mqtt_id": mqtt::device_id(),
        "mqtt": std::env::var("KIOSK_MQTT_URL").unwrap_or_default(), "mqtt_state": k.mqtt.lock().unwrap().clone(),
        "zoom": (c.zoom * 100.0).round(), "gateway": net::gateway(),
        "kernel": display::rd("/proc/sys/kernel/osrelease"), "uboot": display::rd("/proc/device-tree/chosen/u-boot,version").trim_end_matches('\0').to_string(), "debian": display::rd("/etc/debian_version"),
        "serial": display::rd("/sys/firmware/devicetree/base/serial-number").trim_end_matches('\0'),
        "mem": mem(), "disk": disk("/"), "person": person_json(&c),
        "led": {"present": led::present(), "on": c.led.on, "rgb": c.led.rgb, "brightness": c.led.brightness,
            "dim": c.led.dim, "flash": c.led.flash},
    }))
}

/// Person sensor settings (with the app's wake mode) and the live state (null:
/// the service is not running).
fn person_json(c: &conf::Conf) -> Value {
    let s = person::Settings::load();
    json!({"enabled": s.enabled, "threshold": s.threshold, "near": s.near, "wake": c.person_wake,
        "threshold_range": person::THRESHOLD, "near_range": person::NEAR, "live": person::state()})
}

#[tauri::command]
async fn get_person(k: State<'_, Arc<Kiosk>>) -> Result<Value, String> {
    let c = k.conf.lock().unwrap().clone();
    Ok(person_json(&c))
}

/// Change one or more person sensor settings; the service picks them up within a second.
#[tauri::command]
async fn set_person(k: State<'_, Arc<Kiosk>>, enabled: Option<bool>, threshold: Option<f64>, near: Option<f64>,
    wake: Option<String>) -> Result<Value, String> {
    let in_range = |v: f64, (lo, hi): (f64, f64)| v >= lo - 1e-9 && v <= hi + 1e-9;
    if threshold.is_some_and(|t| !in_range(t, person::THRESHOLD)) {
        return Err(format!("The threshold must be {} to {}", person::THRESHOLD.0, person::THRESHOLD.1));
    }
    if near.is_some_and(|n| !in_range(n, person::NEAR)) {
        return Err(format!("Near must be {} to {}", person::NEAR.0, person::NEAR.1));
    }
    if wake.as_deref().is_some_and(|w| w != "room" && w != "near") { return Err("Wake on: room or near".into()) }
    if enabled.is_some() || threshold.is_some() || near.is_some() {
        let mut s = person::Settings::load();
        if let Some(v) = enabled { s.enabled = v }
        if let Some(v) = threshold { s.threshold = (v * 100.0).round() / 100.0 }
        if let Some(v) = near { s.near = (v * 100.0).round() / 100.0 }
        s.save()?;
    }
    let c = {
        let mut c = k.conf.lock().unwrap();
        if let Some(w) = wake { c.person_wake = w; c.save(); }
        c.clone()
    };
    Ok(person_json(&c))
}

/// (used, total) RAM in bytes from /proc/meminfo
fn mem() -> [u64; 2] {
    let info = display::rd("/proc/meminfo");
    let kb = |k: &str| info.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 1024;
    let total = kb("MemTotal:");
    [total.saturating_sub(kb("MemAvailable:")), total]
}

/// (used, total) bytes of the file system at `path`
fn disk(path: &str) -> [u64; 2] {
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    let p = std::ffi::CString::new(path).unwrap();
    if unsafe { libc::statvfs(p.as_ptr(), &mut s) } != 0 { return [0, 0] }
    let (f, total) = (s.f_frsize as u64, s.f_blocks as u64 * s.f_frsize as u64);
    [total - s.f_bfree as u64 * f, total]
}

#[tauri::command]
fn set_brightness(k: State<Arc<Kiosk>>, percent: f64, save: bool) { k.set_percent(percent, save) }

/// LED ring: any of on/off, colour, brightness (1..255), the automatic modes;
/// save = false while a slider moves (saved when it is let go)
#[tauri::command]
fn set_led(k: State<Arc<Kiosk>>, on: Option<bool>, rgb: Option<[u8; 3]>, brightness: Option<u8>, dim: Option<bool>,
    flash: Option<bool>, save: bool) {
    let mut c = k.conf.lock().unwrap();
    if let Some(v) = on { c.led.on = v }
    if let Some(v) = rgb { c.led.rgb = v }
    if let Some(v) = brightness { c.led.brightness = v.max(1) }
    if let Some(v) = dim { c.led.dim = v }
    if let Some(v) = flash { c.led.flash = v }
    if save { c.save() }
}

#[tauri::command]
fn set_auto(k: State<Arc<Kiosk>>, on: bool) { k.set_auto(on) }

#[tauri::command]
fn set_timeout(k: State<Arc<Kiosk>>, minutes: u32) {
    let mut c = k.conf.lock().unwrap();
    c.screen_off_min = minutes;
    c.save();
}

#[tauri::command]
fn set_url(app: AppHandle, k: State<Arc<Kiosk>>, url: String) -> Result<(), String> {
    let url = url.trim().to_string();
    if http_url(&url).is_none() { return Err("The URL must start with http:// or https://".into()) }
    allow_origin(&app, &url);
    { let mut c = k.conf.lock().unwrap(); c.url = url; c.save(); }
    reload_home(&app);
    close_settings(app);
    Ok(())
}

#[tauri::command]
fn reload(app: AppHandle) { reload_home(&app); close_settings(app) }

#[tauri::command]
fn set_pin(k: State<Arc<Kiosk>>, pin: String) -> Result<(), String> {
    if !pin.is_empty() && !(pin.len() == 4 && pin.chars().all(|c| c.is_ascii_digit())) {
        return Err("The PIN must be 4 digits".into());
    }
    let mut c = k.conf.lock().unwrap();
    c.set_pin(&pin);
    c.save();
    Ok(())
}

#[tauri::command]
fn check_pin(k: State<Arc<Kiosk>>, pin: String) -> bool { k.conf.lock().unwrap().check_pin(&pin) }

#[tauri::command]
async fn zigbee_status() -> Value { zigbee_ui::status() }

#[tauri::command]
async fn zigbee_mode(router: bool) -> Result<(), String> { zigbee_ui::set_mode(router) }

#[tauri::command]
async fn zigbee_cmd(cmd: String, args: Value) -> Result<Value, String> { zigbee_ui::control(&cmd, args) }

#[tauri::command]
async fn zigbee_tx(k: State<'_, Arc<Kiosk>>, max: bool) -> Result<Value, String> {
    let country = k.conf.lock().unwrap().country.clone();
    zigbee_ui::set_tx(&country, max)
}

/// Country: the Zigbee transmit power limits (now) and the Wi-Fi regulatory domain (next start).
#[tauri::command]
async fn set_country(k: State<'_, Arc<Kiosk>>, code: String) -> Result<(), String> {
    if !zigbee_ui::COUNTRIES.contains(&code.as_str()) { return Err(format!("unknown country {code}")) }
    { let mut c = k.conf.lock().unwrap(); c.country = code.clone(); c.save(); }
    // the Wi-Fi regulatory domain follows at the next app start (net::set_reg): not
    // at runtime, it would reconfigure wlan0
    // the router's power above the new maximum: lower it (best effort, router may be off)
    let tx = zigbee_ui::status()["status"]["tx_power"].as_i64();
    if tx.is_some_and(|t| t > zigbee_ui::tx_levels(&code).1) { let _ = zigbee_ui::set_tx(&code, true); }
    Ok(())
}

/// Backlight off now (as after the timeout); a touch turns it on again.
#[tauri::command]
fn screen_off(k: State<Arc<Kiosk>>) { k.power(false, false) }

/// Page zoom of the Home Assistant window, 50..200 %.
#[tauri::command]
fn set_zoom(app: AppHandle, k: State<Arc<Kiosk>>, percent: f64) -> Result<(), String> {
    let z = percent.clamp(50.0, 200.0) / 100.0;
    { let mut c = k.conf.lock().unwrap(); c.zoom = z; c.save(); }
    let w = app.get_webview_window("main").ok_or("no main window")?;
    w.set_zoom(z).map_err(|e| e.to_string())
}

/// Quit; kiosk-session starts the app again after 3 s.
#[tauri::command]
fn restart_app(app: AppHandle) { app.exit(0) }

/// Reboot the tablet (sudo rule in /etc/sudoers.d/wf2489t: exactly this command).
#[tauri::command]
async fn reboot() -> Result<(), String> {
    let o = std::process::Command::new("sudo").args(["-n", "/usr/bin/systemctl", "reboot"]).output()
        .map_err(|e| e.to_string())?;
    if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
}

/// Packages with a newer version in the apt lists (from the last `apt update` of the
/// system timer; nothing is installed). Cached for 10 minutes.
#[tauri::command]
async fn updates() -> Value {
    static CACHE: Mutex<Option<(std::time::Instant, Value)>> = Mutex::new(None);
    if let Some((t, v)) = CACHE.lock().unwrap().as_ref() {
        if t.elapsed().as_secs() < 600 { return v.clone() }
    }
    let out = std::process::Command::new("apt").args(["list", "--upgradable"]).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    // "name/suite new-version arch [upgradable from: old-version]"
    let pkgs: Vec<Value> = out.lines().filter(|l| l.contains("[upgradable from:")).filter_map(|l| {
        let mut w = l.split_whitespace();
        let name = w.next()?.split('/').next()?.to_string();
        let to = w.next()?.to_string();
        let from = l.rsplit("from: ").next()?.trim_end_matches(']').to_string();
        Some(json!({"name": name, "from": from, "to": to}))
    }).collect();
    let checked = std::fs::metadata("/var/lib/apt/lists").and_then(|m| m.modified()).ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    let v = json!({"count": pkgs.len(), "packages": pkgs, "checked": checked});
    *CACHE.lock().unwrap() = Some((std::time::Instant::now(), v.clone()));
    v
}

fn main() {
    if std::env::args().any(|a| a == "--mqtt-remove") { return mqtt::remove() }
    let k = Arc::new(Kiosk {
        conf: Mutex::new(conf::Conf::load()),
        disp: Mutex::new(display::Disp::new()),
        touch_fd: AtomicI32::new(-1),
        grabbed: AtomicBool::new(false),
        mqtt: Mutex::new("off".into()),
    });
    let k2 = k.clone();
    tauri::Builder::default()
        .manage(k)
        .invoke_handler(tauri::generate_handler![open_settings, close_settings, get_state, set_brightness,
            set_auto, set_timeout, set_url, reload, set_pin, check_pin, zigbee_status, zigbee_mode, zigbee_cmd, zigbee_tx, set_country,
            screen_off, set_zoom, restart_app, reboot, updates, get_person, set_person, set_led])
        .setup(move |app| {
            // the Country setting's Wi-Fi regulatory domain, at every start (only here,
            // and only with a Wi-Fi adapter: see net::set_reg)
            let country = k2.conf.lock().unwrap().country.clone();
            std::thread::spawn(move || net::set_reg(&country));
            let url = k2.conf.lock().unwrap().ha_url();
            allow_origin(app.handle(), &url);
            // maximized, not fullscreen: the on-screen keyboard then shrinks the window
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url.parse()?))
                .title("Kiosk").decorations(false).maximized(true).theme(Some(Theme::Dark))
                .initialization_script(INIT_JS).build()?;
            let zoom = k2.conf.lock().unwrap().zoom;
            if zoom != 1.0 { if let Some(w) = app.get_webview_window("main") { let _ = w.set_zoom(zoom); } }
            WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("index.html".into()))
                .title("Settings").decorations(false).maximized(true).theme(Some(Theme::Dark))
                .visible(false).build()?;
            webkit_hooks(app.handle());
            display::start(k2.clone());
            led::start(k2.clone());
            mqtt::start(app.handle().clone(), k2.clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("tauri");
}
