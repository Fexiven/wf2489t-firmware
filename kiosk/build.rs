// All app commands need an ACL entry; the HA page only gets "open_settings".
fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "open_settings", "close_settings", "get_state", "set_brightness", "set_auto",
            "set_timeout", "set_url", "reload", "set_pin", "check_pin", "zigbee_status", "zigbee_mode", "zigbee_cmd", "zigbee_tx", "set_country",
            "screen_off", "set_zoom", "restart_app", "reboot", "updates", "get_person", "set_person", "set_led",
        ]),
    ))
    .expect("tauri build");
}
