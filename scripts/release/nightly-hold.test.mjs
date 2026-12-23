import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { cli, gitIn, readLane } from "../agent/ci-lane.mjs";
import "../lib/scratch-git.mjs";
import { holdCi, reviewHold } from "./nightly-hold.mjs";
import { laneIn } from "./nightly.mjs";

const START = Date.parse("2026-12-23T03:00:00Z");
const MINUTE = 60_000;
const V5 = "0.2.53-nightly.5";
const building = [{ id: 200, status: "in_progress" }];
const ended = [{ id: 200, status: "completed" }];

function machines(t) {
  const root = mkdtempSync(join(tmpdir(), "nightly-hold-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const git = (cwd, ...args) => execFileSync("git", args, { cwd });
  git(root, "init", "-q", "--bare", "origin.git");
  const [here, there] = ["here", "there"].map((name) => {
    const dir = join(root, name);
    git(root, "init", "-q", name);
    git(dir, "remote", "add", "origin", join(root, "origin.git"));
    git(dir, "config", "user.name", "t");
    git(dir, "config", "user.email", "t@localhost");
    return dir;
  });
  const said = [];
  const io = { minutes: 0, now: () => START + io.minutes * MINUTE, say: (text) => void said.push(text), lane: laneIn(here) };
  const byHand = (...args) => cli(args, { cwd: there, now: io.now, log: () => {} });
  return { root, io, byHand, lane: () => readLane(gitIn(there)), heard: () => said.splice(0).join("\n") };
}

test("a started build holds CI for an hour, and only --go or --publish gives it back once the build has ended", async (t) => {
  const { io, lane, heard } = machines(t);
  holdCi(io, V5, 200);
  const held = { mode: "release", reason: `Nightly ${V5}, Release run 200`, until: "2026-12-23T04:00:00.000Z" };
  assert.deepEqual(lane(), held);
  assert.match(heard(), /wait for this build, until 04:00 UTC at the latest/);
  for (io.minutes of [5, 30, 59]) reviewHold(io, V5, building, true);
  assert.deepEqual(lane(), held, "looking again never makes a hold longer");
  heard();
  reviewHold(io, V5, ended, false);
  assert.deepEqual(lane(), held, "status only reads");
  assert.match(heard(), /Run 200 has ended, but CI is held for it until 04:00 UTC: the next --go or --publish gives it back/);
  reviewHold(io, V5, ended, true);
  assert.deepEqual(lane(), { mode: "normal" });
  assert.match(heard(), /Run 200 has ended: other agents' checks on CI start again/);
  reviewHold(io, V5, ended, true);
  assert.equal(heard(), "");
});

test("a build that takes longer than the hold is told so, and nothing is held again", async (t) => {
  const { io, lane, heard } = machines(t);
  holdCi(io, V5, 200);
  heard();
  io.minutes = 61;
  const before = lane();
  reviewHold(io, V5, building, true);
  assert.match(heard(), /^The hold on CI ended at 04:00 UTC: .* while run 200 is still building$/);
  assert.deepEqual(lane(), before);
});

test("somebody else's hold is neither replaced nor given back", async (t) => {
  const { io, byHand, lane, heard } = machines(t);
  await byHand("release", "--minutes", "90", "--reason", "stable by hand");
  const theirs = lane();
  holdCi(io, V5, 200);
  assert.match(heard(), /already held until 04:30 UTC \(stable by hand\); that hold stays as it is/);
  for (const reason of ["stable by hand", `Nightly ${V5}`, `Nightly ${V5}0, Release run 200`, `Nightly ${V5}, Release run 2001`]) {
    await byHand("release", "--minutes", "90", "--reason", reason);
    const before = lane();
    reviewHold(io, V5, ended, true);
    assert.deepEqual(lane(), before, reason);
    assert.equal(heard(), "", reason);
  }
  await byHand("release", "--minutes", "90", "--reason", "stable by hand");
  assert.deepEqual(lane(), theirs);
  io.minutes = 91;
  holdCi(io, V5, 200);
  assert.equal(lane().reason, `Nightly ${V5}, Release run 200`, "a hold that has run out blocks nobody");
});

test("publishing takes over the hold that the same nightly's dry run left", async (t) => {
  const { io, lane } = machines(t);
  holdCi(io, V5, 200);
  io.minutes = 30;
  holdCi(io, V5, 201);
  assert.deepEqual(lane(), { mode: "release", reason: `Nightly ${V5}, Release run 201`, until: "2026-12-23T04:30:00.000Z" });
});

test("a hold that somebody sets between looking and writing wins", async (t) => {
  const { io, byHand, lane, heard } = machines(t);
  const { look, write } = io.lane;
  for (const [before, act] of [[null, () => holdCi(io, V5, 200)], [() => holdCi(io, V5, 200), () => reviewHold(io, V5, ended, true)]]) {
    await byHand("normal");
    before?.();
    heard();
    let race;
    io.lane = {
      look,
      write: (...args) => {
        race = byHand("release", "--minutes", "90", "--reason", "stable by hand");
        write(...args);
      },
    };
    act();
    await race;
    io.lane = { look, write };
    assert.equal(lane().reason, "stable by hand");
    assert.match(heard(), /^(CI isn't held for this build, which goes on as usual|The hold on CI is left as it is, and ends by itself): git push failed/);
  }
});

test("a switch that can't be reached costs one line and nothing else", async (t) => {
  const { root, io, heard } = machines(t);
  holdCi(io, V5, 200);
  heard();
  rmSync(join(root, "origin.git"), { recursive: true });
  holdCi(io, V5, 201);
  assert.match(heard(), /^CI isn't held for this build, which goes on as usual: the switch couldn't be read: .+$/);
  reviewHold(io, V5, ended, true);
  assert.match(heard(), /^The hold on CI is left as it is, and ends by itself: the switch couldn't be read: .+$/);
});
