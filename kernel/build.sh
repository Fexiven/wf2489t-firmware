#!/bin/sh
# Mainline kernel for the WF2489T as Debian packages (runs in the build container).
# arm64 defconfig + kernel/config.fragment, board DTS from dts/, kernel/patches/*
# and the NPU patches (kernel/patches/npu/, until they are upstream). Linux 7.4
# already has the mmc core fix that was patch 0002.
# Output: out/kernel/linux-image-*.deb and
# linux-image-wf2489t (depends on the kernel and the Wi-Fi firmware, so apt
# upgrade gets new kernels). Wi-Fi (BCM4381) is mainline brcmfmac, patch 0014.
# Version: date of the last commit that changed kernel/ or dts/.
set -eu
REPO=https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git
TAG=v7.4
COMMIT=87b69755cfd30f028f8f8822a7f1ea88036f7d88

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
# no linux-headers package (nothing builds modules on the tablet)
DEB_BUILD_PROFILES=pkg.linux-upstream.nokernelheaders \
	make -C $SRC O=$PWD/$OBJ -j$(nproc) LOCALVERSION=-wf2489t-$VERSION KDEB_PKGVERSION=$VERSION bindeb-pkg
KREL=$(cat $OBJ/include/config/kernel.release)

mkdir -p out/kernel && rm -f out/kernel/*.deb
cp build/linux-image-${KREL}_${VERSION}_arm64.deb out/kernel/

# linux-image-wf2489t: always the current kernel, and the Wi-Fi firmware
# (brcmfmac4381-firmware, debian/build-repo.sh)
M=build/linux-meta
rm -rf $M && mkdir -p $M/DEBIAN
cat > $M/DEBIAN/control <<CONTROL
Package: linux-image-wf2489t
Version: $VERSION
Architecture: arm64
Maintainer: wf2489t-firmware
Depends: linux-image-$KREL (= $VERSION), brcmfmac4381-firmware
Section: kernel
Priority: optional
Description: Linux kernel for the WF2489T (meta package)
 Depends on the current mainline kernel for the WF2489T and its Wi-Fi firmware.
CONTROL
dpkg-deb --root-owner-group -Zxz --build $M out/kernel/linux-image-wf2489t_${VERSION}_arm64.deb >/dev/null
ls -l out/kernel
