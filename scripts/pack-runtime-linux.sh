#!/usr/bin/env bash
# Pack a self-contained Linux QEMU runtime into <bundle>/runtime/qemu.
# Uses the same deb-extraction technique the Engine02 image builder verified
# locally: download the dependency closure and extract into a private prefix,
# so end users never install anything.
set -euo pipefail

BUNDLE="${1:?usage: pack-runtime-linux.sh <bundle-dir>}"
RT="$BUNDLE/runtime/qemu"
mkdir -p "$RT" "$BUNDLE/image" "$BUNDLE/tools" "$RT/.debs"

echo "[pack-runtime-linux] downloading qemu deb closure"
cd "$RT/.debs"
PKGS="qemu-system-x86 qemu-system-common qemu-system-data qemu-utils seabios ipxe-qemu"
PKGS="$PKGS libaio1t64 libcapstone5 libfdt1 libfuse3-4 libibverbs1 libpmem1"
PKGS="$PKGS librdmacm1t64 libslirp0 liburing2 libvdeplug2t64 libdaxctl1"
PKGS="$PKGS libndctl6 libnl-3-200 libnl-route-3-200 libkmod2"
for p in $PKGS; do
  apt-get download "$p" 2>/dev/null || echo "  skip $p (not available)"
done
for f in *.deb; do
  [ -e "$f" ] || continue
  dpkg-deb -x "$f" "$RT/"
done
rm -rf "$RT/.debs"

echo "[pack-runtime-linux] verifying bundled binaries"
"$RT/usr/bin/qemu-system-x86_64" --version
"$RT/usr/bin/qemu-img" --version
echo "[pack-runtime-linux] OK: $RT"
