import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { SCRATCH_GIT_CONFIG } from "./scratch-git.mjs";

const repo = fileURLToPath(new URL("../..", import.meta.url));
const HELPER = "scratch-git.mjs";
const UPKEEP = new Set(["maintenance", "gc"]);
const WRITES_A_REPOSITORY = /["'`](?:commit|push|fetch|merge|rebase|am|pull|cherry-pick)["'`]|\bgit (?:-C \S+ )?(?:commit|push|fetch|merge|rebase|pull)\b/;

function upkeepStarts(t, config) {
  const root = mkdtempSync(join(tmpdir(), "scratch-git-test-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const trace = join(root, "trace");
  const env = { ...process.env, GIT_CONFIG_GLOBAL: config, GIT_CONFIG_NOSYSTEM: "1", GIT_TRACE2_EVENT: trace };
  const git = (...args) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@localhost", ...args], { cwd: root, env, stdio: "ignore" });
  git("init", "-q", "--bare", "origin.git");
  git("init", "-q", "work");
  git("-C", "work", "commit", "-q", "--allow-empty", "-m", "one");
  git("-C", "work", "push", "-q", join(root, "origin.git"), "HEAD:refs/heads/main");
  git("-C", "work", "fetch", "-q", join(root, "origin.git"), "main");
  const started = (event) => event.event === "start" && UPKEEP.has(event.argv[1]);
  return readFileSync(trace, "utf8").trim().split("\n").map((line) => JSON.parse(line)).filter(started).length;
}

test("git starts no upkeep in a scratch repository, nor in the one that receives a push", (t) => {
  assert.equal(process.env.GIT_CONFIG_GLOBAL, SCRATCH_GIT_CONFIG);
  assert.equal(upkeepStarts(t, SCRATCH_GIT_CONFIG), 0);
});

test("without the helper git does start it, so the check above can fail", (t) => {
  const plain = join(mkdtempSync(join(tmpdir(), "scratch-git-plain-")), "config");
  t.after(() => rmSync(join(plain, ".."), { recursive: true, force: true }));
  writeFileSync(plain, "");
  assert.ok(upkeepStarts(t, plain) >= 3);
});

const SETS_ANOTHER_CONFIG = /GIT_CONFIG_GLOBAL["']?\s*(?::|=(?!=))(?!\s*SCRATCH_GIT_CONFIG\b)/;
const PYTHON_HELPER = /^(?:import scratch_git|from scratch_git import SCRATCH_GIT_CONFIG)\b/m;
const NO_UPKEEP = {
  "engine/patches/build/tests/test_linux_distro_packages.py": "runs no git",
  "engine/patches/build/tests/test_platform_tooling.py": "its git calls start no maintenance",
  "scripts/linux/test_install_test_scripts.py": "only looks for the word in a log",
  "scripts/windows/engine/prebuilt_test.py": "commits with commit-tree, which starts no maintenance",
};
const OWN_CONFIG = {
  "apps/browser/src/conventions.test.mjs": "copies itself elsewhere and passes maintenance.auto=false to its git calls",
  "scripts/agent/git-upkeep.test.mjs": "tests git's maintenance itself, and passes maintenance.auto=false to its other git calls",
  "scripts/agent/guard-git.test.mjs": "tests a global config file, in two calls that write to no repository",
  "scripts/lib/scratch-git.test.mjs": "measures git with and without the helper",
};

function withoutTheHelper(text) {
  const writes = /\bmkdtemp/.test(text) && /\bgit\b/.test(text) && WRITES_A_REPOSITORY.test(text);
  return writes && (!text.includes(HELPER) || SETS_ANOTHER_CONFIG.test(text));
}

test("the check sees a missing helper, and a config file that takes its place", () => {
  const body = 'const dir = mkdtempSync("x"); git("commit");';
  assert.ok(withoutTheHelper(body));
  assert.ok(!withoutTheHelper(`import "./${HELPER}"; ${body}`));
  assert.ok(withoutTheHelper(`import "./${HELPER}"; ${body} const env = { GIT_CONFIG_GLOBAL: join(dir, "gitconfig") };`));
  assert.ok(!withoutTheHelper(`import { SCRATCH_GIT_CONFIG } from "./${HELPER}"; ${body} const env = { GIT_CONFIG_GLOBAL: SCRATCH_GIT_CONFIG };`));
});

test("every test that writes to a git repository in a scratch folder uses the helper", () => {
  const files = execFileSync("git", ["-C", repo, "ls-files", "-z", "*.test.mjs", "*.test.cjs", "*.test.js", "*.test.ts"], { encoding: "utf8", maxBuffer: 1 << 26 }).split("\0").filter((file) => file && existsSync(join(repo, file)));
  const unusual = files.filter((file) => withoutTheHelper(readFileSync(join(repo, file), "utf8")));
  assert.deepEqual(Object.keys(OWN_CONFIG).filter((file) => !unusual.includes(file)), [], "an exception that is no longer needed");
  const missing = unusual.filter((file) => !(file in OWN_CONFIG));
  assert.deepEqual(missing, [], `import scripts/lib/${HELPER}, or git's detached maintenance can still write while the test deletes its folder`);
});

function pythonWithoutTheHelper(text) {
  const writes = /\b(?:mkdtemp|TemporaryDirectory)\b/.test(text) && /\bgit\b/.test(text) && WRITES_A_REPOSITORY.test(text);
  return writes && (!PYTHON_HELPER.test(text) || SETS_ANOTHER_CONFIG.test(text));
}

test("the Python helper gives git the same settings, and removes its folder", { skip: spawnSync("python3", ["--version"]).status !== 0 && "needs python3" }, () => {
  const show = "import os, sys; sys.path.insert(0, 'scripts/lib'); import scratch_git; assert os.environ['GIT_CONFIG_GLOBAL'] == scratch_git.SCRATCH_GIT_CONFIG; print(scratch_git.SCRATCH_GIT_CONFIG); print(open(scratch_git.SCRATCH_GIT_CONFIG).read(), end='')";
  const [file, ...settings] = execFileSync("python3", ["-B", "-c", show], { cwd: repo, encoding: "utf8" }).split("\n");
  assert.equal(settings.join("\n"), readFileSync(SCRATCH_GIT_CONFIG, "utf8"));
  assert.ok(!existsSync(dirname(file)));
});

test("every Python test that writes to a git repository in a scratch folder uses the helper", () => {
  const body = 'tempfile.mkdtemp()\nrun(["git", "commit"], env={"GIT_CONFIG_GLOBAL": os.devnull})\n';
  assert.ok(pythonWithoutTheHelper(body));
  assert.ok(pythonWithoutTheHelper(`import scratch_git\n${body}`));
  assert.ok(!pythonWithoutTheHelper(`from scratch_git import SCRATCH_GIT_CONFIG\n${body.replace("os.devnull", "SCRATCH_GIT_CONFIG")}`));
  const files = execFileSync("git", ["-C", repo, "ls-files", "-z", "*test*.py"], { encoding: "utf8", maxBuffer: 1 << 26 }).split("\0").filter((file) => file && existsSync(join(repo, file)));
  const unusual = files.filter((file) => pythonWithoutTheHelper(readFileSync(join(repo, file), "utf8")));
  assert.deepEqual(unusual, Object.keys(NO_UPKEEP), "import scripts/lib/scratch_git.py, or say here why git never starts its maintenance");
});
