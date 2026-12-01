// Home Assistant device over MQTT discovery (broker from KIOSK_MQTT_URL/_USER/_PASSWORD).
// Device id wf2489t-<MAC>-kiosk (MAC of end0).
//
// Retained topics (remove them all with `wf2489t-kiosk --mqtt-remove`):
//   homeassistant/light/<id>/display/config          Display: on/off + brightness (0-100)
//   homeassistant/switch/<id>/auto_brightness/config Auto brightness
//   homeassistant/button/<id>/reload/config          Reload
//   homeassistant/text/<id>/page_url/config          Page URL
//   wf2489t/<id>/availability                        online / offline (last will)
//   wf2489t/<id>/display/power/state, display/brightness/state, auto_brightness/state, page_url/state
// Commands (not retained): wf2489t/<id>/display/power/set (ON/OFF, also sent by
//   wf2489t-person), display/brightness/set, auto_brightness/set (ON/OFF),
//   reload/press, page_url/set
//
// Once (marker legacy_cleanup_done in the app's config): the old TouchKio device
// rpi_<last 6 of the serial> is removed from HA. Its retained topics
// homeassistant/+/<old>/+/config, homeassistant/+/<old>/config and touchkio/<old>/#
// are collected for 3 s after connecting and each gets an empty retained message.
use crate::display::rd;
use crate::Kiosk;
use rumqttc::{Client, Event, LastWill, MqttOptions, Packet, QoS};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager};

pub fn device_id() -> String {
    let mut mac = rd("/sys/class/net/end0/address");
    if mac.is_empty() {
        let mut names: Vec<String> = std::fs::read_dir("/sys/class/net").into_iter().flatten().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != "lo").collect();
        names.sort(); // the same first interface as the mqtt and person scripts (ls)
        mac = names.first().map(|n| rd(&format!("/sys/class/net/{n}/address"))).unwrap_or_default();
    }
    format!("wf2489t-{}-kiosk", mac.replace(':', ""))
}

/// TouchKio's device id: "rpi_" + the last 6 characters of the serial number, upper case
fn legacy_id() -> String {
    let serial = rd("/sys/firmware/devicetree/base/serial-number").trim_end_matches('\0').to_string();
    let tail: String = serial.chars().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect();
    format!("rpi_{}", tail.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>())
}

fn legacy_filters() -> [String; 3] {
    let old = legacy_id();
    [format!("homeassistant/+/{old}/+/config"), format!("homeassistant/+/{old}/config"), format!("touchkio/{old}/#")]
}

/// After the retained messages had 3 s to arrive: clear them, log, set the marker.
fn legacy_cleanup(client: Client, k: Arc<Kiosk>, found: Arc<std::sync::Mutex<Vec<String>>>) {
    std::thread::sleep(Duration::from_secs(3));
    let topics = std::mem::take(&mut *found.lock().unwrap());
    for f in legacy_filters() { let _ = client.unsubscribe(f); }
    for t in &topics {
        eprintln!("removed old TouchKio topic {t}");
        let _ = client.publish(t.as_str(), QoS::AtLeastOnce, true, "");
    }
    eprintln!("old TouchKio device {}: {} retained topics removed", legacy_id(), topics.len());
    let mut c = k.conf.lock().unwrap();
    c.legacy_cleanup_done = true;
    c.save();
}

fn options(suffix: &str) -> Option<MqttOptions> {
    let url = std::env::var("KIOSK_MQTT_URL").ok().filter(|u| !u.is_empty())?;
    if url.starts_with("mqtts://") || url.starts_with("ssl://") {
        eprintln!("KIOSK_MQTT_URL {url}: TLS is not built in, use mqtt://; MQTT off");
        return None;
    }
    let hostport = url.split("://").last().unwrap().trim_end_matches('/');
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().unwrap_or(1883)),
        None => (hostport.to_string(), 1883),
    };
    let mut o = MqttOptions::new(format!("{}{suffix}", device_id()), host, port);
    o.set_keep_alive(Duration::from_secs(30));
    if let Ok(user) = std::env::var("KIOSK_MQTT_USER") {
        if !user.is_empty() { o.set_credentials(user, std::env::var("KIOSK_MQTT_PASSWORD").unwrap_or_default()); }
    }
    Some(o)
}

