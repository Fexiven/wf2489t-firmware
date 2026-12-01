#!/bin/sh
# Mainline kernel for the WF2489T as Debian packages (runs in the build container).
# arm64 defconfig + kernel/config.fragment, board DTS from dts/, kernel/patches/*
# and the NPU patches (kernel/patches/npu/, until they are upstream).
# Output: out/kernel/linux-image-*.deb, linux-headers-*.deb, the Wi-Fi driver
# and linux-image-wf2489t (depends on both, so apt upgrade gets new kernels).
# Version: date of the last commit that changed kernel/ or dts/.
set -eu
REPO=https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git
TAG=v7.4-rc1
COMMIT=6628e7d4c6b25c8d18f1345e3a20d21829aae7e4

SRC=build/linux OBJ=build/linux-obj
if [ ! -d $SRC/.git ]; then
	git init -q $SRC
	git -C $SRC fetch -q --depth 1 $REPO tag $TAG
fi
[ "$(git -C $SRC rev-parse $TAG^{commit})" = $COMMIT ] || { echo "$TAG is not $COMMIT"; exit 1; }

# pristine tree + our changes (unchanged files keep their mtime, so rebuilds stay incremental)
git -C $SRC checkout -q --detach $COMMIT
git -C $SRC reset -q --hard
git -C $SRC clean -q -fdx
for p in kernel/patches/*.patch kernel/patches/npu/v16/*.patch kernel/patches/npu/rk3576-npu-open/*.patch; do
	[ -e "$p" ] || continue; git -C $SRC apply "$PWD/$p"
done
cp dts/rk3576s-wf2489t.dtsi dts/rk3576s-wf2489t.dts $SRC/arch/arm64/boot/dts/rockchip/
echo 'dtb-$(CONFIG_ARCH_ROCKCHIP) += rk3576s-wf2489t.dtb' >> $SRC/arch/arm64/boot/dts/rockchip/Makefile

# reproducible: build date and package version from the last kernel commit
export SOURCE_DATE_EPOCH=$(git log -1 --format=%ct -- kernel dts)
VERSION=$(TZ=UTC git log -1 --format=%cd --date=format-local:%Y%m%d.%H%M -- kernel dts)
# no "-dirty" from the patched git tree in the kernel release (scripts/setlocalversion)
export GIT_DIR=/nonexistent
export ARCH=arm64 CROSS_COMPILE=aarch64-linux-gnu- KBUILD_BUILD_USER=wf2489t KBUILD_BUILD_HOST=build \
	KBUILD_BUILD_TIMESTAMP="$(date -u -d @$SOURCE_DATE_EPOCH)"
mkdir -p $OBJ
make -s -C $SRC O=$PWD/$OBJ defconfig
$SRC/scripts/kconfig/merge_config.sh -m -O $OBJ $OBJ/.config kernel/config.fragment >/dev/null
make -s -C $SRC O=$PWD/$OBJ olddefconfig
rm -f build/*.deb build/*.buildinfo build/*.changes
# the version is part of the kernel release (7.4.0-rc1-wf2489t-20261130.1200):
# each update installs beside the running kernel instead of over its modules,
# and the previous kernel stays as a second extlinux entry (apt autoremove
# keeps the running, the newest and the previous one)
# not -s: one line per built file, so the CI log shows progress
make -C $SRC O=$PWD/$OBJ -j$(nproc) LOCALVERSION=-wf2489t-$VERSION KDEB_PKGVERSION=$VERSION bindeb-pkg
KREL=$(cat $OBJ/include/config/kernel.release)

mkdir -p out/kernel && rm -f out/kernel/*.deb
cp build/linux-image-${KREL}_${VERSION}_arm64.deb build/linux-headers-${KREL}_${VERSION}_arm64.deb out/kernel/

# Wi-Fi: Synaptics/Broadcom BCM4381 (AMPAK AP6281S): bcmdhd from Armbian's
# DKMS package, built against this kernel (mainline brcmfmac has no BCM4381).
# In-band SDIO interrupt (no DT GPIOs needed), no static buffer module (its
# 4 MiB contiguous block fails after boot). Firmware: bcmdhd-firmware
# (debian/build-repo.sh), found by chip name in /lib/firmware/bcmdhd.
BCM_VERSION=101.10.591.52.27-11
BCM_DEB=bcmdhd-sdio-dkms_${BCM_VERSION}_all.deb
BCM_SHA256=3ea1ccb7a2760b470879109c52333cd1a9d67d7f31c8be523d8ebbfca02397cd
BCM=build/bcmdhd
mkdir -p build/dl
[ -f build/dl/$BCM_DEB ] || curl -sSfL -o build/dl/$BCM_DEB \
	https://github.com/armbian/bcmdhd-dkms/releases/download/$BCM_VERSION/$BCM_DEB
echo "$BCM_SHA256  build/dl/$BCM_DEB" | sha256sum -c --quiet
rm -rf $BCM && mkdir -p $BCM && dpkg-deb -x build/dl/$BCM_DEB $BCM/deb
BCM_SRC=$BCM/deb/usr/src/bcmdhd-sdio-$BCM_VERSION
for p in kernel/bcmdhd/*.patch; do [ -e "$p" ] || continue; patch -s -p1 -d $BCM_SRC < $p; done
BCM_FW=/lib/firmware/bcmdhd
make -s -C $SRC O=$PWD/$OBJ M=$PWD/$BCM_SRC/src -j$(nproc) \
	CONFIG_BCMDHD_SDIO=y CONFIG_BCMDHD_PCIE= CONFIG_BCMDHD_USB= \
	CONFIG_BCMDHD_OOB= CONFIG_BCMDHD_DTS= CONFIG_DHD_USE_STATIC_BUF= \
	CONFIG_BCMDHD_FW_PATH="\"$BCM_FW/fw_bcmdhd.bin\"" \
	CONFIG_BCMDHD_NVRAM_PATH="\"$BCM_FW/nvram.txt\"" \
	CONFIG_BCMDHD_CLM_PATH="\"$BCM_FW/clm_bcmdhd.blob\"" modules
mkdir -p $BCM/pkg/lib/modules/$KREL/updates/bcmdhd
${CROSS_COMPILE}strip --strip-debug -o $BCM/pkg/lib/modules/$KREL/updates/bcmdhd/bcmdhd_sdio.ko $BCM_SRC/src/bcmdhd_sdio.ko
mkdir -p $BCM/pkg/DEBIAN
cat > $BCM/pkg/DEBIAN/control <<CONTROL
Package: bcmdhd-sdio-modules-$KREL
Version: $VERSION
Architecture: arm64
Maintainer: wf2489t-firmware
Depends: linux-image-$KREL, bcmdhd-firmware
Section: kernel
Priority: optional
Description: Synaptics/Broadcom bcmdhd SDIO Wi-Fi driver for Linux $KREL
 Armbian's bcmdhd driver (armbian/bcmdhd-dkms $BCM_VERSION) for the BCM4381
 (AP6281S) of the WF2489T, built for the WF2489T kernel $KREL.
CONTROL
printf '#!/bin/sh\nset -e\ndepmod -a %s\n' $KREL > $BCM/pkg/DEBIAN/postinst
cp $BCM/pkg/DEBIAN/postinst $BCM/pkg/DEBIAN/postrm
chmod 755 $BCM/pkg/DEBIAN/postinst $BCM/pkg/DEBIAN/postrm
dpkg-deb --root-owner-group -Zxz --build $BCM/pkg out/kernel/bcmdhd-sdio-modules-${KREL}_${VERSION}_arm64.deb >/dev/null

# linux-image-wf2489t: always the current kernel and its Wi-Fi driver
M=build/linux-meta
rm -rf $M && mkdir -p $M/DEBIAN
cat > $M/DEBIAN/control <<CONTROL
Package: linux-image-wf2489t
Version: $VERSION
Architecture: arm64
Maintainer: wf2489t-firmware
Depends: linux-image-$KREL (= $VERSION), bcmdhd-sdio-modules-$KREL (= $VERSION)
Section: kernel
Priority: optional
Description: Linux kernel for the WF2489T (meta package)
 Depends on the current mainline kernel for the WF2489T and its Wi-Fi driver.
CONTROL
dpkg-deb --root-owner-group -Zxz --build $M out/kernel/linux-image-wf2489t_${VERSION}_arm64.deb >/dev/null
ls -l out/kernel
