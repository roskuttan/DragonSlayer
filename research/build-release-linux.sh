#!/bin/sh
# Builds the Linux release: dist/DragonSlayer-<version>-linux-x86_64.tar.gz
# plus a SHA-256 file. The Linux counterpart of build-release.ps1.
#
# Rust puts the full paths of the files it compiled into the binaries (in
# panic messages): ~/.cargo/..., the project folder. This build rewrites
# them to neutral names, and refuses to package if the user name, the host
# name or the project path is still inside a binary.
# Usage: research/build-release-linux.sh [v0.1.0]
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
version=${1:-v$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)}
cargo_home=${CARGO_HOME:-$HOME/.cargo}
rustup_home=${RUSTUP_HOME:-$HOME/.rustup}

# the encoded form keeps paths with spaces intact (0x1f between flags)
CARGO_ENCODED_RUSTFLAGS=$(printf '%s\037%s\037%s' \
    "--remap-path-prefix=$cargo_home=cargo" \
    "--remap-path-prefix=$rustup_home=rustup" \
    "--remap-path-prefix=$root=dragonslayer")
export CARGO_ENCODED_RUSTFLAGS
export CARGO_TARGET_DIR="$root/target/dist"
(cd "$root" && cargo build --release)
bin="$CARGO_TARGET_DIR/release"

# privacy check: nothing that identifies this PC or its owner (the user name
# only as part of a path: it may also be the project's public GitHub name)
for f in dragonslayer dragonslayer-cli dragonslayer-ec-helper; do
    for p in "$(hostname)" "$HOME" "$root" "/home/$(id -un)"; do
        [ ${#p} -ge 3 ] || continue
        if grep -aqiF -- "$p" "$bin/$f"; then
            echo "$f still contains '$p': not packaging it"
            exit 1
        fi
    done
    echo "$f : no host name or local path inside"
done

# package
name="DragonSlayer-$version-linux-x86_64"
dist="$root/dist"
stage="$dist/$name"
rm -rf "$stage"
mkdir -p "$stage"
cp "$bin/dragonslayer" "$bin/dragonslayer-cli" "$bin/dragonslayer-ec-helper" "$stage/"
cp "$root/release/linux/install.sh" "$root/release/linux/uninstall.sh" "$root/release/linux/dragonslayer.desktop" \
   "$root/release/linux/dragonslayer.png" "$root/release/linux/io.github.roskuttan.dragonslayer.policy" \
   "$root/release/linux/README.txt" "$stage/"
cp "$root/LICENSE" "$stage/LICENSE.txt"
mkdir -p "$stage/kernel"
cp "$root/kernel/dragonslayer_ec.c" "$root/kernel/Makefile" "$root/kernel/dkms.conf" "$stage/kernel/"
chmod 755 "$stage/install.sh" "$stage/uninstall.sh" "$stage/dragonslayer" "$stage/dragonslayer-cli" "$stage/dragonslayer-ec-helper"
tar -C "$dist" -czf "$dist/$name.tar.gz" "$name"
(cd "$dist" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
echo "built $dist/$name.tar.gz"
cat "$dist/$name.tar.gz.sha256"
