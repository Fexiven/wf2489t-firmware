// Person sensor (wf2489t-person) settings and live state.
//
// Settings: /var/lib/wf2489t-person/settings.json {"enabled", "threshold", "near"},
// written here (the directory belongs to the kiosk user), read by the person
// service when the file changes. Missing file or key: KIOSK_PERSON (yes/no),
// KIOSK_PERSON_THRESHOLD and KIOSK_PERSON_NEAR from /etc/default/kiosk.
// Live state: /run/wf2489t-person/state, written by the service at every check
// (gone while the service is not running).
use serde::{Deserialize, Serialize};
use serde_json::Value;

const SETTINGS: &str = "/var/lib/wf2489t-person/settings.json";
pub const STATE: &str = "/run/wf2489t-person/state";
pub const THRESHOLD: (f64, f64) = (0.3, 0.8); // allowed person score threshold
pub const NEAR: (f64, f64) = (0.2, 0.7);      // allowed "near" box height (fraction of the image)

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub threshold: f64,
    pub near: f64,
}

fn env_f64(key: &str, default: f64) -> f64 {
    std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: std::env::var("KIOSK_PERSON").map_or(true, |v| v != "no"),
            threshold: env_f64("KIOSK_PERSON_THRESHOLD", 0.5),
            near: env_f64("KIOSK_PERSON_NEAR", 0.4),
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        std::fs::read_to_string(SETTINGS).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) -> Result<(), String> {
        let tmp = format!("{SETTINGS}.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap())
            .and_then(|_| std::fs::rename(&tmp, SETTINGS))
            .map_err(|e| format!("save {SETTINGS}: {e}"))
    }
}

/// The service's last state, or None when it is not running.
pub fn state() -> Option<Value> {
    std::fs::read_to_string(STATE).ok().and_then(|s| serde_json::from_str(&s).ok())
}

/// The state while the sensor is on and the state is fresh (written in the last 30 s),
/// else None: a stopped or hanging service counts as off.
pub fn live() -> Option<Value> {
    let v = state()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let fresh = v["updated"].as_i64().is_some_and(|t| (now - t).abs() <= 30);
    (v["enabled"].as_bool().unwrap_or(false) && fresh).then_some(v)
}

/// Whether the sensor sees a person for the screen ("room" or "near"); off or not
/// running = nobody, so only touch and the timeout rule apply.
pub fn seen(key: &str) -> bool { live().is_some_and(|v| v[key].as_bool().unwrap_or(false)) }
