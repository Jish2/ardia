#!/usr/bin/env bash
set -uo pipefail
v=${1:?the nightly to compare with} run=${2:?the run on main whose build is used}
here=x11-check out=target/x11-check/windows work=$(mktemp -d "$RUNNER_TEMP/windows.XXXXXX")
mkdir -p "$out"
finish() { echo "VERDICT window switch | $1 | $SECONDS s"; exit 0; }
get() (
  set -euo pipefail
  mkdir -p "$work/$1" && cd "$work/$1"
  curl -fsSL --retry 3 --connect-timeout 10 --max-time 600 -o "$3" "https://github.com/ardia-browser/ardia/releases/download/$2/$3"
  curl -fsSL --retry 3 --connect-timeout 10 --max-time 60 -o "$3.sha256" "https://github.com/ardia-browser/ardia/releases/download/$2/$3.sha256"
  sha256sum -c "$3.sha256"
)
echo "source here: $(cat "$here/base" 2>/dev/null)"
key=$(engine/engine-key.sh --platform linux)
get app "v$v" "Ardia-$v-linux-x64.tar.xz" & a=$!
[ -z "${STABLE:-}" ] || { get stable-file "v$STABLE" "Ardia-$STABLE-linux-x64.tar.xz" & c=$!; }
get engine "engine-${key:0:12}" "ArdiaCore-${key:0:12}-linux-x64.tar.xz" & b=$!
scripts/linux/apt-install.sh xvfb xfwm4 openbox xdotool wmctrl x11-utils python3-xlib python3-gi gir1.2-gtk-3.0 dbus gnome-keyring libxtst6 >"$out/packages.log" 2>&1 || finish "NOT RUN, packages: $(tail -1 "$out/packages.log" | cut -c1-200)"
scripts/linux/apt-install.sh tint2 >"$out/packages-taskbar.log" 2>&1 || echo "taskbar: NOT RUN, packages"
wait $a || finish "NOT RUN, the download of $v"
wait $b || finish "NOT RUN, the download of the engine"
sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0
stable=
if [ -n "${STABLE:-}" ]; then if wait $c && mkdir -p "$work/stable" && tar -xJf "$work/stable-file/"*.tar.xz -C "$work/stable"; then stable=stable; else echo "stable $STABLE: NOT RUN, the download"; fi; fi
core=$work/core/ardiacore-linux-x64
python3 -I scripts/linux/runtime_files.py unpack --archive "$work/engine/"*.tar.xz --into "$work/core" --key "$key" >/dev/null || finish "NOT RUN, unpacking the engine"
mkdir -p "$work/nightly" && tar -xJf "$work/app/"*.tar.xz -C "$work/nightly" || finish "NOT RUN, unpacking $v"
assemble() {
  local runtime=$work/$1/ardia/lib/ardia name
  mkdir -p "$work/$1" && tar -xJf "$work/app/"*.tar.xz -C "$work/$1" || return 1
  cp "$runtime/chrome" "$work/shim-$1"
  (set -euo pipefail; python3 -I scripts/linux/runtime_files.py list "${core:?}" | while read -r name; do rm -rf "${runtime:?}/${name:?}"; done) || return 1
  python3 -I scripts/linux/runtime_files.py copy "$core" "$runtime" && mv -f "$runtime/chrome" "$runtime/ardia" || return 1
  if [ -f "$runtime/chrome_sandbox" ]; then mv -f "$runtime/chrome_sandbox" "$runtime/chrome-sandbox"; fi
  cp "$work/shim-$1" "$runtime/chrome" && chmod 755 "$runtime/chrome" && cp --remove-destination "$2" "$runtime/libardia_app.so" || return 1
  echo "$1 is ready at $SECONDS s: $(sha256sum <"$runtime/libardia_app.so" | cut -c1-16)"
}
mkdir -p "$work/bins" && tar -C "$work/bins" -xf "$AGENT_DOWNLOADS/$run/linux-ci-bins-x64/linux-bins.tar.zst" libardia_app_host.so || finish "NOT RUN, the build of main from run $run"
assemble main "$work/bins/libardia_app_host.so" || finish "NOT RUN, putting main together"
check() { local from=$1 traced=0; if [ "$1" = traced ]; then from=main traced=1; fi; TRACED=$traced DRY_SIDE="$from" timeout -k 10 "$2" node "$here/windows.mjs" "$1" "$work/$from/ardia" "$out/$3" 2>&1; }

loss() { local from=$1 traced=0; case $1 in *-recorded) from=${1%-recorded} traced=1 ;; esac; TRACED=$traced timeout -k 10 "$4" node "$here/loss.mjs" "$1" "$work/$from/ardia" "$out/$3" "$2" 2>&1; }
if [ "${PART:-switches}" = loss ]; then
  echo "== tryout of the letters on main"
  ROUNDS=1 STARTS=1 CHECK_SECONDS=150 loss main xfwm4 tryout-loss 200 >"$out/tryout-loss.txt"
  cut -c1-500 "$out/tryout-loss.txt"
  [ "$(grep -c '^CHECK' "$out/tryout-loss.txt")" -ge 5 ] && [ "$(grep -c '^CHECK.*NOT RUN' "$out/tryout-loss.txt")" -le 1 ] || finish "NOT RUN, the tryout: $(grep -m1 -oE 'NOT RUN.*' "$out/tryout-loss.txt" | cut -c1-300)"
