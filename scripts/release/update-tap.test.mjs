import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { SCRATCH_GIT_CONFIG } from "../lib/scratch-git.mjs";

const root = fileURLToPath(new URL("../..", import.meta.url));
const updateTap = join(root, ".claude/skills/release/scripts/update-tap.sh");
const nightly = "0.2.51-nightly.4";
const nextNightly = "0.2.51-nightly.5";
const armSum = "da606bb6ede0dc03280dfd9d90248a98aebe06ca2332e1f4263082b97da5b6c8";
const intelSum = "58f7e87cd70f8007f16a39710444d5283288d476aa5b070867438ef9c53c11be";
const newArmSum = "1".repeat(64);
const newIntelSum = "2".repeat(64);
const gitIdentity = {
  GIT_AUTHOR_NAME: "tap test",
  GIT_AUTHOR_EMAIL: "tap-test@example.invalid",
  GIT_COMMITTER_NAME: "tap test",
  GIT_COMMITTER_EMAIL: "tap-test@example.invalid",
};

const zap = `  zap trash: [
    "~/Library/Application Support/Ardia",
    "~/Library/Application Support/com.ardia.browser",
    "~/Library/Caches/com.ardia.browser",
    "~/Library/HTTPStorages/com.ardia.browser",
    "~/Library/HTTPStorages/com.ardia.browser.binarycookies",
    "~/Library/Preferences/com.ardia.browser.plist",
    "~/Library/Saved Application State/com.ardia.browser.savedState",
  ]
end
`;

const nightlyBody = (dmg) => `  url "https://github.com/ardia-browser/ardia/releases/download/v#{version}/${dmg}"
  name "Ardia Nightly"
  desc "Web browser with Arc's sidebar and Dia's polish"
  homepage "https://ardia.dev/nightly"

  livecheck do
    url "https://github.com/ardia-browser/ardia.git"
    regex(/^v?(\\d+(?:\\.\\d+)+-nightly\\.\\d+)$/i)
  end

  auto_updates true
  conflicts_with cask: "ardia"
`;

const stableBody = (dmg) => `  url "https://github.com/ardia-browser/ardia/releases/download/v#{version}/${dmg}"
  name "Ardia"
  desc "Web browser with Arc's sidebar and Dia's polish"
  homepage "https://ardia.dev/"

  livecheck do
    url :url
    strategy :github_latest
  end

  auto_updates true
  conflicts_with cask: "ardia@nightly"
`;

const casks = {
  nightly: { token: "ardia@nightly", path: "Casks/ardia@nightly.rb", body: nightlyBody },
  stable: { token: "ardia", path: "Casks/ardia.rb", body: stableBody },
};

const armCask = (kind, version, sum) => `cask "${casks[kind].token}" do
  version "${version}"
  sha256 "${sum}"

${casks[kind].body("Ardia-#{version}.dmg")}  depends_on arch: :arm64
  depends_on macos: :sonoma

  app "Ardia.app"

${zap}`;

const dualCask = (kind, version, arm, intel) => `cask "${casks[kind].token}" do
  arch intel: "-x86_64"

  version "${version}"
  sha256 arm:   "${arm}",
         intel: "${intel}"

${casks[kind].body("Ardia-#{version}#{arch}.dmg")}  depends_on macos: :sonoma

  app "Ardia.app"

${zap}`;

const gh = `#!/usr/bin/env bash
echo "gh $*" >> "$STUB_GH_LOG"
[ "$1 $2" = "release view" ] || { echo "unexpected: gh $*" >&2; exit 2; }
[ -z "\${STUB_GH_ERROR:-}" ] || { echo "$STUB_GH_ERROR" >&2; exit 1; }
[ -n "$STUB_RELEASE" ] || { echo "release not found" >&2; exit 1; }
query=""
while [ $# -gt 0 ]; do
  case "$1" in -q | --jq) query="$2"; shift ;; esac
  shift
done
printf '%s' "$STUB_RELEASE" | jq -r "$query"
`;

const hermeticGit = (work) => ({
  ...gitIdentity,
  GIT_CONFIG_GLOBAL: SCRATCH_GIT_CONFIG,
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_CONFIG_COUNT: "1",
  GIT_CONFIG_KEY_0: `url.file://${join(work, "tap.git")}.insteadOf`,
  GIT_CONFIG_VALUE_0: "https://github.com/ardia-browser/homebrew-tap.git",
});

