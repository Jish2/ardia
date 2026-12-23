#!/usr/bin/env bash
set -uo pipefail
export GPUI_CHECKS_HERE=1
bad=0
fail() { echo "UNEXPECTED: $*"; bad=1; }
logs=$(mktemp -d)
crates=(-p ardia-sync -p ardia-state -p ardia-ui -p ardia-app)
errors() { grep -E "^(warning|error)" -A12 "$1" | cut -c1-240 | head -160; }

echo "== 1. format, repository checks, clippy"
cargo fmt "${crates[@]}" -- --check > "$logs/fmt" 2>&1 || { head -40 "$logs/fmt"; fail "format"; }
for check in "node scripts/ci/kani.mjs check" "node --test scripts/gpui-invariants.test.mjs" "node scripts/lint-render-reach.mjs" "node apps/browser/src/conventions.test.mjs" "node apps/browser/src/boundaries.test.mjs" "node scripts/parity-check.mjs" "scripts/lint-patterns.sh"; do
  if $check > "$logs/node" 2>&1; then echo "ok: $check"; else echo "FAILED: $check"; grep -E "^✖|^error|Cannot find|exceeds|AssertionError" -A8 "$logs/node" | head -30; fi
done
scripts/gpui-checks.sh --crates ardia-sync,ardia-state,ardia-ui,ardia-app,ardia-app-host clippy > "$logs/clippy" 2>&1 || { errors "$logs/clippy"; fail "clippy"; }
echo "after $((SECONDS / 60)) min"

echo "== 2. build"
cargo test --locked "${crates[@]}" --no-run > "$logs/build" 2>&1 || { errors "$logs/build"; echo "UNEXPECTED: it doesn't build, so the rest is skipped"; exit 1; }
echo "after $((SECONDS / 60)) min"

echo "== 3. all tests of the four crates"
targets=()
while read -r name; do targets+=(--test "$name"); done < <(cargo metadata --locked --no-deps --format-version 1 | python3 -c '
import json, sys
wanted = {"ardia-sync", "ardia-state", "ardia-ui", "ardia-app"}
names = {t["name"] for p in json.load(sys.stdin)["packages"] if p["name"] in wanted
         for t in p["targets"] if "test" in t["kind"] and not t.get("required-features")}
print("\n".join(sorted(names - {"shots"})))')
echo "targets: --lib, race_lab alone, --bins ${targets[*]}"
one=0
{
  cargo test --locked "${crates[@]}" --no-fail-fast --lib -- --skip race_lab:: || one=1
  cargo test --locked "${crates[@]}" --no-fail-fast --lib -- race_lab:: || one=1
  cargo test --locked "${crates[@]}" --no-fail-fast --bins "${targets[@]}" || one=1
} > "$logs/tests" 2>&1
[ "$one" = 0 ] || fail "tests"
grep -E "^test result|^test .*FAILED" "$logs/tests" | sort | uniq -c | head -60
grep -E "panicked at" -A7 "$logs/tests" | cut -c1-300 | head -120
awk '/^test result/{p+=$4; f+=$6; i+=$8} END{print "TOTAL passed " p ", failed " f ", ignored " i}' "$logs/tests"
expect() {
  local least=$1 name=$2 passed
  passed=$(grep -cE "^test .*$name.*\.\.\. ok" "$logs/tests")
  echo "$name: $passed passed"
  [ "$passed" -ge "$least" ] || fail "$name: expected at least $least"
}
expect 27 sync_pause::
expect 4 shared_folders::guard_tests
expect 1 lost_session
expect 3 unfinished_loads
expect 5 own_try::tests
expect 3 ui_bridge::paused::tests
expect 1 syncing_now_ends_a_pause
expect 1 two_minutes_alive
expect 1 a_pause_after_crashes
expect 1 the_messages_name_sync_now
expect 1 a_refused_delete_leads
expect 1 deleting_without_the_key_changes_nothing_until_the_phrase
expect 1 stopping_without_deleting
expect 1 turning_sync_off_keeps
expect 1 removing_sync_waits_for_a_locked_keyring
expect 1 deleting_the_data_behind_a_locked_keyring
expect 1 a_locked_keyring_prompts_once
echo "after $((SECONDS / 60)) min"

echo "== 4. the reference images"
ARDIA_GOLDENS=check ARDIA_GOLDENS_OUT="$logs/goldens" FONTCONFIG_FILE="$PWD/third_party/gpui/gpui_linux/src/linux/test-fonts.conf" \
  cargo test --locked "${crates[@]}" --test shots > "$logs/shots" 2>&1 || { tail -40 "$logs/shots" | cut -c1-300; fail "reference images"; }
tail -4 "$logs/shots" | cut -c1-300
echo "took $((SECONDS / 60)) min $((SECONDS % 60)) s"
[ "$bad" = 0 ] && echo "ALL AS EXPECTED"
exit "$bad"
