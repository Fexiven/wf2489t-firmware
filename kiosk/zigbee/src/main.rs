// wf2489t-zigbee: Zigbee router for the EFR32 radio (EmberZNet 6.10 NCP, EZSP v8) on
// /dev/ttyS6, run by wf2489t-zigbee.service; protocol in ../README.md. Its own small
// binary (only std, libc, serde_json): the root service loads no WebKit/GTK, and
// `cargo test -p wf2489t-zigbee` runs on the build machine.
mod ash;
mod ezsp;
mod router;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(router::main(&args))
}
