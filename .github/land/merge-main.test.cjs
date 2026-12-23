const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const mergeMain = require("./merge-main.cjs");
require("../../scripts/lib/scratch-git.mjs");

const FIELDS = "crates/ardia-ui/src/settings/whats_sent.json";

function git(cwd, ...args) {
  return execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
}

function setup() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "merge-main-"));
  const origin = path.join(root, "origin.git");
  const seed = path.join(root, "seed");
  git(root, "init", "-q", "--bare", "-b", "main", origin);
  git(root, "init", "-q", "-b", "main", seed);
  git(seed, "config", "user.email", "t@example.com");
  git(seed, "config", "user.name", "t");
  const write = (file, text) => {
    fs.mkdirSync(path.dirname(path.join(seed, file)), { recursive: true });
    fs.writeFileSync(path.join(seed, file), text);
  };
  write(FIELDS, '{\n "a": "1",\n "c": "3"\n}\n');
  write("src/lib.rs", "fn a() {}\n");
  git(seed, "add", ".");
  git(seed, "commit", "-q", "-m", "base");
  git(seed, "remote", "add", "origin", origin);
  git(seed, "push", "-q", "origin", "main");
  const commit = (branch, changes) => {
    git(seed, "checkout", "-q", branch);
    for (const [file, text] of Object.entries(changes)) write(file, text);
    git(seed, "commit", "-q", "-am", `change on ${branch}`);
    git(seed, "push", "-q", "origin", branch);
    return git(seed, "rev-parse", "HEAD");
  };
  git(seed, "branch", "pr");
  return { root, origin, seed, commit };
}

