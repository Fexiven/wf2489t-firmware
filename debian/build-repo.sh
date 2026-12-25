#!/bin/sh
# The apt repository (flat, signed) for the tablet, in out/repo:
#   wf2489t                  board support + kiosk (package/)
#   wf2489t-kiosk            the kiosk app (kiosk/)
#   linux-image-wf2489t ...  kernel (make kernel)
#   mesa-teflon-rk3576       Mesa Teflon delegate for the NPU (teflon/)
#   wf2489t-person-runtime   LiteRT interpreter + model for the person sensor (person/)
#   brcmfmac4381-firmware    BCM4381 (AP6281S) Wi-Fi firmware, from Radxa, pinned
# Signed with the key in $WF2489T_SIGNING_KEY (armored secret key) if set;
# CI publishes it on GitHub Pages. Runs in the build container.
set -eu
cd "$(dirname "$0")/.."
ls out/kernel/linux-image-wf2489t_*.deb >/dev/null 2>&1 || { echo "no kernel packages, run: make kernel"; exit 1; }
rm -rf out/repo && mkdir -p out/repo build/dl
sh package/build.sh
sh teflon/build.sh
sh person/build.sh
sh kiosk/build.sh
cp out/kiosk/*.deb out/repo/
cp out/kernel/linux-image-*.deb out/repo/

# BCM4381 (AP6281S) Wi-Fi firmware for mainline brcmfmac (kernel patch 0014):
# Radxa's rkwifibt files at a pinned commit, under the brcmfmac names
# (/lib/firmware/brcm/brcmfmac4381-sdio.*, via the merged /usr), packaged
# here (no blobs in git).
RKW=b61a1e8499a4f1956ef417cbcfaa6c2cf805ce08
RKW_URL=https://raw.githubusercontent.com/radxa/rkwifibt/$RKW/firmware/broadcom/AP6281S/wifi
F=build/brcmfmac4381-firmware
rm -rf $F && mkdir -p $F/usr/lib/firmware/brcm $F/DEBIAN
for f in fw_syn4381a0_sdio.bin:d98c91ecd0fcc2f89163df68244245be43bb6eaf4e035b8a4f26323d136a36ba:bin \
	nvram_ap6281s.txt:f484ea10bba6d4959301f7c9a132209a375d493ee2177e70fef802bd4c9721f3:txt \
	clm_syn4381a0.blob:adc05889b339591a420d40cd68ab5ccb862f64f7b37b919a068ec007001aa02c:clm_blob; do
	n=${f%%:*} sum=${f#*:} ext=${f##*:}
	sum=${sum%:*}
	[ -f build/dl/rkwifibt-$n ] || curl -sSfL -o build/dl/rkwifibt-$n $RKW_URL/$n
	echo "$sum  build/dl/rkwifibt-$n" | sha256sum -c --quiet
	cp build/dl/rkwifibt-$n $F/usr/lib/firmware/brcm/brcmfmac4381-sdio.$ext
done
# rkwifibt's licence (BSD-3-Clause: binary redistribution keeps the notice)
L=build/dl/rkwifibt-LICENSE
[ -f $L ] || curl -sSfL -o $L https://raw.githubusercontent.com/radxa/rkwifibt/$RKW/LICENSE
echo "ec1dabfa95bf2e8f0de4311a9ceacfd841c45a772bf7eab3aa4c121284616df2  $L" | sha256sum -c --quiet
install -D -m 644 $L $F/usr/share/doc/brcmfmac4381-firmware/copyright
# the firmware itself is unchanged, but a different package (paths, control, licence)
# must still upgrade on the tablet: bump this number when this block changes
FWV=1
cat > $F/DEBIAN/control <<CONTROL
Package: brcmfmac4381-firmware
Version: 0~git20260414.${RKW%${RKW#???????}}+wf$FWV
Architecture: all
Maintainer: wf2489t-firmware
Section: kernel
Priority: optional
Description: Wi-Fi firmware for the BCM4381 (AMPAK AP6281S)
 Firmware, NVRAM and CLM for the mainline brcmfmac driver
 (brcmfmac4381-sdio.*), from radxa/rkwifibt (commit $RKW).
CONTROL
dpkg-deb --root-owner-group -Zxz --build $F out/repo/brcmfmac4381-firmware_all.deb >/dev/null
cd out/repo
apt-ftparchive packages . > Packages
gzip -9nkf Packages
apt-ftparchive -o APT::FTPArchive::Release::Origin=wf2489t \
	-o APT::FTPArchive::Release::Label=wf2489t release . > Release
cp ../../package/root/usr/share/keyrings/wf2489t.gpg .
if [ -n "${WF2489T_SIGNING_KEY:-}" ]; then
	export GNUPGHOME=$(mktemp -d)
	printf '%s\n' "$WF2489T_SIGNING_KEY" | gpg -q --batch --import
	gpg -q --batch --clearsign -o InRelease Release
	gpg -q --batch -abs -o Release.gpg Release
	rm -rf "$GNUPGHOME"
else
	echo "WF2489T_SIGNING_KEY not set: repository not signed (fine for make image)"
fi
ls -l
