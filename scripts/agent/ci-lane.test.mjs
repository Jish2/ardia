import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { cli, gitIn, held, readLane, waitForLane, writeLane } from "./ci-lane.mjs";
import "../lib/scratch-git.mjs";

const START = Date.parse("2026-12-22T03:00:00Z");

function clone(t) {
  const root = mkdtempSync(join(tmpdir(), "ci-lane-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const run = (cwd, ...args) => execFileSync("git", args, { cwd, encoding: "utf8" });
  run(root, "init", "-q", "--bare", "origin.git");
  const [here, there] = ["here", "there"].map((name) => {
    run(root, "init", "-q", name);
    const dir = join(root, name);
    run(dir, "remote", "add", "origin", join(root, "origin.git"));
    run(dir, "config", "user.name", "t");
    run(dir, "config", "user.email", "t@localhost");
    return dir;
  });
  return { root, here, there };
}

test("a release set in one clone holds another until it is given back, without the GitHub API", async (t) => {
  const { here, there } = clone(t);
  const lines = [];
  const at = (cwd) => ({ cwd, now: () => START, log: (line) => lines.push(line) });
  assert.deepEqual(readLane(gitIn(there)), { mode: "normal" });
  assert.equal(await cli(["release", "--minutes", "90", "--reason", "nightly 2"], at(here)), 0);
  await cli(["show"], at(there));
  await cli(["normal"], at(here));
  await cli(["show"], at(there));
  assert.deepEqual(lines, ["CI is held for a release until 2026-12-22T04:30:00.000Z", "release until 2026-12-22T04:30:00.000Z: nightly 2", "normal"]);
});

test("reading the switch changes nothing in the repository, from a worktree either", async (t) => {
  const { root, here } = clone(t);
  const must = (cwd, ...args) => {
    const done = gitIn(cwd)(args);
    assert.equal(done.status, 0, done.stderr);
    return done.stdout;
  };
  for (const message of ["one", "two", "three"]) must(here, "commit", "-q", "--allow-empty", "-m", message);
  must(here, "push", "-q", "origin", "HEAD:refs/heads/main");
  must(root, "clone", "-q", "-b", "main", `file://${join(root, "origin.git")}`, "whole");
  const whole = join(root, "whole");
  const worktree = join(root, "worktree");
  must(whole, "worktree", "add", "-q", "--detach", worktree);
  const state = () => [whole, worktree].map((dir) => ({
    refs: must(dir, "for-each-ref"),
    head: must(dir, "rev-parse", "HEAD", "--symbolic-full-name", "HEAD"),
    config: must(dir, "config", "--local", "--list"),
    shallow: must(dir, "rev-parse", "--is-shallow-repository"),
    commits: must(dir, "rev-list", "--count", "HEAD"),
    changes: must(dir, "status", "--porcelain"),
    lastFetch: existsSync(must(dir, "rev-parse", "--path-format=absolute", "--git-path", "FETCH_HEAD")),
  }));
  writeLane(gitIn(here), { mode: "release", reason: "nightly 2", until: new Date(START + 60_000).toISOString() });
  const before = state();
  assert.equal(before[0].shallow, "false");
  for (const dir of [whole, worktree]) {
    assert.equal(readLane(gitIn(dir)).reason, "nightly 2");
    assert.deepEqual(state(), before);
  }
});

test("a waiting run starts when the machines are given back, and at the end time when nobody gives them back", async (t) => {
  const { here, there } = clone(t);
  const until = new Date(START + 10 * 60_000).toISOString();
  for (const [givenBackAfter, expected] of [[3, 3], [Infinity, 10]]) {
    writeLane(gitIn(here), { mode: "release", reason: "nightly 2", until });
    let now = START;
    const said = [];
    await waitForLane(gitIn(there), {
      now: () => now,
      log: (line) => said.push(line),
      sleep: async (ms) => {
        now += ms;
        if (now - START >= givenBackAfter * 60_000) writeLane(gitIn(here), { mode: "normal" });
      },
    });
    assert.equal((now - START) / 60_000, expected);
    assert.equal(said.length, 1);
  }
});

test("a switch that is missing, broken, unreachable or set too far ahead holds nobody", async (t) => {
  const { root, here, there } = clone(t);
  const never = { now: () => START, sleep: () => assert.fail("waited"), log: () => {} };
  await waitForLane(gitIn(there), never);
  for (const lane of [{ mode: "release" }, { mode: "release", until: "2026-12-22T03:30:00Z" }, { mode: "release", reason: " ", until: "2026-12-22T03:30:00Z" }, { mode: "release", until: "soon" }, { mode: "release", reason: "x", until: "2027-12-22T03:00:00Z" }, { mode: "release", reason: "x", until: "2026-12-22T02:59:00Z" }, null, "release"]) {
    writeLane(gitIn(here), lane ?? { mode: undefined });
    await waitForLane(gitIn(there), never);
  }
  rmSync(join(root, "origin.git"), { recursive: true });
  const lane = readLane(gitIn(there));
  assert.equal(held(lane, START), false);
  assert.ok(lane.unread);
});

test("a release's own runs pass, and a hold without an end or a reason is refused", async (t) => {
  const { here } = clone(t);
  writeLane(gitIn(here), { mode: "release", reason: "nightly 2", until: new Date(START + 60_000).toISOString() });
  assert.equal(await cli(["wait"], { cwd: here, env: { ARDIA_CI_LANE: "release" }, now: () => START, sleep: () => assert.fail("waited") }), 0);
  t.mock.method(console, "error", () => {});
  const before = readLane(gitIn(here));
  for (const args of [["release"], ["release", "--minutes", "30"], ["release", "--minutes", "0", "--reason", "x"], ["release", "--minutes", "241", "--reason", "x"], ["release", "--reason", "x"], ["release", "--minutes", "30", "--reason", " "], ["release", "--minutes", "30", "--reason", "\u00e9\u4e2d"], ["pause"], []]) assert.equal(await cli(args, { cwd: here }), 2, args.join(" "));
  assert.deepEqual(readLane(gitIn(here)), before, "a refused hold leaves the current one alone");
});
