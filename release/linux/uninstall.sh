#!/bin/sh
# DragonSlayer uninstaller for Linux. Gives the fan back to the laptop's own
# (MSI) curve, removes the app, its EC kernel module, its menu entry, its
# polkit rule and your
# "Start at login" entry, and gives GNOME's Super key back if the app had
# locked it. Your settings and history in ~/.config/DragonSlayer are kept
# unless you say otherwise.
#
# Run: sudo /opt/dragonslayer/uninstall.sh
set -u

dest=/opt/dragonslayer
if [ "$(id -u)" -ne 0 ]; then
    echo "Run it with sudo:  sudo $0"
    exit 1
fi

pkill -x dragonslayer 2>/dev/null
sleep 1
# hand the fan back to the laptop's own curve (does nothing if Secure Boot
# keeps the controller read-only: then the app never changed it)
if [ -x "$dest/dragonslayer-cli" ]; then
    "$dest/dragonslayer-cli" --backend ecsys fan auto >/dev/null 2>&1
fi

# the EC kernel module (the machine's Secure Boot key stays enrolled: other
# DKMS drivers may use it too)
modprobe -r dragonslayer_ec 2>/dev/null
for v in $(dkms status dragonslayer-ec 2>/dev/null | sed -n 's|^dragonslayer-ec/\([^,:]*\).*|\1|p' | sort -u); do
    dkms remove "dragonslayer-ec/$v" --all >/dev/null 2>&1
    rm -rf "/usr/src/dragonslayer-ec-$v"
done

rm -f /usr/local/bin/dragonslayer /usr/local/bin/dragonslayer-cli \
      /usr/share/applications/dragonslayer.desktop \
      /usr/share/icons/hicolor/256x256/apps/dragonslayer.png \
      /usr/share/polkit-1/actions/io.github.roskuttan.dragonslayer.policy
rm -rf "$dest"

# the user who ran sudo: their login entry, and the Super key if locked
data=
user=${SUDO_USER:-}
if [ -n "$user" ] && [ "$user" != root ]; then
    home=$(getent passwd "$user" | cut -d: -f6)
    uid=$(id -u "$user")
    rm -f "$home/.config/autostart/dragonslayer.desktop"
    data="$home/.config/DragonSlayer"
    if [ -f "$data/overlay-key.txt" ] && [ -S "/run/user/$uid/bus" ]; then
        sudo -u "$user" env DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus" \
            gsettings set org.gnome.mutter overlay-key "$(cat "$data/overlay-key.txt")" 2>/dev/null &&
            rm -f "$data/overlay-key.txt"
    fi
fi

echo "DragonSlayer is removed. The fan is back on the laptop's own curve."
if [ -n "$data" ] && [ -d "$data" ]; then
    printf 'Also delete your settings and history in %s ? (y/N) ' "$data"
    read -r a || a=
    case "$a" in
        [yY]*) rm -rf "$data"; echo "Settings deleted." ;;
    esac
fi
