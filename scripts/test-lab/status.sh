#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

usage="usage: status.sh [--local | HOST...]
  Prints one JSON line per lab Mac: macOS version and arch, free disk, load, Rosetta 2 (for x86_64 apps), the CLI tools
  the lab needs, the ~/test-lab layout, the Tart Linux VM (linux-vm.sh status) and the Windows 11 ARM64 VM
  (win11-vm.sh status). Hosts are ssh aliases; with none it reads ARDIA_LAB_HOSTS (space-separated), else checks this Mac.
  Exits non-zero when a host can't be reached."

local_status() {
  local linux windows
  linux="$("$test_lab_dir/linux-vm.sh" status 2>/dev/null || echo null)"
  windows="$("$test_lab_dir/win11-vm.sh" status 2>/dev/null || echo null)"
  python3 -I - "$lab_root" "$linux" "$windows" <<'PY'
import json, os, platform, shutil, subprocess, sys
lab, linux, windows = sys.argv[1:4]
def out(*cmd):
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=20).stdout.strip()
    except Exception:
        return ""
def parse(text):
    try:
        return json.loads(text)
    except Exception:
        return None
disk = shutil.disk_usage(os.path.expanduser("~"))
rosetta = subprocess.run(["arch", "-x86_64", "/usr/bin/true"], capture_output=True).returncode == 0
tools = {name: shutil.which(name) is not None for name in ["ffmpeg", "jq", "node", "python3", "gh", "git", "tart", "qemu-system-aarch64", "swtpm", "shellcheck"]}
print(json.dumps({
    "host": platform.node().split(".")[0],
    "arch": platform.machine(),
    "macos": out("sw_vers", "-productVersion"),
    "disk_free_gb": round(disk.free / 1e9),
    "load": out("sysctl", "-n", "vm.loadavg").strip("{} "),
    "rosetta": rosetta,
    "can_test": {"arm64": platform.machine() == "arm64", "x86_64": rosetta or platform.machine() == "x86_64"},
    "tools": tools,
    "lab": {name: os.path.isdir(os.path.join(lab, name)) for name in ["ardia", "runs", "cache", "results", "windows"]},
    "linux_vm": parse(linux),
    "windows_vm": parse(windows),
}))
PY
}

case "${1:-}" in
  -h | --help) echo "$usage"; exit 0 ;;
  --local) local_status; exit 0 ;;
esac
hosts=("$@")
[ "${#hosts[@]}" -gt 0 ] || read -ra hosts <<<"${ARDIA_LAB_HOSTS:-}"
[ "${#hosts[@]}" -gt 0 ] || { local_status; exit 0; }
failed=0
for host in "${hosts[@]}"; do
  host="$(lab_host "$host")"
  if [ "$host" = local ]; then local_status; continue; fi
  if ! tar -C "$repo_root" -cf - scripts/test-lab scripts/lib/launchservices.sh | lab_ssh "$host" 'd="$(mktemp -d)" && tar -C "$d" -xf - && "$d/scripts/test-lab/status.sh" --local; s=$?; rm -rf "$d"; exit $s'; then
    printf '{"host":"%s","reachable":false}\n' "$host"
    failed=1
  fi
done
exit "$failed"