function git(cwd, ...args) {
  const result = spawnSync("git", args, { cwd, encoding: "utf8", env: { ...process.env, ...gitIdentity, GIT_CONFIG_GLOBAL: SCRATCH_GIT_CONFIG, GIT_CONFIG_NOSYSTEM: "1" } });
  assert.equal(result.status, 0, `git ${args.join(" ")}: ${result.stderr}`);
  return result.stdout.trim();
}

function tapWith(t, files) {
  const work = mkdtempSync(join(tmpdir(), "ac-update-tap-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const seed = join(work, "seed");
  mkdirSync(join(seed, "Casks"), { recursive: true });
  for (const [path, text] of Object.entries(files)) writeFileSync(join(seed, path), text);
  git(work, "init", "-q", "-b", "main", seed);
  git(seed, "add", "-A");
  git(seed, "commit", "-q", "-m", "seed");
  git(work, "clone", "-q", "--bare", seed, join(work, "tap.git"));
  mkdirSync(join(work, "bin"));
  writeFileSync(join(work, "bin/gh"), gh);
  chmodSync(join(work, "bin/gh"), 0o755);
  mkdirSync(join(work, "dist"));
  return work;
}

function run(work, version, { assets = [], args = [], dist = {}, arch = "arm64", script = updateTap, env = {} } = {}) {
  for (const [name, bytes] of Object.entries(dist)) writeFileSync(join(work, "dist", name), bytes);
  const result = spawnSync(script, [version, ...args], {
    encoding: "utf8",
    env: {
      ...process.env,
      ...hermeticGit(work),
      PATH: `${join(work, "bin")}:${process.env.PATH}`,
      RELEASE_DIST: join(work, "dist"),
      ARDIA_ARCH: arch,
      STUB_RELEASE: assets.length ? JSON.stringify({ assets: assets.map(([name, digest]) => ({ name, digest })) }) : "",
      STUB_GH_LOG: join(work, "gh.log"),
      ...env,
    },
  });
  return { ...result, output: result.stdout + result.stderr };
}

const caskOf = (work, path) => git(join(work, "tap.git"), "show", `main:${path}`) + "\n";
const commitsOf = (work) => Number(git(join(work, "tap.git"), "rev-list", "--count", "main"));
const assetsFor = (version, arm, intel) => [
  [`Ardia-${version}.dmg`, `sha256:${arm}`],
  ...(intel ? [[`Ardia-${version}-x86_64.dmg`, `sha256:${intel}`]] : []),
  [`Ardia-${version}.zip`, `sha256:${"9".repeat(64)}`],
];

test("a release with only the Apple Silicon DMG keeps the arm-only cask and moves its version and sha256", (t) => {
  const work = tapWith(t, { [casks.nightly.path]: armCask("nightly", nightly, armSum) });
  const result = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum) });
  assert.equal(result.status, 0, result.output);
  assert.equal(caskOf(work, casks.nightly.path), armCask("nightly", nextNightly, newArmSum));
  assert.equal(commitsOf(work), 2);
  assert.match(result.stdout, new RegExp(`PASS {2}\\S+ Casks/ardia@nightly\\.rb is ${nextNightly.replaceAll(".", "\\.")} \\(sha256 ${newArmSum}\\)`));
});

test("a release with Ardia-<version>-x86_64.dmg turns the arm-only cask into the two-architecture one", (t) => {
  const work = tapWith(t, { [casks.nightly.path]: armCask("nightly", "0.2.51-nightly.3", "3".repeat(64)) });
  const result = run(work, nightly, { assets: assetsFor(nightly, armSum, intelSum) });
  assert.equal(result.status, 0, result.output);
  const cask = caskOf(work, casks.nightly.path);
  assert.equal(cask, dualCask("nightly", nightly, armSum, intelSum));
  assert.doesNotMatch(cask, /depends_on arch:/);
  assert.match(result.stdout, /^\+ {2}arch intel: "-x86_64"$/m);
  assert.match(result.stdout, /^- {2}depends_on arch: :arm64$/m);
  assert.match(result.stdout, new RegExp(`Intel sha256 ${intelSum}\\)$`, "m"));
});

