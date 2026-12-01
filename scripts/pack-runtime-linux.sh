#!/usr/bin/env bash
# Pack a self-contained Linux QEMU runtime into <bundle>/runtime/qemu.
#
# Uses `apt-get install --download-only --reinstall` to fetch the complete
# dependency closure of qemu-system-x86 + qemu-utils for THIS distro (no
# hardcoded package names - it adapts to Ubuntu 22.04/24.04/26.04), then
# extracts every .deb into a private prefix. End users install nothing.
set -euo pipefail

BUNDLE_ABS="$(mkdir -p "$1" && cd "$1" && pwd)"
RT="$BUNDLE_ABS/runtime/qemu"
DEBS="$RT/.debs"
mkdir -p "$RT" "$BUNDLE_ABS/image" "$BUNDLE_ABS/tools" "$DEBS"

echo "[pack-runtime-linux] downloading full qemu dependency closure"
sudo apt-get install --download-only --reinstall -y qemu-system-x86 qemu-utils >/dev/null
sudo cp /var/cache/apt/archives/*.deb "$DEBS"/
sudo chown -R "$(id -u):$(id -g)" "$DEBS"
ls "$DEBS" | wc -l

echo "[pack-runtime-linux] extracting into $RT"
cd "$DEBS"
for f in *.deb; do
  [ -e "$f" ] || continue
  dpkg-deb -x "$f" "$RT/"
done
cd "$BUNDLE_ABS"
rm -rf "$DEBS"

echo "[pack-runtime-linux] verifying bundled binaries"
export LD_LIBRARY_PATH="$RT/usr/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
"$RT/usr/bin/qemu-system-x86_64" --version
"$RT/usr/bin/qemu-img" --version
echo "[pack-runtime-linux] OK: $RT"
