// App settings in ~/.config/wf2489t-kiosk.json (the settings page changes them).
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Conf {
    pub auto_brightness: bool,
    pub brightness: f64,     // manual level, raw backlight value
    pub screen_off_min: u32, // 0 = never
    pub pin: String,         // "salt:sha256hex", empty = no PIN
    pub person_wake: String, // screen on for a person "room" (anywhere in the picture) or only "near"
    pub led: crate::led::LedConf, // LED ring (led.rs)
    pub cpu_performance: bool, // CPUs at full clock (governor "performance") or following the load (schedutil)
}

impl Default for Conf {
    fn default() -> Self {
        Conf { auto_brightness: true, brightness: 128.0, screen_off_min: 5, pin: String::new(), person_wake: "room".into(), led: Default::default(), cpu_performance: true }
    }
}

fn path() -> String {
    format!("{}/.config/wf2489t-kiosk.json", std::env::var("HOME").unwrap_or_default())
}

impl Conf {
    pub fn load() -> Conf {
        let p = path();
        // no file yet: first start, defaults
        let Ok(s) = std::fs::read_to_string(&p) else { return Conf::default() };
        serde_json::from_str(&s).unwrap_or_else(|e| {
            // never silently forget the PIN: say so (the file is only overwritten
            // when the settings are changed)
            eprintln!("{p}: {e}: default settings");
            Conf::default()
        })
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
    pub fn set_pin(&mut self, pin: &str) {
        if pin.is_empty() { self.pin.clear(); return }
        let mut salt = [0u8; 8];
        let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut salt));
        let salt: String = salt.iter().map(|b| format!("{b:02x}")).collect();
        self.pin = format!("{salt}:{}", hash(&salt, pin));
    }
    pub fn check_pin(&self, pin: &str) -> bool {
        match self.pin.split_once(':') {
            // no PIN set; a corrupt value (no salt) must not unlock
            None => self.pin.is_empty(),
            Some((salt, h)) => hash(salt, pin) == h,
        }
    }
}

fn hash(salt: &str, pin: &str) -> String {
    Sha256::digest(format!("{salt}{pin}")).iter().map(|b| format!("{b:02x}")).collect()
}
