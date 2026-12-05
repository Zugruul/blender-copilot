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

if [ -x "${DEST}/${NAME}/blender" ]; then
  echo "Blender ${VERSION} is already in ${DEST}/${NAME}"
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
