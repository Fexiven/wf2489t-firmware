// App settings in ~/.config/wf2489t-kiosk.json. Empty url = KIOSK_URL from /etc/default/kiosk;
// auto brightness starts as KIOSK_AUTO_BRIGHTNESS (yes unless "no") until changed here,
// the person wake mode as KIOSK_PERSON_WAKE ("near", anything else = room), the LED ring
// as the earlier wf2489t-mqtt service left it (led.rs).
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Conf {
    pub url: String,
    pub auto_brightness: bool,
    pub brightness: f64,     // manual level, raw backlight value
    pub screen_off_min: u32, // 0 = never
    pub pin: String,         // "salt:sha256hex", empty = no PIN
    pub country: String,     // ISO code (DE, AT, CH, GB, US) or "00" = other: Zigbee power limits
    pub zoom: f64,           // page zoom of the Home Assistant window (1.0 = 100 %)
    pub person_wake: String, // screen on for a person "room" (anywhere in the picture) or only "near"
    pub led: crate::led::LedConf, // LED ring (led.rs)
}

impl Default for Conf {
    fn default() -> Self {
        Conf { url: String::new(), auto_brightness: std::env::var("KIOSK_AUTO_BRIGHTNESS").map_or(true, |v| v != "no"), brightness: 128.0, screen_off_min: default_screen_off(), pin: String::new(), country: "DE".into(), zoom: 1.0, person_wake: default_wake(), led: Default::default() }
    }
}

/// Default "Screen off after" (minutes): KIOSK_PERSON_SCREEN_OFF (seconds) when the
/// person sensor is on, else never (0).
fn default_screen_off() -> u32 {
    if std::env::var("KIOSK_PERSON").map_or(false, |v| v == "no") { return 0 }
    let secs: u32 = std::env::var("KIOSK_PERSON_SCREEN_OFF").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    secs.div_ceil(60)
}

fn default_wake() -> String {
    if std::env::var("KIOSK_PERSON_WAKE").as_deref() == Ok("near") { "near" } else { "room" }.into()
}

fn path() -> String {
    format!("{}/.config/wf2489t-kiosk.json", std::env::var("HOME").unwrap_or_default())
}

impl Conf {
    pub fn load() -> Conf {
        std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        let p = path();
        let _ = std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap());
        // write a temporary file and rename it: a crash never leaves a half-written config
        let tmp = format!("{p}.tmp");
        let r = std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap()).and_then(|_| std::fs::rename(&tmp, &p));
        if let Err(e) = r {
            eprintln!("save {p}: {e}");
        }
    }
    pub fn ha_url(&self) -> String {
        if !self.url.is_empty() { return self.url.clone() }
        std::env::var("KIOSK_URL").unwrap_or_else(|_| "http://homeassistant.local:8123".into())
    }
    pub fn set_pin(&mut self, pin: &str) {
        if pin.is_empty() { self.pin.clear(); return }
        let mut salt = [0u8; 8];
        let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut salt));
        let salt: String = salt.iter().map(|b| format!("{b:02x}")).collect();
        self.pin = format!("{salt}:{}", hash(&salt, pin));
    }
    pub fn check_pin(&self, pin: &str) -> bool {
        match self.pin.split_once(':') {
            None => true,
            Some((salt, h)) => hash(salt, pin) == h,
        }
    }
}

fn hash(salt: &str, pin: &str) -> String {
    Sha256::digest(format!("{salt}{pin}")).iter().map(|b| format!("{b:02x}")).collect()
}