const ENTITIES: [(&str, &str); 4] =
    [("light", "display"), ("switch", "auto_brightness"), ("button", "reload"), ("text", "page_url")];

fn discovery(id: &str) -> Vec<(String, String)> {
    let b = format!("wf2489t/{id}");
    let dev = json!({"identifiers": [id], "name": "WF2489T Kiosk", "model": "WF2489T",
                     "sw_version": crate::VERSION});
    let common = |name: &str, obj: &str| json!({"name": name, "unique_id": format!("{id}_{obj}"),
        "availability_topic": format!("{b}/availability"), "device": dev});
    let mut v = vec![];
    let mut add = |kind: &str, obj: &str, name: &str, extra: serde_json::Value| {
        let mut c = common(name, obj);
        c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v.push((format!("homeassistant/{kind}/{id}/{obj}/config"), c.to_string()));
    };
    add("light", "display", "Display", json!({"icon": "mdi:monitor-shimmer",
        "command_topic": format!("{b}/display/power/set"), "state_topic": format!("{b}/display/power/state"),
        "brightness_command_topic": format!("{b}/display/brightness/set"),
        "brightness_state_topic": format!("{b}/display/brightness/state"),
        "brightness_scale": 100, "supported_color_modes": ["brightness"]}));
    add("switch", "auto_brightness", "Auto brightness", json!({"icon": "mdi:brightness-auto",
        "command_topic": format!("{b}/auto_brightness/set"), "state_topic": format!("{b}/auto_brightness/state")}));
    add("button", "reload", "Reload", json!({"icon": "mdi:refresh", "command_topic": format!("{b}/reload/press")}));
    add("text", "page_url", "Page URL", json!({"icon": "mdi:web", "pattern": "https?://.*", "max": 255,
        "command_topic": format!("{b}/page_url/set"), "state_topic": format!("{b}/page_url/state")}));
    v
}

fn onoff(b: bool) -> String { if b { "ON".into() } else { "OFF".into() } }

