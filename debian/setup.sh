#!/bin/sh
# Runs inside the image (debos "run" action).
set -eu
echo wf2489t > /etc/hostname
echo "127.0.1.1	wf2489t" >> /etc/hosts
echo root:admin | chpasswd
# the release itself, with its key named (apt 3 asks for Signed-By)
echo "deb [signed-by=/usr/share/keyrings/debian-archive-keyring.gpg] https://deb.debian.org/debian trixie main non-free-firmware" > /etc/apt/sources.list
# everything for the tablet (kernel, kiosk, board support) from the local copy
# of the apt repository; the package adds the published repository for updates
echo "deb [trusted=yes] file:/var/tmp/repo ./" > /etc/apt/sources.list.d/local.list
apt-get update
# the boot splash first: its initramfs hook needs a configured fontconfig
# (/etc/fonts/fonts.conf), which apt may otherwise set up after the kernel
apt-get install -y --no-install-recommends plymouth-themes desktop-base
apt-get install -y --no-install-recommends wf2489t
rm -rf /etc/apt/sources.list.d/local.list /var/tmp/repo
ln -sf /run/systemd/resolve/stub-resolv.conf /etc/resolv.conf
apt-get clean
rm -rf /var/lib/apt/lists/*
# each installed tablet gets its own identity: systemd fills the empty
# machine-id at the first boot, sshd-keygen.service makes new SSH host keys
# (overlay/etc/systemd/system/sshd-keygen.service.d)
rm -f /etc/ssh/ssh_host_*
: > /etc/machine-id
ln -sf /etc/machine-id /var/lib/dbus/machine-id
