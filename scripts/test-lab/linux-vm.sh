#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

usage="usage: linux-vm.sh <command> [args]   (runs on the Mac that hosts the Tart VM)
  up                 clone ARDIA_LAB_LINUX_IMAGE (default ghcr.io/cirruslabs/ubuntu:latest) into the VM if missing, boot it
                     headless with the Rosetta share, pin the guest's ssh host key in ARDIA_LAB_ROOT/known_hosts/<vm> (read
                     only through the Tart guest agent, never trusted off the network; a fresh clone gets a fresh pin), add
                     this Mac's lab key ARDIA_LAB_VM_KEY (default ~/.ssh/vm_ed25519, made if missing) through the same agent
                     if the guest lacks it, and turn off password logins
  provision          run linux-guest-provision.sh in the guest (X11 + Wayland + amd64 GPUI runtime + Node)
  ssh-config         add a 'Host <alias>' block (default alias linux-vm, ARDIA_LAB_VM_ALIAS) to ~/.ssh/config that
                     reaches the VM through 'tart ip', so 'ssh linux-vm' works without passwords
  ssh [cmd...]       run a command in the guest
  put SRC DST        copy a file into the guest
  get SRC DST        copy a file out of the guest
  ip                 print the guest's address
  status             print one JSON line: vm, exists, state, ip, ssh
  stop               stop the VM
  VM name: ARDIA_LAB_LINUX_VM (default ardia-linux-test)."

image="${ARDIA_LAB_LINUX_IMAGE:-ghcr.io/cirruslabs/ubuntu:latest}"
alias_name="${ARDIA_LAB_VM_ALIAS:-linux-vm}"
vm_log="$lab_root/logs/$linux_vm.run.log"
known_hosts="$lab_root/known_hosts/$linux_vm"
host_opts=(-o "HostKeyAlias=$linux_vm" -o "UserKnownHostsFile=\"$known_hosts\"" -o StrictHostKeyChecking=yes)
ssh_opts=(-i "$linux_vm_key" "${host_opts[@]}" -o LogLevel=ERROR -o ConnectTimeout=10 -o BatchMode=yes -o ServerAliveInterval=30)

