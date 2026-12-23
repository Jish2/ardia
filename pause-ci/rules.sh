#!/usr/bin/env bash
set -uo pipefail
bad=0
fail() { echo "UNEXPECTED: $*"; bad=1; }
here=$(cd "$(dirname "$0")" && pwd)
logs=$(mktemp -d); saved=$(mktemp -d)
crates=(-p ardia-app)
errors() { grep -E "^(warning|error)" -A12 "$1" | cut -c1-240 | head -120; }
files=(crates/ardia-app/src/sync_engine/ui_bridge.rs crates/ardia-app/src/control_ops/sync.rs crates/ardia-app/src/sync_engine/ui_bridge/own_try.rs crates/ardia-app/src/sync_engine/ui_bridge/paused.rs crates/ardia-app/src/sync_engine/unfinished_loads.rs)
for f in "${files[@]}"; do mkdir -p "$saved/$(dirname "$f")"; cp "$f" "$saved/$f"; done
take_out() {
  local f
  for f in "${files[@]}"; do cmp -s "$f" "$saved/$f" || { cp "$saved/$f" "$f"; touch "$f"; }; done
  python3 "$here/take_out.py" "$1" || { fail "set $1 can't be taken out"; exit 1; }
  cargo test --locked "${crates[@]}" --lib --test integration --no-run > "$logs/build" 2>&1 || { errors "$logs/build"; fail "set $1 doesn't build"; exit 1; }
  echo "set $1 built after $((SECONDS / 60)) min"
}
must_fail() {
  local reason=$1; shift
  if cargo test --locked "${crates[@]}" "$@" > "$logs/one" 2>&1; then
    fail "still passes: $*"
  elif grep -qF -- "$reason" "$logs/one"; then
    echo "ok, fails as expected: ${*: -1}: $reason"
  else
    errors "$logs/one"; grep "panicked at" -A7 "$logs/one" | head -40; fail "fails for another reason: $*"
  fi
}
echo "== D"
take_out D
must_fail "tried while sync was being deleted" --test integration a_deletion_that_is_still_running
must_fail "Sync Now" --lib a_pause_that_ended_or_a_quit
must_fail "timed out waiting" --test integration a_try_that_cannot_be_noted
must_fail "a round alone doesn't prove it is safe" --test integration the_third_start_gets_sync
must_fail "triedBy" --test integration a_clean_quit_during_the_try
must_fail 'tries("1.2")' --lib each_version_tries_once
echo "== E"
take_out E
must_fail "a crash now would be tried again" --test integration the_try_is_noted_before
must_fail "quitting" --lib a_pause_that_ended_or_a_quit
must_fail "exists()" --test integration a_clean_quit_after_a_round
echo "== F"
take_out F
must_fail "timed out waiting" --test integration the_third_start_gets_sync
must_fail "Resumed" --lib a_save_that_is_running
must_fail "was never tried" --lib each_version_tries_once
echo "== G"
take_out G
must_fail "store_root(data.path()).exists()" --lib a_quit_before_the_pause_is_installed
must_fail "timed out waiting" --test integration a_load_that_waits_for_its_key
must_fail "left: Some(false)" --lib a_click_before_the_pause_is_installed
must_fail "left: Counted" --lib only_the_two_minutes_of_the_try
must_fail "Sync is paused because" --lib syncing_now_ends_a_pause
echo "took $((SECONDS / 60)) min $((SECONDS % 60)) s"
[ "$bad" = 0 ] && echo "ALL AS EXPECTED"
exit "$bad"
