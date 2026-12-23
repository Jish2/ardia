#!/usr/bin/env bash
set -uo pipefail
export GPUI_CHECKS_HERE=1
bad=0
logs=$(mktemp -d)
. scripts/lib/runtime-shaders.sh
shader_flags=()
set_shader_flags ardia-ui
ui=(-p ardia-ui ${shader_flags[@]+"${shader_flags[@]}"})
shader_flags=()
set_shader_flags ardia-app
echo "shader flags: ${shader_flags[*]-}"
fail() { echo "UNEXPECTED: $*"; bad=1; }
errors() { grep -E "^(warning|error)" -A12 "$1" | cut -c1-240 | head -160; }
all=(-p ardia-app ${shader_flags[@]+"${shader_flags[@]}"})

echo "== 1. clippy on the Mac"
scripts/gpui-checks.sh --crates ardia-sync,ardia-state,ardia-ui,ardia-app clippy > "$logs/clippy" 2>&1 || { errors "$logs/clippy"; fail "clippy"; }

echo "== 2. build on the Mac"
{ cargo test --locked -p ardia-sync --lib --no-run && cargo test --locked "${all[@]}" --lib --test integration --no-run && cargo test --locked "${ui[@]}" --lib --no-run; } > "$logs/build" 2>&1 || { errors "$logs/build"; echo "UNEXPECTED: it doesn't build"; exit 1; }
echo "after $((SECONDS / 60)) min"

run() {
  local name=$1 least=$2 passed; shift 2
  cargo test --locked --no-fail-fast "$@" > "$logs/$name" 2>&1 || fail "$name"
  grep -E "^test .*\.\.\. " "$logs/$name" | cut -c1-200 | head -60
  grep -E "panicked at" -A7 "$logs/$name" | cut -c1-300 | head -60
  passed=$(grep -cE "^test .*\.\.\. ok" "$logs/$name")
  echo "$name: $passed passed, $(grep -cE '^test .*\.\.\. FAILED' "$logs/$name") failed"
  [ "$passed" -ge "$least" ] || fail "$name: expected at least $least"
}
echo "== 3. tests"
run sync 7 -p ardia-sync --lib -- turning_sync_off_keeps deleting_without_the_key stopping_without_deleting lost_session locked_keyring
run ui 3 "${ui[@]}" --lib -- a_pause_after_crashes the_messages_name_sync_now a_refused_delete_leads
run app 16 "${all[@]}" --lib -- unfinished_loads own_try::tests ui_bridge::paused::tests syncing_now_ends_a_pause shared_folders::guard_tests
run pause 27 "${all[@]}" --test integration -- sync_pause::
echo "took $((SECONDS / 60)) min $((SECONDS % 60)) s"
[ "$bad" = 0 ] && echo "ALL AS EXPECTED"
exit "$bad"