pin_host_key() {
  [ -s "$known_hosts" ] && return 0
  mkdir -p "$(dirname "$known_hosts")"
  chmod 700 "$(dirname "$known_hosts")"
  with_file_lock "$known_hosts.lock" python3 -I - "$linux_vm" "$known_hosts" <<'PIN'
import os, re, subprocess, sys, time
vm, path = sys.argv[1:]
if os.path.exists(path) and os.path.getsize(path) > 0:
    sys.exit(0)
regenerate = path + ".regenerate"
deadline = time.monotonic() + 120
last_error = ""
while (remaining := deadline - time.monotonic()) > 0:
    try:
        if os.path.exists(regenerate):
            subprocess.run(["tart", "exec", vm, "sudo", "-n", "bash", "-c", "rm -f /etc/ssh/ssh_host_* && ssh-keygen -A && (systemctl restart ssh || systemctl restart sshd)"], check=True, capture_output=True, text=True, timeout=remaining)
            os.unlink(regenerate)
            continue
        result = subprocess.run(["tart", "exec", vm, "cat", "/etc/ssh/ssh_host_ed25519_key.pub"], capture_output=True, text=True, timeout=remaining)
        match = re.match(r"^ssh-ed25519 [A-Za-z0-9+/=]+", result.stdout)
        if result.returncode == 0 and match:
            fd = os.open(path + ".pending", os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            with os.fdopen(fd, "w") as output:
                output.write(f"{vm} {match[0]}\n")
            os.replace(path + ".pending", path)
            sys.exit(0)
    except subprocess.CalledProcessError as error:
        last_error = f"; regeneration failed: {error.stderr or error}"
    except subprocess.TimeoutExpired:
        break
    time.sleep(max(0, min(2, deadline - time.monotonic())))
sys.exit("the Tart guest agent never returned the ssh host key in 120 s; refusing network trust" + last_error)
PIN
}

need_tart() { command -v tart >/dev/null || die "tart isn't installed (https://github.com/cirruslabs/tart/releases)"; }
exists() { tart list --quiet 2>/dev/null | grep -x "$linux_vm" >/dev/null; }
state() { tart list --format json 2>/dev/null | python3 -I -c 'import json,sys; n=sys.argv[1]; print(next((v["State"] for v in json.load(sys.stdin) if v["Name"]==n), "missing"))' "$linux_vm"; }
guest_ip() { tart ip "$linux_vm" --wait "${1:-120}"; }
key_works() { [ -s "$known_hosts" ] && ssh "${ssh_opts[@]}" "$linux_vm_user@$1" true 2>/dev/null; }
guest() { local addr; addr="$(guest_ip)" && pin_host_key && echo "$addr"; }
gssh() { local addr; addr="$(guest)" || exit 1; ssh "${ssh_opts[@]}" "$linux_vm_user@$addr" "$@"; }

add_key='set -eu
umask 077
mkdir -p ~/.ssh
keys=~/.ssh/authorized_keys
touch "$keys"
grep -v "^[[:space:]]*#" "$keys" | grep -F -- "$1" >/dev/null && exit 0
[ -z "$(tail -c 1 "$keys")" ] || echo >>"$keys"
printf "%s ardia-test-lab-vm\n" "$1" >>"$keys"'

install_key() {
  local addr="$1" attempt public="" said=""
  [ -f "$linux_vm_key" ] || ssh-keygen -q -t ed25519 -N "" -C ardia-test-lab-vm -f "$linux_vm_key"
  for attempt in 1 2 3 4 5 6 7 8 9 10; do
    key_works "$addr" && return 0
    [ -n "$public" ] || public="$({ cat "$linux_vm_key.pub" || ssh-keygen -y -P "" -f "$linux_vm_key"; } 2>/dev/null | cut -d" " -f1,2)" || public=""
    [ -n "$public" ] || said="nothing, because this Mac can't read the public half of that key"
    [ -z "$public" ] || said="$(perl -e 'alarm shift; exec @ARGV' 30 tart exec "$linux_vm" sudo -n -H -u "$linux_vm_user" bash -c "$add_key" add-key "$public" 2>&1)" && key_works "$addr" && return 0
    note "waiting for the guest's sshd (attempt $attempt)"
    sleep 3
  done
  die "$linux_vm doesn't accept $linux_vm_key${said:+; the guest agent said: $said}"
}

keys_only() {
  local addr="$1"
  ssh "${ssh_opts[@]}" "$linux_vm_user@$addr" 'bash -s' <<'GUEST'
set -euo pipefail
sudo -n true || { echo "the guest user needs passwordless sudo to lock down ssh" >&2; exit 1; }
printf 'PasswordAuthentication no\nKbdInteractiveAuthentication no\n' | sudo tee /etc/ssh/sshd_config.d/00-ardia-lab-keys-only.conf >/dev/null
echo "$(id -un):$(openssl rand -base64 24)" | sudo chpasswd
sudo systemctl reload ssh 2>/dev/null || sudo systemctl reload sshd
settings="$(sudo sshd -T)"
grep -x 'passwordauthentication no' >/dev/null <<<"$settings"
grep -x 'kbdinteractiveauthentication no' >/dev/null <<<"$settings"
GUEST
}

cmd="${1:-}"
[ -n "$cmd" ] || { echo "$usage" >&2; exit 2; }
shift
case "$cmd" in
  -h | --help) echo "$usage" ;;
  up)
    need_tart
    lab_key_only "$linux_vm_key"
    mkdir -p "$lab_root/logs"
    if ! exists; then
      note "cloning $image into $linux_vm"
      mkdir -p "$(dirname "$known_hosts")"
      rm -f "$known_hosts"
      touch "$known_hosts.regenerate"
      tart clone "$image" "$linux_vm"
      tart set "$linux_vm" --cpu "${ARDIA_LAB_VM_CPUS:-4}" --memory "${ARDIA_LAB_VM_MEMORY_MB:-6144}" --disk-size "${ARDIA_LAB_VM_DISK_GB:-40}" --display 1600x1000
    fi
    if [ "$(state)" != running ]; then
      ask_build_gate "a Tart VM"
      note "booting $linux_vm headless with Rosetta"
      nohup tart run "$linux_vm" --no-graphics --rosetta=rosetta >"$vm_log" 2>&1 &
    fi
    addr="$(guest_ip 180)" || die "$linux_vm got no address in 180 s (log: $vm_log)"
    pin_host_key
    install_key "$addr"
    keys_only "$addr" || die "couldn't turn off password logins in $linux_vm"
    ssh "${ssh_opts[@]}" "$linux_vm_user@$addr" 'uname -srm'
    ;;
  provision)
    addr="$(guest)" || exit 1
    scp -q "${ssh_opts[@]}" "$test_lab_dir/linux-guest-provision.sh" "$linux_vm_user@$addr:/tmp/linux-guest-provision.sh"
    ssh "${ssh_opts[@]}" "$linux_vm_user@$addr" bash /tmp/linux-guest-provision.sh "$@"
    ;;
  ssh-config)
    config="$HOME/.ssh/config"
    mkdir -p "$HOME/.ssh"
    touch "$config"
    begin="# >>> ardia-test-lab $alias_name"
    end="# <<< ardia-test-lab $alias_name"
    tart_bin="$(command -v tart)"
    addr="$(guest)" || die "$linux_vm isn't running; linux-vm.sh up first, so its host key gets pinned"
    block="$(printf '%s\nHost %s\n  User %s\n  IdentityFile "%s"\n  IdentitiesOnly yes\n  HostKeyAlias %s\n  UserKnownHostsFile "%s"\n  StrictHostKeyChecking yes\n  LogLevel ERROR\n  ProxyCommand /bin/sh -c '"'"'exec nc "$("%s" ip %s --wait 60)" 22'"'"'\nHost *\n%s' \
      "$begin" "$alias_name" "$linux_vm_user" "$linux_vm_key" "$linux_vm" "$known_hosts" "$tart_bin" "$linux_vm" "$end")"
    python3 -I - "$config" "$begin" "$end" "$block" <<'PY'