test("a branch whose only conflict is an added key is merged with main and pushed", async () => {
  const { root, origin, seed, commit } = setup();
  try {
    const head = commit("pr", { [FIELDS]: '{\n "a": "1",\n "b": "2",\n "c": "3"\n}\n' });
    commit("main", { [FIELDS]: '{\n "a": "1",\n "c": "3",\n "d": "4"\n}\n' });
    const result = await mergeMain.mergeMain({ remote: origin, branch: "pr", expectedHead: head, workdir: path.join(root, "work") });
    assert.equal(result.outcome, "merged", result.detail);
    assert.deepEqual(result.files, [FIELDS]);
    git(seed, "fetch", "-q", "origin");
    assert.equal(git(seed, "rev-parse", "origin/pr"), result.head);
    assert.equal(git(seed, "show", `origin/pr:${FIELDS}`), '{\n "a": "1",\n "b": "2",\n "c": "3",\n "d": "4"\n}');
    assert.equal(git(seed, "rev-list", "--parents", "-n1", "origin/pr").split(" ").length, 3);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("a branch that also conflicts in code is left alone", async () => {
  const { root, origin, seed, commit } = setup();
  try {
    const head = commit("pr", { [FIELDS]: '{\n "a": "1",\n "b": "2",\n "c": "3"\n}\n', "src/lib.rs": "fn pr() {}\n" });
    commit("main", { [FIELDS]: '{\n "a": "1",\n "c": "3",\n "d": "4"\n}\n', "src/lib.rs": "fn main_side() {}\n" });
    const result = await mergeMain.mergeMain({ remote: origin, branch: "pr", expectedHead: head, workdir: path.join(root, "work") });
    assert.equal(result.outcome, "skipped");
    assert.match(result.detail, /src\/lib\.rs/);
    git(seed, "fetch", "-q", "origin");
    assert.equal(git(seed, "rev-parse", "origin/pr"), head);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("a JSON conflict on the same key is refused and nothing is pushed", async () => {
  const { root, origin, seed, commit } = setup();
  try {
    const head = commit("pr", { [FIELDS]: '{\n "a": "PR",\n "c": "3"\n}\n' });
    commit("main", { [FIELDS]: '{\n "a": "MAIN",\n "c": "3"\n}\n' });
    const result = await mergeMain.mergeMain({ remote: origin, branch: "pr", expectedHead: head, workdir: path.join(root, "work") });
    assert.equal(result.outcome, "refused");
    assert.match(result.detail, /\$\.a/);
    git(seed, "fetch", "-q", "origin");
    assert.equal(git(seed, "rev-parse", "origin/pr"), head);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("a branch that moved since it was read, or merges cleanly, is left alone", async () => {
  const { root, origin, commit } = setup();
  try {
    const old = commit("pr", { "src/lib.rs": "fn pr() {}\n" });
    const moved = await mergeMain.mergeMain({ remote: origin, branch: "pr", expectedHead: "0".repeat(40), workdir: path.join(root, "w1") });
    assert.equal(moved.outcome, "skipped");
    assert.match(moved.detail, /moved/);
    commit("main", { [FIELDS]: '{\n "a": "1"\n}\n' });
    const clean = await mergeMain.mergeMain({ remote: origin, branch: "pr", expectedHead: old, workdir: path.join(root, "w2") });
    assert.equal(clean.outcome, "skipped");
    assert.match(clean.detail, /cleanly/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("branch names and heads that aren't plain are never passed to git", async () => {
  for (const branch of ["-x", "a..b", "a b", "a;b", "$(x)"]) {
    assert.equal((await mergeMain.mergeMain({ remote: "/nonexistent", branch, expectedHead: "a".repeat(40), workdir: "/nonexistent" })).outcome, "skipped", branch);
  }
  assert.equal((await mergeMain.mergeMain({ remote: "/nonexistent", branch: "ok", expectedHead: "HEAD", workdir: "/nonexistent" })).outcome, "skipped");
});

function conflictingSetup() {
  const setupResult = setup();
  const head = setupResult.commit("pr", { [FIELDS]: '{\n "a": "1",\n "b": "2",\n "c": "3"\n}\n' });
  setupResult.commit("main", { [FIELDS]: '{\n "a": "1",\n "c": "3",\n "d": "4"\n}\n' });
  return { ...setupResult, head };
}

test("a branch that moves, or is deleted, after the merge but before the push is left as it is", async () => {
  const { root, origin, seed, head } = conflictingSetup();
  try {
    const result = await mergeMain.mergeMain({
      remote: origin,
      branch: "pr",
      expectedHead: head,
      workdir: path.join(root, "work"),
      confirm: async () => {
        git(seed, "checkout", "-q", "pr");
        fs.writeFileSync(path.join(seed, "late.txt"), "late\n");
        git(seed, "add", ".");
        git(seed, "commit", "-q", "-m", "late");
        git(seed, "push", "-q", "origin", "pr");
        return true;
      },
    });
    assert.equal(result.outcome, "skipped");
    assert.match(result.detail, /push refused/);
    git(seed, "fetch", "-q", "origin");
    assert.equal(git(seed, "log", "-1", "--format=%s", "origin/pr"), "late");

    const again = conflictingSetup();
    const deleted = await mergeMain.mergeMain({
      remote: again.origin,
      branch: "pr",
      expectedHead: again.head,
      workdir: path.join(again.root, "work"),
      confirm: async () => (git(again.seed, "push", "-q", again.origin, ":pr"), true),
    });
    assert.equal(deleted.outcome, "skipped");
    assert.equal(git(again.root, "ls-remote", again.origin, "refs/heads/pr"), "");
    fs.rmSync(again.root, { recursive: true, force: true });
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("a PR that stopped qualifying before the push is left alone, and a dry run never pushes", async () => {
  const { root, origin, seed, head } = conflictingSetup();
  try {
    const refused = await mergeMain.mergeMain({ remote: origin, branch: "pr", expectedHead: head, workdir: path.join(root, "w1"), confirm: async () => false });
    assert.equal(refused.outcome, "skipped");
    const dry = await mergeMain.mergeMain({ remote: origin, branch: "pr", expectedHead: head, workdir: path.join(root, "w2"), dryRun: true });
    assert.equal(dry.outcome, "would-merge");
    assert.equal(dry.mainSha, git(seed, "rev-parse", "main"));
    git(seed, "fetch", "-q", "origin");
    assert.equal(git(seed, "rev-parse", "origin/pr"), head);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("only deterministic outcomes are final", () => {
  assert.equal(mergeMain.isFinal({ outcome: "refused" }), true);
  assert.equal(mergeMain.isFinal({ outcome: "skipped", detail: "conflicts outside the JSON registries: a" }), true);
  assert.equal(mergeMain.isFinal({ outcome: "skipped", detail: "push refused: x" }), false);
  assert.equal(mergeMain.isFinal({ outcome: "error", detail: "fetch failed" }), false);
});

test("candidates each get their own scratch folder and one error doesn't stop the rest", async () => {
  const { root, origin, commit } = setup();
  try {
    const head = commit("pr", { [FIELDS]: '{\n "a": "1",\n "b": "2",\n "c": "3"\n}\n' });
    commit("main", { [FIELDS]: '{\n "a": "1",\n "c": "3",\n "d": "4"\n}\n' });
    const results = await mergeMain.mergeCandidates({
      candidates: [{ number: 1, branch: "missing", head: "b".repeat(40) }, { number: 2, branch: "pr", head }],
      remote: origin,
      defaultBranch: "main",
      root: path.join(root, "scratch"),
    });
    assert.deepEqual(results.map((result) => [result.number, result.outcome]), [[1, "error"], [2, "merged"]]);
    assert.deepEqual(fs.readdirSync(path.join(root, "scratch")), []);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test("the token reaches only this repository's URL, through the environment, never the command line", () => {
  const env = mergeMain.authEnv("secret", "https://github.com/o/r.git");
  assert.equal(env.GIT_CONFIG_KEY_0, "http.https://github.com/o/r.git.extraheader");
  assert.equal(env.GIT_CONFIG_VALUE_0, `AUTHORIZATION: basic ${Buffer.from("x-access-token:secret").toString("base64")}`);
  assert.deepEqual(mergeMain.authEnv("", "https://github.com/o/r.git"), {});
  assert.deepEqual(mergeMain.authEnv("secret", "/local/path"), {});
});

test("a merge that fails for a reason other than the JSON driver is an error, not a refusal to remember", async () => {
  const { root, origin, head } = conflictingSetup();
  try {
    const result = await mergeMain.mergeMain({ remote: origin, branch: "pr", expectedHead: head, workdir: path.join(root, "w"), driver: path.join(root, "missing-driver.cjs") });
    assert.equal(result.outcome, "error");
    assert.equal(mergeMain.isFinal(result), false);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
