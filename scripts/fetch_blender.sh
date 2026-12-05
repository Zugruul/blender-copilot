#!/usr/bin/env bash
# Downloads the official portable Blender for Linux x64 into .blender/ (gitignored),
# checks its SHA256 against the official .sha256 file, and extracts it there.
# No system install, no sudo. Usage: scripts/fetch_blender.sh [version], default 4.5.17 (LTS).
set -euo pipefail

VERSION="${1:-4.5.17}"
SERIES="${VERSION%.*}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="${ROOT:?}/.blender"
NAME="blender-${VERSION}-linux-x64"
TARBALL="${NAME}.tar.xz"
BASE="https://download.blender.org/release/Blender${SERIES}"

DEPS="${DEST}/deps"

# Blender needs libSM and libICE (X11 session libraries), which a minimal
# Ubuntu or WSL does not have. Without root, take them from the system's apt
# sources into .blender/deps/root; scripts/smoke.sh puts them on LD_LIBRARY_PATH.
fetch_x11_libs() {
  # Read the whole list into a variable: "ldconfig -p | grep -q" gets SIGPIPE
  # under pipefail on a long list. ldconfig is in /sbin, often not on a user PATH.
  local libs
  libs="$( { ldconfig -p || /sbin/ldconfig -p; } 2>/dev/null || true)"
  case "${libs}" in
    *libSM.so.6*) return 0 ;;
  esac
  if [ -e "${DEPS}/root/usr/lib/x86_64-linux-gnu/libSM.so.6" ]; then
    return 0
  fi
  if ! command -v apt-get >/dev/null || ! command -v dpkg-deb >/dev/null; then
    echo "Install libSM and libICE (for example: libsm6 libice6) with your package manager." >&2
    return 0
  fi
  mkdir -p "${DEPS}"
  (cd "${DEPS}" && apt-get download libsm6 libice6 && for deb in ./*.deb; do dpkg-deb -x "${deb}" root; done)
  echo "libSM and libICE are in ${DEPS}/root"
}

if [ -x "${DEST}/${NAME}/blender" ]; then
  echo "Blender ${VERSION} is already in ${DEST}/${NAME}"
  fetch_x11_libs
  exit 0
fi

mkdir -p "${DEST}"
cd "${DEST}"
curl -fL --retry 3 -o "${TARBALL}.part" "${BASE}/${TARBALL}"
mv "${TARBALL}.part" "${TARBALL}"
curl -fsSL --retry 3 -o "blender-${VERSION}.sha256" "${BASE}/blender-${VERSION}.sha256"

EXPECTED="$(awk -v f="${TARBALL}" '$2 == f || $2 == "*" f {print $1}' "blender-${VERSION}.sha256")"
if [ -z "${EXPECTED}" ]; then
  echo "FAIL: ${TARBALL} is not listed in blender-${VERSION}.sha256" >&2
  exit 1
fi
ACTUAL="$(sha256sum "${TARBALL}" | awk '{print $1}')"
if [ "${EXPECTED}" != "${ACTUAL}" ]; then
  echo "FAIL: SHA256 mismatch for ${TARBALL}: expected ${EXPECTED}, got ${ACTUAL}" >&2
  exit 1
fi
echo "SHA256 OK: ${ACTUAL}"

tar -xJf "${TARBALL}"
rm -f "${DEST:?}/${TARBALL}"
echo "Blender ${VERSION} is in ${DEST}/${NAME}"
fetch_x11_libs