import sys
path, begin, end, block = sys.argv[1:5]
text = open(path).read()
if begin in text and end in text:
    head, rest = text.split(begin, 1)
    text = head + rest.split(end, 1)[1]
text = block + "\n\n" + text.lstrip("\n")
open(path, "w").write(text)
PY
    echo "ssh $alias_name -> $linux_vm"
    ;;
  ssh) gssh "$@" ;;
  put) addr="$(guest)" || exit 1; scp -q "${ssh_opts[@]}" "${1:?put SRC DST}" "$linux_vm_user@$addr:${2:?put SRC DST}" ;;
  get) addr="$(guest)" || exit 1; scp -q "${ssh_opts[@]}" "$linux_vm_user@$addr:${1:?get SRC DST}" "${2:?get SRC DST}" ;;
  ip) guest_ip ;;
  status)
    if ! command -v tart >/dev/null; then
      printf '{"vm":"%s","tart":false,"exists":false,"state":"missing","ip":null,"ssh":false}\n' "$linux_vm"
      exit 0
    fi
    st="$(state)"
    addr=""
    reach=false
    if [ "$st" = running ]; then
      addr="$(guest_ip 5 2>/dev/null || true)"
      [ -n "$addr" ] && key_works "$addr" && reach=true
    fi
    printf '{"vm":"%s","tart":true,"exists":%s,"state":"%s","ip":%s,"ssh":%s}\n' "$linux_vm" "$([ "$st" = missing ] && echo false || echo true)" "$st" "$([ -n "$addr" ] && echo "\"$addr\"" || echo null)" "$reach"
    ;;
  stop) need_tart; [ "$(state)" != running ] || tart stop "$linux_vm" ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