else
echo "== tryout"
pids=()
for side in nightly traced; do
  ROUNDS=2 SETUPS=1 MANAGERS=xfwm4 CHECK_SECONDS=120 check $side 150 "tryout-$side" >"$out/tryout-$side.txt" & pids+=($!)
done
for p in "${pids[@]}"; do wait "$p" || true; done
cat "$out"/tryout-*.txt | cut -c1-600
for side in nightly traced; do grep -q "^VERDICT $side | complete" "$out/tryout-$side.txt" || finish "NOT RUN, the tryout of $side: $(grep -m1 -oE 'NOT RUN.*' "$out/tryout-$side.txt" | cut -c1-240)"; done
fi

sides=(nightly main)
variant() {
  local name=$1 f rc=0
  echo "== $name, building at $SECONDS s"
  (cd "$here/$name" && find . -type f) >"$work/$name.files"
  while read -r f; do mkdir -p "$(dirname "$f")"; cp "$here/$name/$f" "$f"; done <"$work/$name.files"
  git status --short -- crates third_party | cut -c1-120
  if CARGO_INCREMENTAL=0 FAST_CI=1 scripts/linux/build-gpui.sh app-lib --cpu x64 --profile ci-package >"$work/$name.out" 2>"$work/$name.err" && assemble "$name" "$(tail -1 "$work/$name.out")"; then
    cmp -s "$work/main/ardia/lib/ardia/libardia_app.so" "$work/$name/ardia/lib/ardia/libardia_app.so" && echo "WARNING, $name is the same as main" || sides+=("$name")
  else
    echo "$name: NOT RUN, the build failed"; grep -E "^error" -A8 "$work/$name.err" | head -40
  fi
  while read -r f; do git checkout -q HEAD -- "$f" 2>/dev/null || mv "$f" "$work/$name.$(basename "$f").new"; done <"$work/$name.files"
  [ -z "$(git status --short -- crates third_party)" ] || echo "WARNING, the source isn't back to main after $name"
}
[ -n "${NO_BUILD:-}" ] || for name in ${VARIANTS:-with14628 without13302}; do variant "$name"; done
if [ "${PART:-switches}" = loss ]; then
  waves=${WAVES:-versions builds pr}
  case " $waves " in *" pr "*) case " ${sides[*]} " in *" with14628 "*) ;; *) finish "NOT RUN, no build with #14628" ;; esac ;; esac
  echo "== letters, at $SECONDS s"
  wave() {
    local lane side wm checks from
    pids=()
    for lane in "$@"; do
      IFS=: read -r side wm checks <<<"$lane"
      from=${side%-recorded}
      case " ${sides[*]} $stable " in *" $from "*) ;; *) echo "$side on $wm: NOT RUN, no such build"; continue ;; esac
      ONLY=$checks CHECK_SECONDS=${LANE_SECONDS:-480} loss "$side" "$wm" letters $((${LANE_SECONDS:-480} + 60)) >"$out/letters-$side-$wm.txt" & pids+=($!)
      shown+=("$side-$wm"); sleep 2
    done
    for p in "${pids[@]}"; do wait "$p" || true; done
  }
  shown=()
  row=first,second,dialog
  case " $waves " in *" versions "*) wave "stable:xfwm4:$row" "nightly:xfwm4:$row" "main:xfwm4:$row" "nightly-recorded:xfwm4:$row" "main-recorded:xfwm4:$row" ;; esac
  case " $waves " in *" builds "*) wave "without13302:xfwm4:$row" "main:xfwm4:$row" ;; esac
  echo "== Save dialogs one after another, done at $SECONDS s"
  for one in ${shown[@]+"${shown[@]}"}; do cut -c1-1100 "$out/letters-$one.txt"; done
  shown=()
  mkdir -p "$out/wave-1" && mv "$out"/letters-*.txt "$out/wave-1/"
  row=start,waiting,waitingLetter
  case " $waves " in *" pr "*) wave "main:xfwm4:$row" "with14628:xfwm4:$row" "main:openbox:$row" "with14628:openbox:$row" ;; esac
  for one in ${shown[@]+"${shown[@]}"}; do echo "== $one"; cut -c1-500 "$out/letters-$one.txt"; done
  [ -n "${ONLY:-}" ] || case " ${sides[*]} " in *" without13302 "*)
    echo "== window switches, main beside main without #13302, at $SECONDS s"
    pids=()
    for side in main without13302; do MANAGERS=xfwm4 SETUPS=2 CHECK_SECONDS=420 check "$side" 480 full >"$out/switches-$side.txt" & pids+=($!); done
    for p in "${pids[@]}"; do wait "$p" || true; done
    cat "$out"/switches-*.txt | cut -c1-700 ;;
  esac
  finish "$(grep -h '^VERDICT' "$out"/wave-1/letters-*.txt "$out"/letters-*.txt "$out"/switches-*.txt 2>/dev/null | cut -c9- | cut -c1-200 | tr '\n' ';')"
fi
sides+=(traced)
echo "== all switches, at $SECONDS s: ${sides[*]}"
pids=()
for side in "${sides[@]}"; do CHECK_SECONDS=800 check "$side" 900 full >"$out/$side.txt" & pids+=($!); sleep 2; done
for p in "${pids[@]}"; do wait "$p" || true; done
for side in "${sides[@]}"; do echo "== $side"; cut -c1-900 "$out/$side.txt"; done
finish "$(for side in "${sides[@]}"; do grep -m1 "^VERDICT $side" "$out/$side.txt" | cut -c9- | tr '\n' ';'; done)"
