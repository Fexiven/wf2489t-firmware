# WF2489T firmware

Mainline U-Boot, a mainline Linux kernel and Debian 13 (trixie) for the WF2489T,
a 15.6" wall tablet (Rockchip RK3576S) used as a Home Assistant wall panel.
Everything after the stock loader is built here and installed as Debian packages
from this repository's own apt repository.

The tablet is unbranded (sold on Alibaba; its stock Android says "Apolosign",
"Electron"). Units differ inside: this firmware is tested on one with a BCM4381
Wi-Fi chip and the Zigbee radio. Units with the AIC8800 Wi-Fi chip get no Wi-Fi.

What you get on the screen: a bar on the left with **Home Assistant**,
**Spotify** and the **settings**. Home Assistant and Spotify run in Chromium,
the settings page is the kiosk app. The tablet is also a Home Assistant device
over MQTT (display, LED ring, light sensor, person sensor) and a Zigbee router,
and it turns its screen on when the camera sees someone.

## Install

You need a Linux PC, a USB-C cable and the files from
[Releases](https://github.com/Fexiven/wf2489t-firmware/releases).

1. **U-Boot (once per tablet).** From stock Android with `adb root`, write
   `uboot-copy1.img` to sector 16384 of the eMMC. With our U-Boot already on
   the tablet: `wf2489t-write-uboot uboot-copy1.img`. Write copy 2 (`--copy2`)
   only after copy 1 has booted: it is the fallback.
2. **USB mode.** Connect the tablet to the PC and hold the power key while
   switching it on (about 3 s). The LED ring turns blue and the eMMC shows up
   on the PC as a USB disk, "UMS disk 0".
3. **Debian.** On the PC, as root (needs `sgdisk`, `e2fsck`, `resize2fs`):

   ```sh
   xz -d root.ext4.xz
   tools/install-root.sh /dev/sdX root.ext4 \
       KIOSK_URL=http://homeassistant.local:8123 \
       KIOSK_MQTT_URL=mqtt://broker.local:1883 \
       WIFI=wifi.conf        # optional: wpa_passphrase SSID > wifi.conf
   ```

   It asks before writing. It keeps the stock loader (sector 64) and the
   vendor storage with the serial number and MAC address (sector 7168); both
   are never written.
4. **Boot.** Press the reset pinhole (or unplug the power). The tablet boots
   into the kiosk.

Login `root` / `admin` (screen, serial, SSH). Settings: `/etc/default/kiosk`
(Home Assistant address and MQTT login), everything else in the settings page.

**Spotify** needs Google's Widevine, which no Linux distribution may ship. Once
per tablet: `apt install widevine-installer`, then run `widevine-installer` (it
downloads Widevine and asks you to accept Google's licence). Spotify then
controls any Spotify Connect speaker (Premium).

**Updates:** `apt update && apt upgrade`. Debian security updates install
themselves every day.

**Recovery:** USB mode (step 2) also repairs a broken system: reinstall, or
mount the root partition on the PC. A broken U-Boot copy 1 falls back to copy 2.
If both hang: maskrom via the debug UART (Ctrl+B at power-on), then
`tools/rk_maskrom_boot.py` with Rockchip's DDR init and usbplug and
`rkdeveloptool wl 16384 uboot-copy1.img`.

LED ring during boot: green = booting, blue = USB mode, red = nothing bootable.

## Hardware

| Part | Details |
| --- | --- |
| SoC | RK3576S, 4× A53 + 4× A72, Mali-G52 GPU (Panfrost), 2-core NPU (`rocket`) |
| Memory | 4 GB LPDDR5, 64 GB eMMC (the chip differs per unit) |
| Display | 1920×1080 eDP, Goodix touch, PWM backlight |
| Network | RTL8168h Ethernet; Wi-Fi BCM4381 (AMPAK AP6281S) with mainline `brcmfmac` |
| Zigbee | Silicon Labs EFR32 (EmberZNet) on `ttyS6` |
| Camera | GC5035 (raw Bayer, no ISP in mainline) |
| Sensors | SHT3x temperature/humidity, STK3311 light, KXTJ2 accelerometer, HYM8563 clock |
| Other | RGB LED ring, two relays (`gpioset -t 0 relay-1=1`), speaker, RS-485 on `ttyS1`, debug UART `ttyS0` (1,500,000 baud) |

## How it works

- **Boot:** stock loader → our FIT from the `uboot` partition (upstream TF-A +
  mainline U-Boot) → `/boot/extlinux/extlinux.conf` (written by Debian's
  `u-boot-menu`) → kernel. TF-A patch 0001 stops the secure watchdog that the
  stock loader leaves running.
- **Screen** (`package/root/usr/libexec/wf2489t/kiosk-session`): labwc, the bar
  (waybar), one Chromium per page, the kiosk app, the on-screen keyboard
  (squeekboard). The windows are maximized, not full screen, so the keyboard
  shrinks them instead of covering the page.
- **Kiosk app** (`kiosk/`, Rust + Tauri 2): the settings page (PIN, display,
  LED ring, network, Zigbee, person sensor), backlight and LED ring control,
  and the MQTT device. `wf2489t-kiosk --mqtt-remove` deletes its entities.
- **Zigbee router** (`kiosk/zigbee/`, see its README): joins an existing
  network (e.g. Zigbee2MQTT). Off by default; switched on in the settings.
- **Person sensor** (`wf2489t-person`): EfficientDet-Lite2 on the NPU through
  Mesa Teflon, about once per second; never on the CPU, images are never stored.
- **eMMC:** Linux runs HS400ES. It needs the RK3576 delay-line values from
  Rockchip's kernel (patch 0001) and a pull-down on the data strobe (board dtsi);
  the mmc core fix that was patch 0002 is in Linux 7.4. Check
  `/sys/kernel/debug/mmc0/err_stats`: retries don't show in dmesg. U-Boot uses 52 MHz.

| Package | Contents |
| --- | --- |
| `wf2489t` | the kiosk session, services, udev and sudo rules, network, apt sources, zram swap |
| `wf2489t-kiosk` | the kiosk app and the Zigbee router |
| `linux-image-wf2489t` | the current kernel and the Wi-Fi firmware (`brcmfmac4381-firmware`) |
| `mesa-teflon-rk3576` | TensorFlow Lite delegate for the NPU |
| `wf2489t-person-runtime` | LiteRT interpreter and the EfficientDet-Lite2 model |

## Build

```sh
make uboot     # out/uboot-copy1.img
make kernel    # out/kernel/*.deb
make kiosk     # out/kiosk/wf2489t-kiosk_*.deb
make repo      # out/repo, the apt repository (signed if WF2489T_SIGNING_KEY is set)
make image     # out/root.ext4 (needs /dev/kvm)
```

Needs `make` and `podman`; everything builds in the container from
`Containerfile`, with sources pinned by commit or hash. A package's version is
the date of the last commit that changed it, so commit before building. CI
does the same, publishes the apt repository on GitHub Pages from `master` and
makes a release for each `v*` tag.

| Path | Contents |
| --- | --- |
| `dts/` | the board device tree (Linux and U-Boot) |
| `uboot/`, `tf-a/` | U-Boot config, patches and FIT script; TF-A patch |
| `kernel/` | config fragment and patches (`npu/`: the NPU series) |
| `package/`, `kiosk/` | the `wf2489t` and `wf2489t-kiosk` packages |
| `teflon/`, `person/` | NPU delegate and person sensor runtime |
| `debian/` | apt repository and image builders |
| `tools/` | `install-root.sh`, `write-uboot.sh`, `rk_maskrom_boot.py` |

## Known issues

- Wi-Fi: WPA2 only, no WPA3 yet.
- No Bluetooth, no microphones (4 PDM microphones, no mainline support yet).
- The camera has no ISP: exposure is set in software.

## Upstream status

| Change | Status |
| --- | --- |
| Linux v7.4 (`87b69755cfd3`) | pinned in `kernel/build.sh`; the move from 7.4-rc1 dropped 5 patches that are upstream now (see below) |
| `0001` RK3576 eMMC HS400 delay-line values | local |
| `0002` mmc core: clear the single-block recovery flag | [applied](https://lore.kernel.org/linux-mmc/?q=s%3A%22clear+MQRQ_XFER_SINGLE_BLOCK+for+new+requests%22) to mmc `fixes`/`next` (Cc stable); **in Linux 7.4**, the patch is gone |
| `&emmc_strb` pull-down (board dtsi) | [applied](https://lore.kernel.org/linux-rockchip/?q=s%3A%22Pull+down+the+eMMC+data+strobe%22) for v7.5 (Cc stable); drop once released |
| `0003`-`0008` RK3576 PWMv4 (Collabora v5) + 7.4 adaptation | not merged yet |
| `0009`-`0013` camera: GC5035 driver, DC-PHY receive mode, CSI-2 receiver, VICAP stop fixes | local |
| `0014` brcmfmac: BCM4381 SDIO support | not sent yet |
| `npu/` rocket RK3576 series v16 + rk3576-npu-open fixes | not merged yet; v16 `0001`–`0004` (clocks by name, completion under the job lock, reset sequence, scheduler entity ownership) are in Linux 7.4 and were dropped |
| Mesa Teflon RK3576 ([gahingwoo/mesa-rk3576](https://github.com/gahingwoo/mesa-rk3576) `1f0de937b711` + `teflon/patches/`) | not merged yet |
| U-Boot v2026.10 (`5508406582f6`) + `uboot/patches/` | local |
| TF-A `ba48f2d3b4d2` + `tf-a/patches/0001` (secure watchdog) | local |
