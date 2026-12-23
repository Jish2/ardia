#!/usr/bin/env bash
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd); bad=0; log=$(mktemp); index_tests=linux::font_index::tests desktop_tests=linux::desktop_font::tests
wgpu=third_party/gpui/gpui_wgpu/src index=third_party/gpui/gpui_linux/src/linux/font_index.rs
run() { cargo test --locked -p gpui_linux --features wayland,x11 --lib -- "$@" > "$log" 2>&1; }
show() { grep -E "^test .*(FAILED|\.\.\. ok)|panicked at|^ *(left|right): \[|^error|^test result|installed faces" "$log" | cut -c1-260 | awk 'NR <= 45'; }
wrong() { bad=$((bad + 1)); echo "NOT AS EXPECTED  $*"; }
replace() { python3 -I - "$@" <<'PY'
import sys
path, old, new = sys.argv[1:]
text = open(path, encoding="utf8").read()
if text.count(old) != 1:
    sys.exit(f"{path} has {text.count(old)} of: {old}")
open(path, "w", encoding="utf8").write(text.replace(old, new))
PY
}
passed() { grep -qE "^test $1 \.\.\. ok" "$log"; }
echo "=== all tests of font_index and desktop_font"; run "$index_tests" "$desktop_tests"; code=$?; show
if [ $code != 0 ]; then wrong "the two modules' tests"; tail -60 "$log"; fi
expected=$(grep -c '#\[test\]' "$index" third_party/gpui/gpui_linux/src/linux/desktop_font.rs | awk -F: '{ sum += $2 } END { print sum }')
grep -qE "^test result: ok\. $expected passed; 0 failed; 0 ignored" "$log" || wrong "$expected tests should have passed"
passed "$index_tests::text_is_drawn_with_the_same_fonts_and_opens_no_others" || wrong "the test that failed last time doesn't pass"
echo "=== format"
if cargo fmt -p gpui_linux -p gpui_wgpu -- --check > "$log" 2>&1; then echo "formatted"; else wrong "format"; head -40 "$log"; fi
lint() {
  echo "=== clippy: $1"; shift
  cargo clippy --locked --no-deps "$@" > "$log" 2>&1; local code=$?
  echo "exit $code"; [ $code = 0 ] || { wrong "clippy"; grep -A12 "^error" "$log" | head -60; }
  python3 -I "$here/changed-lines.py" "${BEFORE:?}" "${FIX:?}" "$log" || wrong "clippy on the changed lines"
}
lint "both crates" -p gpui_linux -p gpui_wgpu --features gpui_linux/wayland,gpui_linux/x11 --lib
lint "gpui_linux's tests" -p gpui_linux --features wayland,x11 --lib --tests
revert() {
  local name=$1 test=$2 opened=$3; shift 3
  echo "=== undone: $name"
  while [ $# -ge 3 ]; do replace "$1" "$2" "$3" || { wrong "the change no longer fits the code"; git checkout -q -- third_party; return; }; shift 3; done
  run "$index_tests::$test" --exact; local code=$?; show
  if grep -q "could not compile" "$log"; then wrong "it doesn't compile"; grep -A12 "^error" "$log" | head -40
  elif [ $code = 0 ] || ! grep -qE "^test $index_tests::$test \.\.\. FAILED" "$log"; then wrong "$test doesn't catch it"
  elif [ "$opened" = opened ] && ! grep -qE '^ *right: \["(Han", ")?Primary", "Several"\]' "$log"; then wrong "$test fails for another reason than opened fonts"
  else echo "caught by $test"; fi
  git checkout -q -- third_party
}
revert "faces aren't matched before a line is shaped" text_is_drawn_with_the_same_fonts_and_opens_no_others opened \
  $wgpu/cosmic_text_system.rs "        font_weights::match_faces_of_line(&mut self.font_system, &attrs_list);
" ""
revert "prewarming reads every font again" text_is_drawn_with_the_same_fonts_and_opens_no_others opened \
  $wgpu/cosmic_text_system.rs "font_weights::match_faces(&mut self.font_system, &primary_attributes);" "self.font_system.get_font_matches(&primary_attributes);" \
  $wgpu/cosmic_text_system.rs "font_weights::match_faces(&mut self.font_system, &fallback_attributes);" "self.font_system.get_font_matches(&fallback_attributes);"
revert "no face says it has a weight axis" the_index_matches_faces_as_their_files_would any $index "return &self.weight_axis;" "return &[];"
revert "the small font leaves out the collection header" a_weight_range_survives_the_font_that_holds_only_its_axis any $wgpu/fast/font_weights.rs "if face > 0 {" "if face == u32::MAX {"
echo "=== every installed font"; files=$(find -L /usr/share/fonts -type f \( -iname '*.ttf' -o -iname '*.otf' -o -iname '*.ttc' -o -iname '*.otc' \) | wc -l)
run "$index_tests::every_installed_font_is_matched_as_before" --exact --nocapture; code=$?; show
faces=$(grep -oE "[0-9]+ installed faces" "$log" | awk 'NR == 1 { print $1 }')
if [ $code = 0 ] && [ "${faces:-0}" -ge $((files * 95 / 100)) ] && [ "$files" -ge 2000 ]; then echo "WHOLE FONT SET  same matches for ${faces} faces from $files font files"
else wrong "the whole font set: exit $code, ${faces:-0} faces compared, $files font files installed"; tail -30 "$log"; fi
[ -z "$(git status --porcelain -- third_party)" ] || wrong "an undone change was left behind"
echo "parts not as expected: $bad"; [ "$bad" = 0 ]
