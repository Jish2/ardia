#!/usr/bin/env bash
set -uo pipefail
export GPUI_CHECKS_HERE=1
bad=0
logs=$(mktemp -d)
fail() { echo "UNEXPECTED: $*"; bad=1; }
crates=(-p ardia-sync -p ardia-state -p ardia-ui -p ardia-app)
errors() { grep -E "^(warning|error)" -A12 "$1" | cut -c1-240 | head -200; }

echo "== 1. clippy for Windows"
scripts/gpui-checks.sh --crates ardia-sync,ardia-state,ardia-ui,ardia-app,ardia-app-host clippy > "$logs/clippy" 2>&1 || { errors "$logs/clippy"; fail "clippy"; }

echo "== 2. build for Windows"
{ cargo test --locked "${crates[@]}" --no-run && cargo test --locked -p ardia-app-host --no-run; } > "$logs/build" 2>&1 || { errors "$logs/build"; echo "UNEXPECTED: it doesn't build, so the rest is skipped"; exit 1; }

run() {
  local name=$1 least=$2; shift 2
  cargo test --locked "${crates[@]}" --no-fail-fast "$@" > "$logs/$name" 2>&1 || fail "$name"
  grep -E "^test .*\.\.\. " "$logs/$name"
  grep -E "panicked at" -A7 "$logs/$name" | cut -c1-300 | head -80
  local passed; passed=$(grep -cE "^test .*\.\.\. ok" "$logs/$name")
  echo "$name: $passed passed, $(grep -cE '^test .*\.\.\. FAILED' "$logs/$name") failed"
  [ "$passed" -ge "$least" ] || fail "$name: expected at least $least passing tests"
}
echo "== 3. the new tests on Windows"
run lib 24 --lib -- turning_sync_off_keeps deleting_without_the_key stopping_without_deleting unfinished_loads own_try::tests ui_bridge::paused::tests syncing_now_ends_a_pause shared_folders::guard_tests lost_session a_pause_after_crashes the_messages_name_sync_now a_refused_delete_leads locked_keyring
run integration 22 --test integration -- sync_pause::

must_fail() {
  local test=$1 reason=$2 target=${3:---test integration}
  if cargo test --locked "${crates[@]}" $target -- "$test" > "$logs/broken" 2>&1; then
    fail "$test still passes"
  elif grep -qF -- "$reason" "$logs/broken"; then
    echo "ok, fails as expected: $reason"
  else
    errors "$logs/broken"; grep "panicked at" -A7 "$logs/broken" | head -40; fail "$test fails for another reason"
  fi
}
echo "== 4. without the deletion, its test fails on Windows"
[ "$(grep -c 'filter(|_| \*delete_data)' crates/ardia-sync/src/choices.rs)" = 2 ] || fail "the deletion can't be taken out"
cp crates/ardia-sync/src/choices.rs "$logs/choices.rs"
sed -i 's/filter(|_| \*delete_data)/filter(|_| false)/' crates/ardia-sync/src/choices.rs
must_fail deleting_the_data_while_paused "the shared data is still there"
cp "$logs/choices.rs" crates/ardia-sync/src/choices.rs; touch crates/ardia-sync/src/choices.rs

echo "== 5. without the key check, its test fails on Windows"
sed -i 's/if delete_data && self.enabled()/if false \&\& self.enabled()/' crates/ardia-sync/src/choices.rs
grep -q "if false && self.enabled()" crates/ardia-sync/src/choices.rs || fail "the key check can't be taken out"
must_fail deleting_without_the_key "left: Ok(())" --lib
must_fail deleting_the_data_behind_a_locked_keyring "engine.stop_checked(true).is_err()" --lib
cp "$logs/choices.rs" crates/ardia-sync/src/choices.rs; touch crates/ardia-sync/src/choices.rs

echo "== 6. without clearing the count when sync is turned off, its test fails on Windows"
paused=crates/ardia-app/src/sync_engine/ui_bridge/paused.rs
cp "$paused" "$logs/paused.rs"
sed -i 's/SyncState::Updated | SyncState::Off)/SyncState::Updated)/' "$paused"
cmp -s "$paused" "$logs/paused.rs" && fail "clearing the count can't be taken out"
must_fail stop_syncing_without_the_key_ends "sync is off, but the next start would be paused"
cp "$logs/paused.rs" "$paused"; touch "$paused"

echo "== 7. without the pause, the main test fails on Windows"
sed -i 's/^const PAUSES_AT: u64 = 2;/const PAUSES_AT: u64 = 99;/' crates/ardia-app/src/sync_engine/unfinished_loads.rs
grep -q "PAUSES_AT: u64 = 99;" crates/ardia-app/src/sync_engine/unfinished_loads.rs || fail "the pause can't be taken out"
must_fail a_start_after_two_that_crashed_with_sync_loaded "the start after two crashed ones loaded sync"
echo "took $((SECONDS / 60)) min"
[ "$bad" = 0 ] && echo "ALL AS EXPECTED"
exit "$bad"
