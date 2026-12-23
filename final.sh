#!/bin/bash
set -euo pipefail
say() { grep -aE "^error|^  *--> crates/|^test .*FAILED|^test result|panicked at|^  *(left|right):" | cut -c1-300 | head -60; }
stop() { grep -aE -A12 "^error" /tmp/check.txt | head -90; echo "STOPPED: $1 doesn't compile"; exit 1; }
F=crates/ardia-state/src/state.rs
cargo check --locked -p ardia-state -p ardia-sync --lib --tests > /tmp/check.txt 2>&1 || stop "the branch"
python3 timers.py
cargo check --locked -p ardia-sync --lib --tests > /tmp/check.txt 2>&1 || stop "the timed version"
git diff -- crates > /tmp/timers.patch; cp crates/ardia-sync-merge/src/spans.rs /tmp/spans.rs
git checkout -q -- crates; rm -f crates/ardia-sync-merge/src/spans.rs
echo "== START FRESH ON THE FINAL COMMIT"
for n in 1 2 3; do { cargo test --locked -p ardia-sync --lib start_fresh_tests 2>&1 || true; } | say; done
echo "== EVERY TEST OF BOTH CRATES"
{ cargo test --locked -p ardia-sync --test cleaned_tabs 2>&1 || true; } | say
{ cargo test --locked -p ardia-state -p ardia-sync --lib -- --skip away_cost 2>&1 || true; } | say
{ cargo test --locked -p ardia-state --test integration 2>&1 || true; } | say
echo "== WITHOUT START FRESH'S PART"
perl -pi -e 's/^\s*closed\.keep_away\(left_out\);\n/        drop(left_out);\n/' $F
grep -c "drop(left_out)" $F
{ cargo test --locked -p ardia-sync --lib start_fresh_tests 2>&1 || true; } | say
{ cargo test --locked -p ardia-sync --test cleaned_tabs start_fresh 2>&1 || true; } | say
git checkout -q -- $F
echo "== CLIPPY"
{ cargo clippy --locked -p ardia-state -p ardia-sync --all-targets --no-deps -- -D warnings 2>&1 || true; } | grep -aE "^error|^  *--> |Finished" | head -20
echo "== COST, RELEASE BUILD"
for n in 1 2; do { cargo test --locked --release -p ardia-sync --lib away_cost -- --nocapture 2>&1 || true; } | grep -aE "^error|COST|test result|panicked" | cut -c1-260; done
echo "== PARTS OF A ROUND, RELEASE BUILD"
git apply /tmp/timers.patch; cp /tmp/spans.rs crates/ardia-sync-merge/src/
for n in 1 2; do { cargo test --locked --release -p ardia-sync --lib round_parts -- --nocapture 2>&1 || true; } | grep -aE "^error|PART|test result|panicked" | cut -c1-200; done
echo finished
