#!/usr/bin/env bash
# Builds the release core, packages the addon zip and runs the real-Blender smoke
# test (scripts/smoke_blender.py) in the portable Blender from scripts/fetch_blender.sh.
# Blender gets a temporary user folder, so your real Blender config is never touched.
# Exit code: 0 all checks pass or no Blender (skipped), 1 a check failed.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${ROOT}"

BLENDER="${BLENDER:-$(find "${ROOT}/.blender" -mindepth 2 -maxdepth 2 -name blender -type f -perm -u+x 2>/dev/null | sort -V | tail -n 1 || true)}"
if [ -z "${BLENDER}" ] || [ ! -x "${BLENDER}" ]; then
  echo "SKIP smoke test: no Blender in .blender/. Run scripts/fetch_blender.sh first."
  exit 0
fi
echo "Blender: ${BLENDER}"

cargo build --release -p copilot-cli
ZIP="$(python3 scripts/package_addon.py)"
CORE="${ROOT}/target/release/copilot-cli"

LIBS="${ROOT}/.blender/deps/root/usr/lib/x86_64-linux-gnu"
if [ -d "${LIBS}" ]; then
  export LD_LIBRARY_PATH="${LIBS}${LD_LIBRARY_PATH:+:${LD_LIBRARY_PATH}}"
fi

TMP_HOME="$(mktemp -d)"
trap 'rm -rf "${TMP_HOME:?}"' EXIT
export BLENDER_USER_RESOURCES="${TMP_HOME}"
export BLENDER_USER_CONFIG="${TMP_HOME}/config"
export BLENDER_USER_SCRIPTS="${TMP_HOME}/scripts"
export BLENDER_USER_EXTENSIONS="${TMP_HOME}/extensions"

"${BLENDER}" --background --factory-startup --python-exit-code 1 \
  --python "${ROOT}/scripts/smoke_blender.py" -- --zip "${ZIP}" --core "${CORE}"
