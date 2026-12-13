#!/bin/sh
# DragonSlayer installer for Linux (for the downloaded release tarball, or
# run from the source tree after `cargo build --release`).
#
# Copies the app to /opt/dragonslayer (owned by root, so no other program
# can swap it), adds it to the app menu, and installs a polkit rule that
# lets the active desktop user start the app's small EC helper without a
# password: the Linux version of opening without a UAC prompt. The rule
# covers only /opt/dragonslayer/dragonslayer-ec-helper, which accepts only
# the app's own allow-listed, checked changes.
#
# It also builds DragonSlayer's small EC kernel module with DKMS (rebuilt
# for every new kernel), signed with this machine's Secure Boot key (MOK).
# With Secure Boot on, that key has to be enrolled once: the installer asks
# you for a one-time password, and after the next reboot the blue "MOK
# Manager" screen asks for it again (Enroll MOK -> Continue -> Yes).
#
# Run: sudo ./install.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
dest=/opt/dragonslayer
policy=io.github.roskuttan.dragonslayer.policy

if [ "$(id -u)" -ne 0 ]; then
    echo "Run it with sudo:  sudo $0"
    exit 1
fi

# the binaries: next to this script (release tarball) or in the source tree
bin=$here
if [ ! -f "$bin/dragonslayer" ] && [ -f "$here/../../target/release/dragonslayer" ]; then
    bin=$(cd "$here/../../target/release" && pwd)
fi
# the EC module's source: in the tarball, or kernel/ in the source tree
ksrc=$here/kernel
if [ ! -f "$ksrc/dkms.conf" ] && [ -f "$here/../../kernel/dkms.conf" ]; then
    ksrc=$(cd "$here/../../kernel" && pwd)
fi
for f in "$ksrc/dkms.conf" "$ksrc/dragonslayer_ec.c" "$bin/dragonslayer" "$bin/dragonslayer-cli" "$bin/dragonslayer-ec-helper" \
         "$here/dragonslayer.desktop" "$here/dragonslayer.png" "$here/$policy" "$here/uninstall.sh"; do
    if [ ! -f "$f" ]; then
        echo "$(basename "$f") is missing. Unpack the whole download (or run cargo build --release) first."
        exit 1
    fi
done
if [ ! -x /usr/bin/pkexec ]; then
    echo "Note: pkexec (polkit) is not installed. The app needs it to reach the controller:"
    echo "      sudo apt install pkexec   (or your distribution's polkit package)"
fi

echo "Installing to $dest"
pkill -x dragonslayer 2>/dev/null || true
sleep 1
install -d -m 755 -o root -g root "$dest"
install -m 755 -o root -g root "$bin/dragonslayer" "$bin/dragonslayer-cli" "$bin/dragonslayer-ec-helper" "$here/uninstall.sh" "$dest/"
for f in LICENSE.txt README.txt; do
    if [ -f "$here/$f" ]; then install -m 644 -o root -g root "$here/$f" "$dest/"; fi
done
ln -sf "$dest/dragonslayer" /usr/local/bin/dragonslayer
ln -sf "$dest/dragonslayer-cli" /usr/local/bin/dragonslayer-cli

# app menu entry and icon
install -D -m 644 "$here/dragonslayer.desktop" /usr/share/applications/dragonslayer.desktop
install -D -m 644 "$here/dragonslayer.png" /usr/share/icons/hicolor/256x256/apps/dragonslayer.png
gtk-update-icon-cache -q -t /usr/share/icons/hicolor 2>/dev/null || true
update-desktop-database -q /usr/share/applications 2>/dev/null || true

# no password prompt for the EC helper (this exact path only)
install -D -m 644 "$here/$policy" "/usr/share/polkit-1/actions/$policy"

# the EC kernel module, with DKMS (signed with the machine key)
kver=$(uname -r)
mver=$(sed -n 's/^PACKAGE_VERSION="\(.*\)"/\1/p' "$ksrc/dkms.conf")
if ! command -v dkms >/dev/null 2>&1 || [ ! -d "/lib/modules/$kver/build" ]; then
    echo "Installing what the EC module is built with: dkms and the kernel headers"
    apt-get install -y dkms "linux-headers-$kver" >/dev/null || {
        echo "Could not install dkms / linux-headers-$kver: install them, then run this again."
        exit 1
    }
fi
for old in $(dkms status dragonslayer-ec 2>/dev/null | sed -n 's|^dragonslayer-ec/\([^,:]*\).*|\1|p' | sort -u); do
    dkms remove "dragonslayer-ec/$old" --all >/dev/null 2>&1 || true
done
rm -rf "/usr/src/dragonslayer-ec-$mver"
cp -r "$ksrc" "/usr/src/dragonslayer-ec-$mver"
dkmslog=$(dkms install "dragonslayer-ec/$mver" 2>&1) || {
    echo "$dkmslog"
    echo "Building the EC module failed: the app will still run, read-only."
}
cert=$(printf '%s\n' "$dkmslog" | sed -n 's/^Public certificate (MOK): //p' | head -1)

echo
echo "Done. Open DragonSlayer from the app menu (search \"DragonSlayer\") or run: dragonslayer"
echo "Turn on \"Start at login\" in its Automation tab if you want it at every login."
if modprobe dragonslayer_ec 2>/dev/null; then
    echo "The EC module is loaded: DragonSlayer can change fan, battery and keyboard settings."
elif [ -n "$cert" ] && mokutil --sb-state 2>/dev/null | grep -q enabled && ! mokutil --test-key "$cert" >/dev/null 2>&1; then
    echo
    echo "Secure Boot is on, so this machine's module signing key has to be enrolled once."
    echo "Pick a one-time password now; you'll type it again after the reboot:"
    if mokutil --import "$cert"; then
        echo
        echo "Now reboot. A blue \"MOK Manager\" screen appears: choose Enroll MOK -> Continue ->"
        echo "Yes, type that password, then Reboot. After that DragonSlayer can change settings."
        echo "(Until then it opens read-only.)"
    fi
else
    echo "The EC module didn't load: DragonSlayer opens read-only. See README.txt."
fi