test("rerunning the same dual-architecture release changes nothing and pushes nothing", (t) => {
  const work = tapWith(t, { [casks.nightly.path]: armCask("nightly", "0.2.51-nightly.3", "3".repeat(64)) });
  const assets = assetsFor(nightly, armSum, intelSum);
  assert.equal(run(work, nightly, { assets }).status, 0);
  const once = caskOf(work, casks.nightly.path);
  assert.equal(once, dualCask("nightly", nightly, armSum, intelSum));
  const again = run(work, nightly, { assets });
  assert.equal(again.status, 0, again.output);
  assert.match(again.stdout, /PASS {2}\S+ Casks\/ardia@nightly\.rb is already 0\.2\.51-nightly\.4/);
  assert.equal(caskOf(work, casks.nightly.path), once);
  assert.equal(commitsOf(work), 2);
});

test("a newer dual-architecture release rewrites both digests in the two-architecture cask", (t) => {
  const work = tapWith(t, { [casks.nightly.path]: dualCask("nightly", nightly, armSum, intelSum) });
  const result = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum, newIntelSum) });
  assert.equal(result.status, 0, result.output);
  assert.equal(caskOf(work, casks.nightly.path), dualCask("nightly", nextNightly, newArmSum, newIntelSum));
  assert.equal(commitsOf(work), 2);
});

test("a cask hand-written with arch arm: \"\" is rewritten in the brew style form", (t) => {
  const handWritten = dualCask("nightly", nightly, armSum, intelSum).replace('  arch intel: "-x86_64"', '  arch arm: "", intel: "-x86_64"');
  const work = tapWith(t, { [casks.nightly.path]: handWritten });
  const result = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum, newIntelSum) });
  assert.equal(result.status, 0, result.output);
  assert.equal(caskOf(work, casks.nightly.path), dualCask("nightly", nextNightly, newArmSum, newIntelSum));
});

test("options after the DMG url, on its line or the next ones, survive both directions", (t) => {
  const layouts = {
    "same line": (text) => text.replace(/(\/Ardia-#\{version\}(?:#\{arch\})?\.dmg")\n/, '$1, verified: "github.com/ardia-browser/ardia/"\n'),
    "next lines": (text) => text.replace(/(\/Ardia-#\{version\}(?:#\{arch\})?\.dmg")\n/, '$1,\n      verified: "github.com/ardia-browser/ardia/"\n'),
  };
  for (const [layout, withOptions] of Object.entries(layouts)) {
    const work = tapWith(t, { [casks.nightly.path]: withOptions(armCask("nightly", nightly, armSum)) });
    const dual = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum, newIntelSum) });
    assert.equal(dual.status, 0, `${layout}: ${dual.output}`);
    assert.equal(caskOf(work, casks.nightly.path), withOptions(dualCask("nightly", nextNightly, newArmSum, newIntelSum)), layout);
    const back = run(work, "0.2.51-nightly.6", { assets: assetsFor("0.2.51-nightly.6", armSum) });
    assert.equal(back.status, 0, `${layout}: ${back.output}`);
    assert.equal(caskOf(work, casks.nightly.path), withOptions(armCask("nightly", "0.2.51-nightly.6", armSum)), layout);
  }
});

test("an arch stanza written over several lines is replaced whole, in both directions", (t) => {
  const multiline = dualCask("nightly", nightly, armSum, intelSum).replace('  arch intel: "-x86_64"\n', '  arch arm:   "",\n       intel: "-x86_64"\n');
  const toDual = tapWith(t, { [casks.nightly.path]: multiline });
  const dual = run(toDual, nextNightly, { assets: assetsFor(nextNightly, newArmSum, newIntelSum) });
  assert.equal(dual.status, 0, dual.output);
  assert.equal(caskOf(toDual, casks.nightly.path), dualCask("nightly", nextNightly, newArmSum, newIntelSum));
  const toArm = tapWith(t, { [casks.nightly.path]: multiline });
  const arm = run(toArm, nextNightly, { assets: assetsFor(nextNightly, newArmSum) });
  assert.equal(arm.status, 0, arm.output);
  assert.equal(caskOf(toArm, casks.nightly.path), armCask("nightly", nextNightly, newArmSum));
});

test("a local DMG that can't be hashed stops instead of passing on the published digest alone", (t) => {
  const original = armCask("nightly", nightly, armSum);
  const work = tapWith(t, { [casks.nightly.path]: original });
  for (const tool of ["sha256sum", "shasum"]) {
    writeFileSync(join(work, "bin", tool), "#!/usr/bin/env bash\necho \"$0: read error\" >&2\nexit 1\n");
    chmodSync(join(work, "bin", tool), 0o755);
  }
  const result = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum), dist: { [`Ardia-${nextNightly}.dmg`]: "arm" } });
  assert.notEqual(result.status, 0, result.output);
  assert.match(result.stderr, /error: couldn't hash \S+\/dist\/Ardia-0\.2\.51-nightly\.5\.dmg/);
  assert.equal(caskOf(work, casks.nightly.path), original);
});

