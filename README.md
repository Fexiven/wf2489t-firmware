# WF2489T firmware

Mainline U-Boot, a mainline kernel and Debian 13 (trixie) for the WF2489T, a
15.6" wall tablet with a Rockchip RK3576S, used as a Home Assistant wall panel.
Everything after the stock loader is built from this repository and installed
as Debian packages from its own apt repository. The tablet is unbranded
(bought from an Alibaba seller); its stock Android reports brand "Apolosign",
manufacturer "Electron".

On the tablet: U-Boot → Debian → `kiosk.service` (labwc with a bar on the left,
Home Assistant and Spotify in Chromium, the kiosk app `wf2489t-kiosk` for the
settings, the on-screen keyboard squeekboard), next to the services for
the person sensor on the NPU (`wf2489t-person`) and the Zigbee router
(`wf2489t-zigbee`).

## Hardware

| Part | Details |
| --- | --- |
| SoC | RK3576S (vendor board "R141 V10"), 4× A53 + 4× A72, Mali-G52 (Panfrost), 2-core NPU (`rocket`) |
| Memory | 4 GB LPDDR5, 64 GB eMMC (HS400ES) |
| Display | eDP 1920×1080, Goodix GT9110 touch, PWM backlight |
| Network | RTL8168h Ethernet (PCIe); Wi-Fi 6 Synaptics BCM4381 (AMPAK AP6281S, SDIO, mainline `brcmfmac`) |
| Zigbee | Silicon Labs EFR32 (EmberZNet NCP) on `ttyS6` |
| Camera | GC5035 on the MIPI DC-PHY → VICAP (raw Bayer, no ISP) |
| Sensors | SHT3x temperature/humidity, STK3311 light/proximity, KXTJ2 accelerometer, HYM8563 RTC |
| Other | RGB LED ring (PWM), relays on I/O 3 and 4 (`gpioset -t 0 relay-1=1`), ES8388 speaker, RS-485 on `ttyS1`, debug UART `ttyS0` (1,500,000 baud) |

## Build

```sh
make uboot     # out/uboot-copy1.img: TF-A + U-Boot (FIT)
make kernel    # out/kernel/*.deb: kernel, linux-image-wf2489t
make kiosk     # out/kiosk/wf2489t-kiosk_*.deb: the kiosk app and Zigbee router
make repo      # out/repo: the apt repository (signed if WF2489T_SIGNING_KEY is set)
make image     # out/root.ext4 and out/wf2489t-debian.img (needs /dev/kvm)
make all
```

