import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, chmodSync, existsSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import "../lib/scratch-git.mjs";

const lib = join(dirname(fileURLToPath(import.meta.url)), "engine-checks.sh");
const onMac = process.platform === "darwin";
const dir = mkdtempSync(join(tmpdir(), "engine-checks-"));
const KEY = "a".repeat(40);
const OTHER_KEY = "b".repeat(40);

function framework(name, version) {
  const resources = join(dir, name, "Versions", "C", "Resources");
  mkdirSync(resources, { recursive: true });
  spawnSync("ln", ["-sfn", "C", join(dir, name, "Versions", "Current")]);
  writeFileSync(join(resources, "Info.plist"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>${version}</string></dict></plist>`);
  return join(dir, name);
}

function portTree() {
  const tree = join(dir, "port");
  mkdirSync(join(tree, "engine", "patches", "build"), { recursive: true });
  writeFileSync(join(tree, "engine", "engine-key.sh"), `#!/usr/bin/env bash\necho ${KEY}\n`);
  chmodSync(join(tree, "engine", "engine-key.sh"), 0o755);
  writeFileSync(join(tree, "engine", "patches", "build", "env.sh"), "export CHROMIUM_VERSION=158.0.8127.88\n");
  const git = (...args) => spawnSync("git", ["-C", tree, ...args], { encoding: "utf8" });
  git("init", "-q");
  git("add", ".");
  git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "port");
  return { tree, head: git("rev-parse", "HEAD").stdout.trim() };
}

const run = (body) => spawnSync("bash", ["-c", `set -euo pipefail; . ${JSON.stringify(lib)}; ${body}`], { encoding: "utf8" });

function provenance(name, lines) {
  const path = join(dir, name);
  writeFileSync(path, `version 0.2.50-nightly.1, build 150, nightly\n${lines.join("\n")}\n`);
  return path;
}

test("a framework version that isn't a Chromium version is refused", { skip: !onMac && "needs plutil" }, () => {
  for (const version of ["999", "158.0", "158.0.8127.88; true", ""]) {
    const result = run(`chromium_version_of ${JSON.stringify(framework(`bad-${version.length}`, version))}`);
    assert.notEqual(result.status, 0, `${version}: ${result.stdout}`);
    assert.match(result.stderr, /isn't a Chromium version|can't read/);
  }
  const good = run(`chromium_version_of ${JSON.stringify(framework("good", "158.0.8127.88"))}`);
  assert.equal(good.status, 0, good.stderr);
  assert.equal(good.stdout.trim(), "158.0.8127.88");
});

test("the framework's Chromium must be the one the port checkout names, when a build runs from one", () => {
  const { tree } = portTree();
  assert.equal(run(`port_chromium_matches ${JSON.stringify(tree)} 158.0.8127.88`).status, 0);
  const other = run(`port_chromium_matches ${JSON.stringify(tree)} 159.0.1.1`);
  assert.notEqual(other.status, 0);
  assert.match(other.stderr, /names 158\.0\.8127\.88/);
});

function releaseWithPortCommit() {
  const repo = mkdtempSync(join(tmpdir(), "engine-checks-release-"));
  const git = (...args) => spawnSync("git", ["-C", repo, "-c", "user.name=t", "-c", "user.email=t@t", ...args], { encoding: "utf8" });
  const ran = join(repo, "..", `${repo.split("/").pop()}-port-code-ran`);
  mkdirSync(join(repo, "engine", "patches", "build"), { recursive: true });
  writeFileSync(join(repo, "engine", "engine-key.sh"), `#!/usr/bin/env bash\necho ${KEY}\n`);
  chmodSync(join(repo, "engine", "engine-key.sh"), 0o755);
  writeFileSync(join(repo, "engine", "patches", "build", "env.sh"), "export CHROMIUM_VERSION=157.0.1.1\n");
  git("init", "-q");
  git("add", ".");
  git("commit", "-qm", "release");
  git("checkout", "-qb", "port");
  writeFileSync(join(repo, "engine", "engine-key.sh"), `#!/usr/bin/env bash\ntouch ${JSON.stringify(ran)}\necho ${OTHER_KEY}\n`);
  writeFileSync(join(repo, "engine", "patches", "build", "env.sh"), "export CHROMIUM_VERSION=158.0.8127.88\n");
  git("commit", "-qam", "port");
  const port = git("rev-parse", "HEAD").stdout.trim();
  git("checkout", "-q", "-");
  return { repo, port, ran };
}

test("the port commit is read as data: keyed by the release checkout's own script, its code never run", () => {
  const { repo, port, ran } = releaseWithPortCommit();
  const same = run(`port_build_matches ${JSON.stringify(repo)} ${port} ${JSON.stringify(provenance("same", [`engine key ${KEY}`, `gpui port ${port}`]))} 0`);
  assert.equal(same.status, 0, same.stderr);
  assert.ok(!existsSync(ran), "the port commit's engine-key.sh ran");
  const forged = run(`port_build_matches ${JSON.stringify(repo)} ${port} ${JSON.stringify(provenance("forged", [`engine key ${OTHER_KEY}`, `gpui port ${port}`]))} 0`);
  assert.notEqual(forged.status, 0);
  assert.match(forged.stderr, /names engine key b{40}, but its port commit's engine key is a{40}/);
  const elsewhere = run(`port_build_matches ${JSON.stringify(repo)} ${port} ${JSON.stringify(provenance("elsewhere", [`engine key ${KEY}`, `gpui port ${"c".repeat(40)}`]))} 0`);
  assert.notEqual(elsewhere.status, 0);
  assert.match(elsewhere.stderr, /names port c{40}/);
  const unnamed = provenance("unnamed", [`engine key ${KEY}`]);
  assert.notEqual(run(`port_build_matches ${JSON.stringify(repo)} ${port} ${JSON.stringify(unnamed)} 0`).status, 0);
  assert.equal(run(`port_build_matches ${JSON.stringify(repo)} ${port} ${JSON.stringify(unnamed)} 1`).status, 0);
  const missing = run(`port_build_matches ${JSON.stringify(repo)} ${"d".repeat(40)} ${JSON.stringify(unnamed)} 1`);
  assert.notEqual(missing.status, 0);
  assert.match(missing.stderr, /doesn't have the port commit/);
  assert.notEqual(run(`port_build_matches ${JSON.stringify(repo)} HEAD ${JSON.stringify(unnamed)} 1`).status, 0);
  assert.ok(!existsSync(ran));
});

test("the Chromium the port commit names is read from the commit, not the checkout", () => {
  const { repo, port } = releaseWithPortCommit();
  assert.equal(run(`committed_chromium_matches ${JSON.stringify(repo)} ${port} 158.0.8127.88`).status, 0);
  const checkout = run(`committed_chromium_matches ${JSON.stringify(repo)} ${port} 157.0.1.1`);
  assert.notEqual(checkout.status, 0);
  assert.match(checkout.stderr, /at the port commit [0-9a-f]{40} names 158\.0\.8127\.88/);
});

function engineFramework(name, binary, helper = "/usr/bin/true") {
  const versions = join(dir, name, "Chromium Framework.framework", "Versions");
  mkdirSync(join(versions, "C", "Helpers"), { recursive: true });
  spawnSync("ln", ["-sfn", "C", join(versions, "Current")]);
  spawnSync("cp", [binary, join(versions, "C", "Chromium Framework")]);
  spawnSync("cp", [helper, join(versions, "C", "Helpers", "chrome_crashpad_handler")]);
  return join(dir, name, "Chromium Framework.framework");
}

test("signing compares the framework's binary with the pinned engine's, not just its label", { skip: !onMac && "needs codesign" }, () => {
  const published = engineFramework("published", "/usr/bin/true");
  const archive = join(dir, "ArdiaCore-test.tar.xz");
  assert.equal(spawnSync("tar", ["-cJf", archive, "-C", join(dir, "published"), "Chromium Framework.framework"]).status, 0);
  const sha = spawnSync("shasum", ["-a", "256", archive], { encoding: "utf8" }).stdout.split(" ")[0];
  const resigned = engineFramework("resigned", "/usr/bin/true");
  spawnSync("codesign", ["--force", "--sign", "-", "--identifier", "com.ardia.resigned", join(resigned, "Versions", "C", "Chromium Framework")]);
  const same = run(`framework_is_published_engine ${JSON.stringify(resigned)} ${JSON.stringify(archive)} ${sha}`);
  assert.equal(same.status, 0, `the same engine, signed again: ${same.stderr}`);
  const other = engineFramework("other", "/usr/bin/false");
  const swapped = run(`framework_is_published_engine ${JSON.stringify(other)} ${JSON.stringify(archive)} ${sha}`);
  assert.notEqual(swapped.status, 0);
  assert.match(swapped.stderr, /code isn't the published engine's/);
  const otherHelper = engineFramework("other-helper", "/usr/bin/true", "/usr/bin/false");
  const helperSwapped = run(`framework_is_published_engine ${JSON.stringify(otherHelper)} ${JSON.stringify(archive)} ${sha}`);
  assert.notEqual(helperSwapped.status, 0, "a helper that isn't the published engine's");
  assert.match(helperSwapped.stderr, /Helpers\/chrome_crashpad_handler/);
  const wrongSum = run(`framework_is_published_engine ${JSON.stringify(resigned)} ${JSON.stringify(archive)} ${"0".repeat(64)}`);
  assert.notEqual(wrongSum.status, 0);
  assert.match(wrongSum.stderr, /not the 0{64} its table row pins/);
  assert.ok(published);
});

test("the code digest refuses what isn't a Mach-O with a message", () => {
  const text = join(dir, "not-macho");
  writeFileSync(text, "#!/bin/sh\necho hi\n");
  const result = spawnSync("python3", ["-I", join(dirname(lib), "macho-code-digest.py"), text], { encoding: "utf8" });
  assert.equal(result.status, 2, result.stdout);
  assert.match(result.stderr, /no Mach-O header|runs past the file|too short/);
  assert.doesNotMatch(result.stderr, /Traceback/);
});

test("the code digest refuses a load command that runs past sizeofcmds", () => {
  const good = readFileSync("/usr/bin/true");
  const thin = spawnSync("lipo", ["-thin", "arm64e", "/usr/bin/true", "-output", join(dir, "thin-true")]);
  if (thin.status !== 0) return;
  const bytes = Buffer.from(readFileSync(join(dir, "thin-true")));
  bytes.writeUInt32LE(8, 20);
  writeFileSync(join(dir, "short-cmds"), bytes);
  const result = spawnSync("python3", ["-I", join(dirname(lib), "macho-code-digest.py"), join(dir, "short-cmds")], { encoding: "utf8" });
  assert.equal(result.status, 2, result.stdout);
  assert.match(result.stderr, /past sizeofcmds/);
  assert.ok(good.length > 0);
});
