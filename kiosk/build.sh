#!/bin/sh
# wf2489t-kiosk: the kiosk app (Home Assistant view, settings page, backlight,
# MQTT device) and the Zigbee router wf2489t-zigbee (kiosk/zigbee/), built with Debian's own Rust for
# arm64 (crates fetched by cargo at the versions in Cargo.lock); the settings
# page (ui/) is embedded in the binary.
# Version: date of the last commit that changed kiosk/.
# Depends in debian/control: the libraries as dpkg-shlibdeps lists them for
# the binary (check again after adding a crate that links a new library).
# Output: out/kiosk/wf2489t-kiosk_VERSION_arm64.deb. Runs in the build container.
set -eu
cd "$(dirname "$0")/.."
VERSION=$(TZ=UTC git log -1 --format=%cd --date=format-local:%Y%m%d.%H%M -- kiosk)
[ -n "$VERSION" ] || { echo "commit kiosk/ first"; exit 1; }
export WF2489T_VERSION=$VERSION SOURCE_DATE_EPOCH=$(git log -1 --format=%ct -- kiosk) \
	CARGO_HOME=$PWD/build/cargo CARGO_TARGET_DIR=$PWD/build/kiosk \
	CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
	PKG_CONFIG_aarch64_unknown_linux_gnu=aarch64-linux-gnu-pkg-config
# Zigbee router unit tests on the build machine (only std/libc/serde_json, no WebKit)
cargo test --manifest-path kiosk/Cargo.toml --locked -p wf2489t-zigbee
cargo build --manifest-path kiosk/Cargo.toml --release --locked --target aarch64-unknown-linux-gnu --workspace
P=build/kiosk-pkg
rm -rf $P out/kiosk && mkdir -p $P/DEBIAN $P/usr/bin $P/usr/lib/systemd/system out/kiosk
install -m 755 build/kiosk/aarch64-unknown-linux-gnu/release/wf2489t-kiosk \
	build/kiosk/aarch64-unknown-linux-gnu/release/wf2489t-zigbee $P/usr/bin/
install -m 644 kiosk/debian/wf2489t-zigbee.service $P/usr/lib/systemd/system/
install -m 755 kiosk/debian/postinst kiosk/debian/prerm kiosk/debian/postrm $P/DEBIAN/
sed "s/@VERSION@/$VERSION/" kiosk/debian/control > $P/DEBIAN/control
dpkg-deb --root-owner-group -Zxz --build $P out/kiosk/wf2489t-kiosk_${VERSION}_arm64.deb >/dev/null
echo out/kiosk/wf2489t-kiosk_${VERSION}_arm64.deb