test("a release that skipped Intel turns the two-architecture cask back into the arm-only one", (t) => {
  const work = tapWith(t, { [casks.nightly.path]: dualCask("nightly", nightly, armSum, intelSum) });
  const result = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum) });
  assert.equal(result.status, 0, result.output);
  assert.equal(caskOf(work, casks.nightly.path), armCask("nightly", nextNightly, newArmSum));
});

test("a stable release with an Intel DMG writes the two-architecture ardia cask and leaves the nightly one alone", (t) => {
  const nightlyCask = armCask("nightly", nightly, armSum);
  const work = tapWith(t, { [casks.stable.path]: armCask("stable", "0.2.50", "4".repeat(64)), [casks.nightly.path]: nightlyCask });
  const result = run(work, "0.2.51", { assets: assetsFor("0.2.51", newArmSum, newIntelSum) });
  assert.equal(result.status, 0, result.output);
  assert.equal(caskOf(work, casks.stable.path), dualCask("stable", "0.2.51", newArmSum, newIntelSum));
  assert.equal(caskOf(work, casks.nightly.path), nightlyCask);
});

test("an Intel DMG built locally but not yet published keeps the cask arm-only outside a dry run", (t) => {
  const work = tapWith(t, { [casks.nightly.path]: armCask("nightly", nightly, armSum) });
  const result = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum), dist: { [`Ardia-${nextNightly}-x86_64.dmg`]: "intel" } });
  assert.equal(result.status, 0, result.output);
  assert.match(result.stdout, /note: Ardia-0\.2\.51-nightly\.5-x86_64\.dmg isn't on v0\.2\.51-nightly\.5's release yet/);
  assert.equal(caskOf(work, casks.nightly.path), armCask("nightly", nextNightly, newArmSum));
});

test("a dry run before publishing shows the two-architecture diff from the local DMGs and pushes nothing", (t) => {
  const original = armCask("nightly", nightly, armSum);
  const work = tapWith(t, { [casks.nightly.path]: original });
  const result = run(work, nextNightly, { args: ["--dry-run"], dist: { [`Ardia-${nextNightly}.dmg`]: "arm", [`Ardia-${nextNightly}-x86_64.dmg`]: "intel" } });
  assert.equal(result.status, 0, result.output);
  assert.match(result.stdout, /^\+ {2}arch intel: "-x86_64"$/m);
  assert.match(result.stdout, /^\+ {9}intel: "[0-9a-f]{64}"$/m);
  assert.match(result.stdout, /dry run: \S+ not pushed/);
  assert.equal(caskOf(work, casks.nightly.path), original);
  assert.equal(commitsOf(work), 1);
});

