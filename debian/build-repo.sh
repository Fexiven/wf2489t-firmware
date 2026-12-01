#!/bin/sh
# The apt repository (flat, signed) for the tablet, in out/repo:
#   wf2489t                  board support + kiosk (package/)
#   wf2489t-kiosk            the kiosk app (kiosk/)
#   linux-image-wf2489t ...  kernel (make kernel)
#   mesa-teflon-rk3576       Mesa Teflon delegate for the NPU (teflon/)
#   wf2489t-person-runtime   LiteRT interpreter + model for the person sensor (person/)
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
