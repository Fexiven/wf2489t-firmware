// All app commands need an ACL entry (capabilities/settings.json).
fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "get_state", "set_brightness", "set_auto",
            "set_timeout", "set_pin", "check_pin", "zigbee_status", "zigbee_mode", "zigbee_cmd", "zigbee_tx",
            "screen_off", "easter_egg", "restart_app", "reboot", "updates", "set_person", "set_led",
            "set_cpu_mode",
        ]),
    ))
    .expect("tauri build");
}