test("a digest that isn't 64 hex digits stops before the tap is cloned", (t) => {
  for (const assets of [
    assetsFor(nextNightly, "not-a-digest"),
    assetsFor(nextNightly, newArmSum, "A".repeat(64)),
    assetsFor(nextNightly, newArmSum, "2".repeat(63)),
  ]) {
    const original = armCask("nightly", nightly, armSum);
    const work = tapWith(t, { [casks.nightly.path]: original });
    const result = run(work, nextNightly, { assets });
    assert.notEqual(result.status, 0, result.output);
    assert.match(result.stderr, /error: Ardia-0\.2\.51-nightly\.5(-x86_64)?\.dmg's sha256 on v0\.2\.51-nightly\.5's release isn't 64 hex digits/);
    assert.equal(caskOf(work, casks.nightly.path), original);
  }
});

test("a release without its Apple Silicon DMG or its digest, or a local DMG that isn't the published one, stops without pushing", (t) => {
  const original = armCask("nightly", nightly, armSum);
  const missing = tapWith(t, { [casks.nightly.path]: original });
  const noArm = run(missing, nextNightly, { assets: [[`Ardia-${nextNightly}-x86_64.dmg`, `sha256:${newIntelSum}`]] });
  assert.notEqual(noArm.status, 0, noArm.output);
  assert.match(noArm.stderr, /error: v0\.2\.51-nightly\.5's release has no Ardia-0\.2\.51-nightly\.5\.dmg yet: publish it first/);
  assert.equal(caskOf(missing, casks.nightly.path), original);

  const undigested = run(missing, nextNightly, { assets: [[`Ardia-${nextNightly}.dmg`, null]] });
  assert.notEqual(undigested.status, 0, undigested.output);
  assert.match(undigested.stderr, /error: GitHub lists Ardia-0\.2\.51-nightly\.5\.dmg on v0\.2\.51-nightly\.5 without a sha256 digest yet/);
  assert.equal(caskOf(missing, casks.nightly.path), original);

  const mismatched = tapWith(t, { [casks.nightly.path]: original });
  const wrongIntel = run(mismatched, nextNightly, { assets: assetsFor(nextNightly, newArmSum, newIntelSum), dist: { [`Ardia-${nextNightly}-x86_64.dmg`]: "other" } });
  assert.notEqual(wrongIntel.status, 0, wrongIntel.output);
  assert.match(wrongIntel.stderr, /error: the published Ardia-0\.2\.51-nightly\.5-x86_64\.dmg \(2{64}\) isn't \S+ \([0-9a-f]{64}\)/);
  assert.equal(caskOf(mismatched, casks.nightly.path), original);
});

test("a version older than the cask's, or a cask laid out some other way, stops without pushing", (t) => {
  const newer = dualCask("nightly", nextNightly, newArmSum, newIntelSum);
  const ahead = tapWith(t, { [casks.nightly.path]: newer });
  const older = run(ahead, nightly, { assets: assetsFor(nightly, armSum, intelSum) });
  assert.notEqual(older.status, 0, older.output);
  assert.match(older.stderr, /error: \S+ Casks\/ardia@nightly\.rb is at 0\.2\.51-nightly\.5, newer than 0\.2\.51-nightly\.4/);
  assert.equal(caskOf(ahead, casks.nightly.path), newer);

  const unknown = armCask("nightly", nightly, armSum).replace("  depends_on macos: :sonoma\n", "");
  const odd = tapWith(t, { [casks.nightly.path]: unknown.replace("  depends_on arch: :arm64\n", "") });
  const fallback = run(odd, nextNightly, { assets: assetsFor(nextNightly, newArmSum) });
  assert.notEqual(fallback.status, 0, fallback.output);
  assert.match(fallback.stderr, /error: \S+ Casks\/ardia@nightly\.rb isn't laid out as expected: depends_on arch lines \(got 0, expected 1\)/);
  assert.equal(commitsOf(odd), 1);
});

test("an Intel publish of a version older than the cask's leaves the tap alone instead of failing", (t) => {
  const newer = dualCask("nightly", nextNightly, newArmSum, newIntelSum);
  const work = tapWith(t, { [casks.nightly.path]: newer });
  const result = run(work, nightly, { assets: assetsFor(nightly, armSum, intelSum), arch: "x86_64" });
  assert.equal(result.status, 0, result.output);
  assert.match(result.stdout, /note: \S+ Casks\/ardia@nightly\.rb is at 0\.2\.51-nightly\.5, newer than 0\.2\.51-nightly\.4: an Intel publish \(ARDIA_ARCH=x86_64\) leaves it alone/);
  assert.equal(caskOf(work, casks.nightly.path), newer);
  assert.equal(commitsOf(work), 1);
});

test("with RELEASE_DIST set, leftover DMGs in the checkout's dist/ are never compared", (t) => {
  const work = tapWith(t, { [casks.nightly.path]: armCask("nightly", nightly, armSum) });
  const checkout = join(work, "checkout");
  const scripts = join(checkout, ".agents/skills/release/scripts");
  mkdirSync(scripts, { recursive: true });
  mkdirSync(join(checkout, "scripts/lib"), { recursive: true });
  copyFileSync(updateTap, join(scripts, "update-tap.sh"));
  chmodSync(join(scripts, "update-tap.sh"), 0o755);
  copyFileSync(join(root, "scripts/lib/releases.sh"), join(checkout, "scripts/lib/releases.sh"));
  git(work, "init", "-q", checkout);
  for (const [dir, name] of [[nextNightly, `Ardia-${nextNightly}.dmg`], [`${nextNightly}-x86_64`, `Ardia-${nextNightly}-x86_64.dmg`]]) {
    mkdirSync(join(checkout, "dist", dir), { recursive: true });
    writeFileSync(join(checkout, "dist", dir, name), "stale");
  }
  const leftovers = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum, newIntelSum), script: join(scripts, "update-tap.sh") });
  assert.equal(leftovers.status, 0, leftovers.output);
  assert.equal(caskOf(work, casks.nightly.path), dualCask("nightly", nextNightly, newArmSum, newIntelSum));
});

test("rerunning an arm-only release, or one that went back to arm-only, changes nothing and pushes nothing", (t) => {
  for (const start of [armCask("nightly", nightly, armSum), dualCask("nightly", nightly, armSum, intelSum)]) {
    const work = tapWith(t, { [casks.nightly.path]: start });
    const assets = assetsFor(nextNightly, newArmSum);
    assert.equal(run(work, nextNightly, { assets }).status, 0);
    const again = run(work, nextNightly, { assets });
    assert.equal(again.status, 0, again.output);
    assert.match(again.stdout, /PASS {2}\S+ Casks\/ardia@nightly\.rb is already 0\.2\.51-nightly\.5/);
    assert.equal(caskOf(work, casks.nightly.path), armCask("nightly", nextNightly, newArmSum));
    assert.equal(commitsOf(work), 2);
  }
});

test("an Intel DMG GitHub lists without a digest yet stops instead of quietly writing the arm-only cask", (t) => {
  const original = armCask("nightly", nightly, armSum);
  const work = tapWith(t, { [casks.nightly.path]: original });
  const assets = [[`Ardia-${nextNightly}.dmg`, `sha256:${newArmSum}`], [`Ardia-${nextNightly}-x86_64.dmg`, null]];
  const result = run(work, nextNightly, { assets, arch: "x86_64", dist: { [`Ardia-${nextNightly}-x86_64.dmg`]: "intel" } });
  assert.notEqual(result.status, 0, result.output);
  assert.match(result.stderr, /error: GitHub lists Ardia-0\.2\.51-nightly\.5-x86_64\.dmg on v0\.2\.51-nightly\.5 without a sha256 digest yet/);
  assert.equal(caskOf(work, casks.nightly.path), original);
});

test("an Intel publish whose DMG isn't on the release stops instead of writing the arm-only cask", (t) => {
  const original = armCask("nightly", nightly, armSum);
  const work = tapWith(t, { [casks.nightly.path]: original });
  const result = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum), arch: "x86_64" });
  assert.notEqual(result.status, 0, result.output);
  assert.match(result.stderr, /error: v0\.2\.51-nightly\.5's release has no Ardia-0\.2\.51-nightly\.5-x86_64\.dmg, which the Intel publish uploads first/);
  assert.equal(caskOf(work, casks.nightly.path), original);
});

test("a gh failure other than a missing release stops with gh's own error", (t) => {
  const original = armCask("nightly", nightly, armSum);
  const work = tapWith(t, { [casks.nightly.path]: original });
  const result = run(work, nextNightly, { assets: assetsFor(nextNightly, newArmSum), env: { STUB_GH_ERROR: "HTTP 403: API rate limit exceeded" } });
  assert.notEqual(result.status, 0, result.output);
  assert.match(result.stderr, /error: couldn't read v0\.2\.51-nightly\.5's release on ardia-browser\/ardia: HTTP 403: API rate limit exceeded/);
  assert.doesNotMatch(result.stderr, /publish it first/);
  assert.equal(caskOf(work, casks.nightly.path), original);
});
