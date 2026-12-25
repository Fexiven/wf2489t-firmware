#!/bin/sh
# install-root.sh DEVICE [ROOT_IMAGE] [KIOSK_SETTING=value ...] [WIFI=FILE]
#
# Install Debian on the tablet's eMMC from the PC. Connect the tablet's USB
# port to the PC and hold the power key at power-on for about 3 s: U-Boot
# turns the LED ring blue and the eMMC shows up on the PC as a USB disk
# ("UMS disk 0"; also "ums 0 mmc 0" at the U-Boot prompt on the debug UART).
# Then, as root:
#
#   tools/install-root.sh /dev/sdX out/root.ext4 KIOSK_URL=http://homeassistant.local:8123 \
#           KIOSK_MQTT_URL=mqtt://broker.local:1883
#
# Writes a new GPT with only
#   1 uboot  sectors 16384-24575 (4 MiB, content kept: our FIT + stock copy 2)
#   2 root   sector 24576 to the end, "legacy BIOS bootable" for U-Boot
# then the root filesystem (grown to the whole partition). The stock loader
# (sector 64) and Rockchip vendor storage (sector 7168, MAC address) are
# outside all partitions and are not touched. KIOSK_* settings go into the
# installed /etc/default/kiosk. WIFI=FILE: a wpa_supplicant file (e.g.
# `wpa_passphrase SSID > wifi.conf`) becomes /etc/wpa_supplicant/wpa_supplicant-wlan0.conf
# (mode 0600, country=DE unless the file sets one), with wpa_supplicant@wlan0 enabled
# and /etc/systemd/network/80-wlan.network (DHCP via systemd-networkd).
set -eu
usage="usage: install-root.sh DEVICE [ROOT_IMAGE] [KIOSK_SETTING=value ...] [WIFI=FILE]"
dev=${1:?$usage}; shift
img=out/root.ext4
case ${1:-} in ""|*=*) ;; *) img=$1; shift ;; esac
for kv; do
	case $kv in
	KIOSK_[A-Z_]*=*) ;;
	WIFI=*) [ -f "${kv#WIFI=}" ] || { echo "no file ${kv#WIFI=}" >&2; exit 1; } ;;
	*) echo "not a kiosk setting: $kv" >&2; echo "$usage" >&2; exit 1 ;;
	esac
done

[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
for t in sgdisk e2fsck resize2fs lsblk blockdev; do
	command -v $t >/dev/null || { echo "$t not found (packages gdisk, e2fsprogs, util-linux)" >&2; exit 1; }
done
[ -b "$dev" ] && [ -f "$img" ] || { echo "no block device $dev or no image $img" >&2; exit 1; }

# only the tablet's eMMC exported by U-Boot ums
tran=$(lsblk -dno TRAN "$dev"); model=$(lsblk -dno MODEL "$dev" | sed 's/ *$//')
size=$(blockdev --getsize64 "$dev")
[ "$tran" = usb ] && [ "$model" = "UMS disk 0" ] || { echo "$dev is not U-Boot ums ($tran, $model)" >&2; exit 1; }
[ "$size" -gt $((8 * 1024 * 1024 * 1024)) ] || { echo "$dev is too small" >&2; exit 1; }
# Rockchip idblock ("RKNS") at sector 64: the stock loader is in place
magic=$(dd if="$dev" bs=512 skip=64 count=1 status=none | head -c 4)
[ "$magic" = RKNS ] || { echo "no Rockchip loader at sector 64 of $dev" >&2; exit 1; }

echo "This replaces the partition table and ALL partitions of $dev ($model, $((size / 1000000000)) GB)"
echo "except the U-Boot area, and installs $img."
printf 'Type yes to continue: '; read answer; [ "$answer" = yes ] || exit 1

for p in "$dev"?*; do umount "$p" 2>/dev/null || true; done

sgdisk --clear \
	--new=1:16384:24575 --change-name=1:uboot --typecode=1:8301 \
	--new=2:24576:0 --change-name=2:root --typecode=2:8305 --attributes=2:set:2 \
	"$dev"
partprobe "$dev" 2>/dev/null || blockdev --rereadpt "$dev"
udevadm settle
root=$(lsblk -lnpo NAME "$dev" | sed -n 3p)
[ -b "$root" ] || { echo "root partition did not appear" >&2; exit 1; }

echo "writing $img to $root"
dd if="$img" of="$root" bs=4M conv=fsync status=progress
# a desktop may auto-mount the new filesystem right away
udevadm settle; umount "$root" 2>/dev/null || true
e2fsck -f -y "$root" >/dev/null || [ $? -le 1 ]
resize2fs "$root"

if [ $# -gt 0 ]; then
	mnt=$(mktemp -d)
	mount "$root" "$mnt"
	conf=$mnt/etc/default/kiosk
	for kv; do
		key=${kv%%=*}
		if [ "$key" = WIFI ]; then
			wpa=$mnt/etc/wpa_supplicant/wpa_supplicant-wlan0.conf
			mkdir -p "${wpa%/*}" "$mnt/etc/systemd/network" "$mnt/etc/systemd/system/multi-user.target.wants"
			( umask 077
			  grep -q '^ctrl_interface=' "${kv#WIFI=}" || echo ctrl_interface=/run/wpa_supplicant
			  grep -q '^country=' "${kv#WIFI=}" || echo country=DE
			  grep -v '^[[:space:]]*#psk=' "${kv#WIFI=}" ) > "$wpa"
			chmod 600 "$wpa"
			# Ethernet (metric 1024, 80-wf2489t-wired.network) before Wi-Fi in the same
			# LAN: two equal default routes give asymmetric routing (SSH hangs)
			cat > "$mnt/etc/systemd/network/80-wlan.network" <<-'EON'
			[Match]
			Type=wlan

			[Network]
			DHCP=yes

			[DHCPv4]
			RouteMetric=2048

			[IPv6AcceptRA]
			RouteMetric=2048
			EON
			ln -sf /usr/lib/systemd/system/wpa_supplicant@.service \
				"$mnt/etc/systemd/system/multi-user.target.wants/wpa_supplicant@wlan0.service"
			echo "set Wi-Fi (wpa_supplicant@wlan0)"
			continue
		fi
		grep -v "^$key=" "$conf" > "$conf.new" || true
		printf '%s\n' "$kv" >> "$conf.new"
		cat "$conf.new" > "$conf"; rm "$conf.new"
		chmod 600 "$conf"   # the MQTT password lives in this file
		echo "set $key"
	done
	umount "$mnt"; rmdir "$mnt"
fi
sync
sgdisk --print "$dev"
echo "done: stop ums on the tablet (Ctrl+C at the U-Boot prompt) and boot"
