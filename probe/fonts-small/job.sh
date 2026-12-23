#!/usr/bin/env bash
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd); out=$PWD/target/fonts; mkdir -p "$out"; log=$(mktemp)
echo "machine $(nproc) cores, started $(date -u +%T)"
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
{ sudo apt-get update -qq && sudo -E apt-get install -y -qq --no-install-recommends fontconfig fonts-dejavu-core fonts-noto-core fonts-noto-extra fonts-noto-ui-core \
  fonts-noto-ui-extra fonts-noto-cjk fonts-noto-cjk-extra fonts-noto-color-emoji fonts-noto-mono; } > "$log" 2>&1 || { tail -40 "$log"; echo "FONT PROOF FAILED: the fonts couldn't be installed"; exit 3; }
echo "fonts installed $(date -u +%T)"
git fetch -q --no-tags --depth 1 https://github.com/ardia-browser/ardia.git "${BEFORE:?}" "${FIX:?}" || { echo "FONT PROOF FAILED: the two commits couldn't be fetched"; exit 3; }
bash "$here/prove.sh" 2>&1 | tee "$out/proof.txt"; code=${PIPESTATUS[0]}
echo "finished $(date -u +%T)"
if [ "$code" = 0 ]; then echo "FONT PROOF passed"; else echo "FONT PROOF FAILED: exit $code"; fi | tee -a "$out/proof.txt"
exit "$code"
