#!/bin/sh
# Linux: tests EC writes through DragonSlayer's EC module on the real
# laptop, then puts every setting back the way it was. Also checks that the
# module itself refuses writes the app would never make.
# Run once the module loads (Secure Boot key enrolled):
#   sudo research/linux-write-test.sh [path/to/dragonslayer-cli]
set -u
cli=${1:-$(dirname "$0")/../target/release/dragonslayer-cli}
dev=/dev/dragonslayer_ec
if [ "$(id -u)" -ne 0 ]; then echo "Run it with sudo."; exit 1; fi
[ -e "$dev" ] || modprobe dragonslayer_ec || { echo "The EC module doesn't load (key not enrolled?)."; exit 1; }

byte() { dd if="$dev" bs=1 skip=$(($1)) count=1 2>/dev/null | od -An -tu1 | tr -d ' \n'; }
curve() { dd if="$dev" bs=1 skip=$(($1)) count=7 2>/dev/null | od -An -tu1 | xargs | tr ' ' ','; }
fails=0
ok() { echo "  ok    $1"; }
bad() { echo "  FAIL  $1"; fails=$((fails + 1)); }
cli() { out=$("$cli" --backend ecsys "$@" 2>&1); }
# write one raw byte straight to the device (octal escape): must be refused
refused() {
    if printf "$2" | dd of="$dev" bs=1 seek=$(($1)) conv=notrunc 2>/dev/null; then
        bad "module accepted $3"
    else
        ok "module refuses $3"
    fi
}

kbd0=$(( $(byte 0xF3) & 3 ))
chg0=$(( $(byte 0xEF) & 127 ))
boost0=$(( ($(byte 0x98) >> 7) & 1 ))
fan0=$(byte 0xF4)
cam0=$(( ($(byte 0x2E) >> 1) & 1 ))
cpu0=$(curve 0x72)
echo "before: keyboard=$kbd0 charge=$chg0% boost=$boost0 fan_mode=$fan0 webcam=$cam0 curve=$cpu0"
echo "  (backend: $("$cli" --backend ecsys status 2>&1 | head -1))"

echo "writes (each read back):"
k=$(( (kbd0 + 1) % 4 ))
cli kbd $k && [ $(( $(byte 0xF3) & 3 )) -eq $k ] && ok "keyboard light -> $k" || bad "keyboard light: $out"
cli charge 80 && [ $(( $(byte 0xEF) & 127 )) -eq 80 ] && ok "battery limit -> 80%" || bad "battery limit: $out"
cli curve quiet && [ "$(byte 0xF4)" -eq 141 ] && [ "$(curve 0x72)" = "30,33,33,45,58,70,85" ] && [ "$(curve 0x8A)" = "30,33,33,45,58,70,85" ] \
    && ok "custom curve (Quiet preset), both tables" || bad "custom curve: $out"
cli boost on && [ $(( ($(byte 0x98) >> 7) & 1 )) -eq 1 ] && ok "Cooler Boost on" || bad "Cooler Boost on: $out"
sleep 6
rpm=$("$cli" --backend ecsys status 2>&1 | sed -n 's/^Fan speed *: \([0-9]*\) RPM/\1/p')
echo "        fan after 6 s of Cooler Boost: $rpm RPM"
cli boost off && [ $(( ($(byte 0x98) >> 7) & 1 )) -eq 0 ] && ok "Cooler Boost off" || bad "Cooler Boost off: $out"
c=$(( 1 - cam0 ))
cli webcam "$([ $c -eq 1 ] && echo on || echo off)" && [ $(( ($(byte 0x2E) >> 1) & 1 )) -eq $c ] && ok "webcam power -> $c" || bad "webcam: $out"

echo "refusals (written straight to the module):"
refused 0x68 '\020' "a temperature register"
refused 0xF4 '\377' "an invalid fan mode"
refused 0x78 '\036' "30% at the hottest curve point (fan floor)"
refused 0xF2 '\301' "shift mode (not verified on this laptop)"

echo "putting everything back:"
cli kbd $kbd0 && ok "keyboard light $kbd0" || bad "keyboard light: $out"
cli charge $chg0 && ok "battery limit $chg0%" || bad "battery limit: $out"
cli boost "$([ $boost0 -eq 1 ] && echo on || echo off)" && ok "Cooler Boost $boost0" || bad "boost: $out"
cli webcam "$([ $cam0 -eq 1 ] && echo on || echo off)" && ok "webcam $cam0" || bad "webcam: $out"
case $fan0 in
    13) cli fan auto ;;
    29) cli fan silent ;;
    77) cli fan basic ;;
    *) cli curve "$cpu0" ;;
esac && ok "fan mode $fan0" || bad "fan mode: $out"
after="keyboard=$(( $(byte 0xF3) & 3 )) charge=$(( $(byte 0xEF) & 127 ))% boost=$(( ($(byte 0x98) >> 7) & 1 )) fan_mode=$(byte 0xF4) webcam=$(( ($(byte 0x2E) >> 1) & 1 )) curve=$(curve 0x72)"
echo "after:  $after"
[ "$after" = "keyboard=$kbd0 charge=$chg0% boost=$boost0 fan_mode=$fan0 webcam=$cam0 curve=$cpu0" ] && ok "all settings as before" || bad "settings differ from before"
echo
if [ $fails -eq 0 ]; then echo "PASS"; else echo "$fails FAILED"; exit 1; fi
