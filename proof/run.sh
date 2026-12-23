set -uo pipefail
root=$PWD; out=$root/target/proof; mkdir -p "$out"
stop() { echo "PROOF STOPPED: $*"; exit 1; }
sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
scripts/linux/apt-install.sh mold xvfb xauth libvulkan1 mesa-vulkan-drivers bubblewrap libnss3 libnspr4 libatk1.0-0t64 libatk-bridge2.0-0t64 libatspi2.0-0t64 libcups2t64 libdbus-1-3 libx11-6 libx11-xcb1 libxcb1 libxcb-xinput0 libxcb-xkb1 libxcomposite1 libxcursor1 libxdamage1 libxext6 libxfixes3 libxi6 libxinerama1 libxrandr2 libxtst6 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libwayland-cursor0 libwayland-egl1 libfontconfig1 libfreetype6 gnome-keyring libgbm1 libdrm2 libexpat1 libcairo2 libpango-1.0-0 libudev1 libasound2t64 libglib2.0-0t64 libgtk-3-0t64 libsecret-1-0 xz-utils zstd curl openssl dbus-x11 x11-utils >"$out/apt.log" 2>&1 || stop "packages"
run() {
  local name=$1 package=$2 started=$SECONDS
  export HOME=$RUNNER_TEMP/home-$name XDG_RUNTIME_DIR=$RUNNER_TEMP/run-$name
  mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR"
  timeout -k 30s 9m scripts/linux/keyring-session node proof/drive.mjs "$package" "$out/$name"
  echo "== $name: exit $? in $((SECONDS - started)) s"
}
nightly=Ardia-0.2.53-nightly.7-linux-x64.tar.xz; mkdir -p "$RUNNER_TEMP/nightly"
for file in "$nightly" "$nightly.sha256"; do
  curl -fsSL --retry 3 -o "$RUNNER_TEMP/nightly/$file" "https://github.com/ardia-browser/ardia/releases/download/v0.2.53-nightly.7/$file" || stop "download of $file"
done
(cd "$RUNNER_TEMP/nightly" && sha256sum -c "$nightly.sha256") || stop "checksum of $nightly"
home=$HOME runtime=${XDG_RUNTIME_DIR-}
run rehearsal "$RUNNER_TEMP/nightly/$nightly"
export HOME=$home XDG_RUNTIME_DIR=$runtime
[ -f "$out/rehearsal/result.json" ] || { echo "REHEARSAL FAILED: it left no result"; exit 1; }
node proof/rehearse.mjs "$out/rehearsal/result.json" || exit 1
libs=$RUNNER_TEMP/libs
export CARGO_PROFILE_CI_PACKAGE_OPT_LEVEL=s
build() {
  local name=$1 started=$SECONDS lib
  lib=$(scripts/linux/build-gpui.sh app-lib --native --cpu x64 --profile ci-package --target-dir "$root/target/app") || stop "build of $name"
  mkdir -p "$libs/$name" && cp "$lib" "$libs/$name/libardia_app_host.so" || stop "library of $name"
  echo "built $name in $((SECONDS - started)) s: $(sha256sum "$libs/$name/libardia_app_host.so" | cut -c1-16)"
}
git apply proof/measure.patch || stop "measure.patch"
build old
git apply -R proof/measure.patch && git apply proof/branch.patch && git apply proof/measure-new.patch || stop "branch patches"
build plain
cmp -s "$libs/old/libardia_app_host.so" "$libs/plain/libardia_app_host.so" && stop "both builds are the same"
git apply -R proof/measure-new.patch && git apply -R proof/branch.patch || stop "back to main"
engine=$(packages/ardiacore/scripts/fetch-engine.sh --arch linux-x86_64 --nearest --deepen) || stop "engine"
UBO_VENDOR_DIR=$RUNNER_TEMP/ubo-out UBO_LOCKED=1 bash crates/ardia-app/resources/ubo.sh || stop "content blocker"
blocker=$RUNNER_TEMP/ubo-out/ubo/ext
node scripts/ubo/seed.mjs --if-unseeded --chrome "$engine/chrome" --blocker "$blocker" || stop "content blocker seed"
mkdir -p "$RUNNER_TEMP/bins"
tar -I 'zstd -d -T0' -xf "$AGENT_DOWNLOADS"/*/linux-ci-bins-x64/linux-bins.tar.zst -C "$RUNNER_TEMP/bins" || stop "downloaded tools"
chmod +x "$RUNNER_TEMP/bins/ardia-update-verify"
version=0.2.53
for name in old plain; do
  python3 scripts/linux/package.py --cpu x64 --out "$engine" --app-lib "$libs/$name/libardia_app_host.so" --content-blocker "$blocker" --version $version --update-verify "$RUNNER_TEMP/bins/ardia-update-verify" --destination "$RUNNER_TEMP/$name/Ardia-$version-linux-x64.tar.xz" --fast --allow-host-glibc || stop "package of $name"
done
for name in old-1 plain-1 plain-2 old-2 old-3 plain-3 plain-4 old-4 old-5 plain-5; do
  run "$name" "$RUNNER_TEMP/${name%-*}/Ardia-$version-linux-x64.tar.xz"
  [ -f "$out/$name/result.json" ] || stop "$name left no result"
done
results() { printf "$out/$1-%s/result.json\n" 1 2 3 4 5 | paste -sd, -; }
node proof/timing.mjs "$(results old)" "$(results plain)"; code=$?
echo "PROOF VERDICT: exit $code (0 pass, 1 fail, 2 can't tell)"
exit $code
