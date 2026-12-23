#!/usr/bin/env bash
set -euo pipefail
[ -n "${GITHUB_ACTIONS:-}" ] || { echo "CI only"; exit 64; }
tag=v0.2.53-nightly.7; version="${tag#v}"; engine=696803e62dcd
out="$PWD/target/twice"; mkdir -p "$out"; work="$(mktemp -d "$HOME/twice.XXXXXX")"
curl -fsSL --retry 3 -o "$work/app.zip" "https://github.com/ardia-browser/ardia/releases/download/$tag/Ardia-$version.zip" & a=$!
curl -fsSL --retry 3 -o "$work/sym.archive" "https://github.com/ardia-browser/ardia/releases/download/engine-$engine/ArdiaCore-$engine-symbols.tar.xz" & b=$!
wait $a; wait $b
ditto -xk "$work/app.zip" "$work"; app="$work/Ardia.app"
mkdir -p "$work/sym"; tar -xf "$work/sym.archive" -C "$work/sym"; find "$work/sym" -maxdepth 4 | head -20
cat > "$work/debug.entitlements" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>com.apple.security.get-task-allow</key><true/><key>com.apple.security.cs.disable-library-validation</key><true/><key>com.apple.security.cs.allow-jit</key><true/><key>com.apple.security.cs.allow-unsigned-executable-memory</key><true/></dict></plist>
P
rm -f "$app/Contents/embedded.provisionprofile"
codesign --force --deep --sign - --entitlements "$work/debug.entitlements" "$app" 2>&1 | tail -2
exe="$app/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")"
fw="$(find "$app/Contents/Frameworks/Chromium Framework.framework/Versions" -type f -name 'Chromium Framework' | head -1)"
dwarfdump --uuid "$fw" | head -2; dwarfdump --uuid "$work/sym/Chromium Framework.dSYM"
mkdir -p "$work/data"
printf '{"version":1,"completedAt":1}' > "$work/data/onboarding.json"
dsym="$(find "$work/sym" -type d -name 'Chromium Framework*.dSYM' | head -1)"
cp -R "$dsym" "$(dirname "$fw")/"; ls "$(dirname "$fw")" | head
export ARDIA_BACKGROUND=1 ARDIA_DATA_DIR="$work/data" ARDIA_DISABLE_UPDATE_PREWARM=1
( sleep 170; pkill -KILL -f "$app/Contents/MacOS" ) & killer=$!
lldb --batch -o "target create '$exe'" -o "process handle SIGPIPE SIGUSR1 SIGUSR2 SIGTERM -n false -s false -p true" -o "command script import '$PWD/trace_storage.py'" -o "run" > "$out/lldb.txt" 2>&1 || echo "lldb ended with $?"
kill "$killer" 2>/dev/null || true
grep -c '####' "$out/lldb.txt" || true
grep -E "^#|stop reason|Traceback|Error:" "$out/lldb.txt" | head -60 || true