Needs `make` and `podman`. Everything builds in the container from
`Containerfile` (Debian trixie, pinned by digest); the image is built with the
[debos](https://github.com/go-debos/debos) container. Sources are fetched into
`build/` and checked against the pinned commits and hashes. A package's version
is the UTC date of the last commit that changed its sources (`kernel/` and
`dts/`; `package/`; `kiosk/`; `teflon/`; `person/`), so commit before building.
CI (`.github/workflows/build.yml`) runs the same steps, publishes the apt
repository on GitHub Pages from `master` and makes a release for `v*` tags.

| Path | Contents |
| --- | --- |
| `dts/` | board device tree, used by Linux and U-Boot |
| `uboot/`, `tf-a/` | U-Boot defconfig, DT additions, patches, FIT generator; TF-A patch; `uboot/build.sh` |
| `kernel/` | config fragment, patches (`npu/`: the NPU series), build script |
| `package/` | the `wf2489t` package: kiosk session, services, udev/sudo rules, network, apt sources |
| `kiosk/` | the `wf2489t-kiosk` package: kiosk app (Rust, Tauri 2), settings page (`ui/`), Zigbee router (`zigbee/`) |
| `teflon/` | `mesa-teflon-rk3576`: Mesa's Teflon delegate with the RK3576 NPU patches |
| `person/` | `wf2489t-person-runtime`: LiteRT interpreter and the EfficientDet-Lite0 model |
| `debian/` | apt repository builder, debos recipe for the image |
| `tools/` | `install-root.sh`, `write-uboot.sh`, `rk_maskrom_boot.py` |

## Install

Prebuilt images: [Releases](https://github.com/Fexiven/wf2489t-firmware/releases).

The eMMC keeps the stock loader (DDR init + SPL, sector 64) and Rockchip's
vendor storage (sector 7168: serial number, MAC address); both are never
written. The stock SPL loads our FIT from copy 1 of the `uboot` partition
(sector 16384) and falls back to copy 2 (sector 20480) when copy 1 fails its
hash check.

1. U-Boot: write `out/uboot-copy1.img` to copy 1 and, once it has booted, to
   copy 2 as the known-good fallback. With our U-Boot running: on the tablet
   `wf2489t-write-uboot [--copy2] uboot-copy1.img`, or in USB mode (step 2)
   `tools/write-uboot.sh [--copy2] out/uboot-copy1.img /dev/sdX` on the PC.
   The stock U-Boot has the same USB mode (`ums 0 mmc 0` at its prompt). Without
   a working U-Boot: maskrom (Ctrl+B on the debug UART at power-on), then
   `tools/rk_maskrom_boot.py` with Rockchip's usbplug and
   `rkdeveloptool wl 16384 out/uboot-copy1.img`.
2. Debian: connect the tablet's USB port to the PC and hold the power key at
   power-on for about 3 s. The LED ring turns blue and the eMMC appears on the
   PC as a USB disk ("UMS disk 0"). Then as root on the PC (needs `sgdisk`,
   `e2fsck`, `resize2fs`):

   ```sh
   tools/install-root.sh /dev/sdX out/root.ext4 \
       KIOSK_URL=http://homeassistant.local:8123 KIOSK_MQTT_URL=mqtt://broker.local:1883 \
       WIFI=wifi.conf    # optional, a wpa_passphrase file
   ```

   It writes a GPT with only `uboot` and `root`, installs the root filesystem
   and grows it. Ctrl+C on the debug UART or the reset pinhole ends USB mode,
   and the tablet boots Debian. The same USB mode is the recovery for a broken
   root filesystem.

Login: `root` / `admin` (console, serial, SSH). Each install creates its own
machine ID and SSH host keys at the first boot. U-Boot boots `/boot/extlinux/extlinux.conf`
from the partition with the "legacy BIOS bootable" flag (kept up to date by
Debian's `u-boot-menu`). The LED ring shows the U-Boot state: green booting,
blue USB mode, red nothing bootable.

## Updates and packages

The image installs `wf2489t`, which adds this repository and Debian's
`trixie-security` and `trixie-updates`: the tablet updates with
`apt update && apt upgrade`, Debian security updates are installed
automatically every day. Kiosk settings are in `/etc/default/kiosk` (never
overwritten).

| Package | Contents |
| --- | --- |
| `wf2489t` | kiosk session (labwc, waybar, Chromium, squeekboard), `wf2489t-person`, udev and sudo rules, network (systemd-networkd, Ethernet preferred), watchdog; depends on everything below |
| `wf2489t-kiosk` | the kiosk app and the Zigbee router `wf2489t-zigbee` |
| `linux-image-wf2489t` | the current kernel and the Wi-Fi firmware |
| `brcmfmac4381-firmware` | BCM4381 Wi-Fi firmware from Radxa's rkwifibt (20.27.93), pinned, as `brcm/brcmfmac4381-sdio.*` |
| `mesa-teflon-rk3576` | TensorFlow Lite delegate for the NPU |
| `wf2489t-person-runtime` | LiteRT interpreter and EfficientDet-Lite0 for the person sensor |

Each kernel has its version in its name (e.g. `7.4.0-rc1-wf2489t-20261201.1200`):
an update installs beside the running kernel, the previous one stays as a
second boot entry, and `apt autoremove` removes older ones.

**Kiosk screen** (`package/root/usr/libexec/wf2489t/kiosk-session`): a bar on
the left (waybar) with buttons for Home Assistant (`KIOSK_URL`), Spotify and the
settings, and the on-screen keyboard button. Home Assistant and Spotify are
borderless, maximized Chromium windows next to it, so the on-screen keyboard
shrinks them instead of covering the page. Spotify needs Widevine, which Debian
cannot ship: once per tablet, `apt install widevine-installer` (from
trixie-backports, which the package adds) and run `widevine-installer`; it
downloads Google's Widevine and asks to accept its licence. Spotify then plays
on any Spotify Connect speaker (Premium).

**Kiosk app** (`kiosk/`, Rust with [Tauri 2](https://tauri.app) on WebKitGTK):
the settings page (it locks again with the PIN whenever another page is in
front): brightness and auto brightness, screen timeout, PIN, LED ring (colour,
brightness, dim with the room light, flash when someone comes in), network
status, Zigbee. The app is a Home Assistant device over MQTT
(`wf2489t-<MAC>-kiosk`: display, LED ring, light sensor, temperature;
`wf2489t-kiosk --mqtt-remove` deletes its entities); the person sensor service
adds the person sensor and NPU diagnostics to it. The
screen turns on when the person sensor sees someone and off after the screen
timeout with nobody seen and no touch.

**Zigbee router** (`kiosk/zigbee/`, details in its README): routes in an
existing Zigbee network (e.g. Zigbee2MQTT). Installed disabled; the settings
page switches it on, joins a network with open permit-join and shows
neighbours and counters.

**NPU**: the mainline `rocket` driver with the RK3576 series
(`kernel/patches/npu/`) and Mesa Teflon (`mesa-teflon-rk3576`), from
[rk3576-npu-open](https://github.com/Fexiven/rk3576-npu-open); devfreq scales it
between 300 and 950 MHz. The person sensor (`wf2489t-person`) runs
EfficientDet-Lite0 on it once per second. Own TensorFlow Lite models:

```python
from ai_edge_litert import interpreter as tfl
npu = tfl.load_delegate("/usr/lib/teflon-rk3576/libteflon.so")
it = tfl.Interpreter(model_path="model.tflite", experimental_delegates=[npu])
```

**eMMC**: Linux runs HS400ES (290 MB/s read, 176 MB/s write, no CRC errors)
with three fixes: the RK3576 delay-line values from Rockchip's BSP kernel
(patch 0001; mainline's values give CRC errors and timeouts), the mmc core
single-block flag fix (0002; without it reads drop to 3–10 MB/s after the
first error), and a pull-down on the data strobe (`&emmc_strb` in the board
dtsi; floating, it makes the CRC status after each written block misread).
Check `/sys/kernel/debug/mmc0/err_stats`: retries are silent in dmesg.
U-Boot runs the eMMC at 52 MHz (its RK3576 HS200/HS400 is unreliable here).

**TF-A**: the stock SPL leaves the secure watchdog running (~11 s); upstream
TF-A did not stop it, so `tf-a/patches/0001` pauses it at BL31 start. No
Rockchip BL31 and no OP-TEE are needed.

## Known issues

- Wi-Fi: WPA2 works; no WPA3-SAE yet (the firmware supplicant needs another key layout), no 6 GHz (the chip has no 6 GHz radio).
- No Bluetooth, no Thread, no microphones (the 4 PDM microphones need RK3576 support in mainline `rockchip_pdm`).
- The camera has no ISP: exposure and colours are set in software.

## Upstream status

| Change | Status |
| --- | --- |
| Linux v7.4-rc1 (`6628e7d4c6b2`) | pinned in `kernel/build.sh` |
| `0001` RK3576 eMMC HS400 delay-line values | local |
| `0002` mmc core: clear the single-block recovery flag | [applied](https://lore.kernel.org/linux-mmc/?q=s%3A%22clear+MQRQ_XFER_SINGLE_BLOCK+for+new+requests%22) to mmc `fixes`/`next` (Cc stable); drop once released |
| `&emmc_strb` pull-down (board dtsi) | [applied](https://lore.kernel.org/linux-rockchip/?q=s%3A%22Pull+down+the+eMMC+data+strobe%22) for v7.5 (Cc stable); drop once released |
| `0003`-`0008` RK3576 PWMv4 (Collabora v5) + 7.4 adaptation | not merged yet |
| `0009`-`0013` camera: GC5035 driver, DC-PHY receive mode, CSI-2 receiver, VICAP stop fixes | local |
| `npu/` rocket RK3576 series v16 + rk3576-npu-open fixes | not merged yet |
| Mesa Teflon RK3576 ([gahingwoo/mesa-rk3576](https://github.com/gahingwoo/mesa-rk3576) `1f0de937b711` + `teflon/patches/`) | not merged yet |
| `0014` brcmfmac: BCM4381 SDIO support (IDs, SDIO setup, version 1 join parameters, transmit window, KSO wake, 6 GHz chanspecs) | not sent yet |
| U-Boot v2026.10 (`5508406582f6`) + `uboot/patches/` (board, USB fixes) | local |
| TF-A `ba48f2d3b4d2` + `tf-a/patches/0001` (secure watchdog) | local |