pub fn start(app: AppHandle, k: Arc<Kiosk>) {
    let Some(mut o) = options("") else { eprintln!("no KIOSK_MQTT_URL: no MQTT"); return };
    k.set_mqtt("connecting");
    let id = device_id();
    let b = format!("wf2489t/{id}");
    o.set_last_will(LastWill::new(format!("{b}/availability"), "offline", QoS::AtLeastOnce, true));
    let (client, mut conn) = Client::new(o, 50);
    let fresh = Arc::new(AtomicBool::new(false));
    let legacy: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let cleaning = Arc::new(AtomicBool::new(false));

    // publisher: everything after (re)connecting, then changed states every 2 s
    let (c2, f2, b2, app2, k2) = (client.clone(), fresh.clone(), b.clone(), app.clone(), k.clone());
    std::thread::spawn(move || {
        let mut last: Vec<String> = vec![];
        loop {
            if f2.swap(false, Ordering::Relaxed) {
                for (t, m) in discovery(&id) { let _ = c2.publish(t, QoS::AtLeastOnce, true, m); }
                let _ = c2.publish(format!("{b2}/availability"), QoS::AtLeastOnce, true, "online");
                last.clear();
            }
            let url = app2.get_webview_window("main").and_then(|w| w.url().ok()).map(|u| u.as_str().chars().take(255).collect()).unwrap_or_default(); // HA text max
            let on = k2.disp.lock().unwrap().on;
            let auto = k2.conf.lock().unwrap().auto_brightness;
            let now = vec![onoff(on), k2.percent().to_string(), onoff(auto), url];
            let topics = ["display/power/state", "display/brightness/state", "auto_brightness/state", "page_url/state"];
            for (i, t) in topics.iter().enumerate() {
                if last.get(i) != Some(&now[i]) {
                    let _ = c2.publish(format!("{b2}/{t}"), QoS::AtLeastOnce, true, now[i].clone());
                }
            }
            last = now;
            std::thread::sleep(Duration::from_secs(2));
        }
    });

    std::thread::spawn(move || {
        for ev in conn.iter() {
            match ev {
                Ok(Event::Incoming(Packet::ConnAck(_))) => {
                    eprintln!("mqtt connected");
                    k.set_mqtt("connected");
                    for t in ["display/power/set", "display/brightness/set", "auto_brightness/set", "reload/press", "page_url/set"] {
                        let _ = client.subscribe(format!("{b}/{t}"), QoS::AtLeastOnce);
                    }
                    fresh.store(true, Ordering::Relaxed);
                    if !k.conf.lock().unwrap().legacy_cleanup_done && !cleaning.swap(true, Ordering::Relaxed) {
                        for f in legacy_filters() { let _ = client.subscribe(f, QoS::AtLeastOnce); }
                        let (c3, k3, l3, cl3) = (client.clone(), k.clone(), legacy.clone(), cleaning.clone());
                        std::thread::spawn(move || { legacy_cleanup(c3, k3, l3); cl3.store(false, Ordering::Relaxed) });
                    }
                }
                Ok(Event::Incoming(Packet::Publish(p))) if !p.topic.starts_with(&format!("{b}/")) => {
                    // retained message of the old TouchKio device (empty = already cleared)
                    if p.retain && !p.payload.is_empty() && cleaning.load(Ordering::Relaxed) {
                        legacy.lock().unwrap().push(p.topic.clone());
                    }
                }
                Ok(Event::Incoming(Packet::Publish(p))) => {
                    let msg = String::from_utf8_lossy(&p.payload).trim().to_string();
                    match p.topic.strip_prefix(&format!("{b}/")).unwrap_or("") {
                        "display/power/set" => k.power(msg == "ON", false),
                        "display/brightness/set" => if let Ok(v) = msg.parse::<f64>() {
                            k.set_percent(v, true);
                            k.power(true, false);
                        },
                        "auto_brightness/set" => k.set_auto(msg == "ON"),
                        "reload/press" => crate::reload_home(&app),
                        "page_url/set" => crate::navigate(&app, &msg),
                        _ => {}
                    }
                }
                Ok(_) => {}
                Err(e) => { eprintln!("mqtt: {e}"); k.set_mqtt(&e.to_string()); std::thread::sleep(Duration::from_secs(10)) }
            }
        }
    });
}

/// `--mqtt-remove`: clear every retained topic of this device, then exit.
pub fn remove() {
    let Some(o) = options("-remove") else { eprintln!("no KIOSK_MQTT_URL"); return };
    let id = device_id();
    let b = format!("wf2489t/{id}");
    let mut topics: Vec<String> = ENTITIES.iter().map(|(k, o)| format!("homeassistant/{k}/{id}/{o}/config")).collect();
    for t in ["availability", "display/power/state", "display/brightness/state", "auto_brightness/state", "page_url/state"] {
        topics.push(format!("{b}/{t}"));
    }
    let (client, mut conn) = Client::new(o, 50);
    for t in &topics { client.publish(t.as_str(), QoS::AtLeastOnce, true, "").unwrap(); }
    let mut acked = 0;
    for ev in conn.iter() {
        match ev {
            Ok(Event::Incoming(Packet::PubAck(_))) => { acked += 1; if acked == topics.len() { break } }
            Err(e) => { eprintln!("mqtt: {e}"); return }
            _ => {}
        }
    }
    for t in &topics { println!("cleared {t}") }
}
