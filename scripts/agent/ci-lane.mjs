#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";

const HELP = `Give a release the CI machines first. Every tool reads one switch through git, so it costs no GitHub API quota.

  scripts/agent/ci-lane show                                      who holds the machines, and until when
  scripts/agent/ci-lane release --minutes <1-240> --reason <text> hold them; ends by itself after that many minutes
  scripts/agent/ci-lane normal                                    give them back now
  scripts/agent/ci-lane wait                                      return once nobody holds them

scripts/agent/run waits here before it starts a CI run. ARDIA_CI_LANE=release lets a release's own runs through.
The switch is lane.json on the ci-lane branch of origin. When it can't be read, nothing waits.`;
const BRANCH = "refs/heads/ci-lane";
const WITHOUT_A_TRACE = ["--quiet", "--no-tags", "--no-write-fetch-head", "--no-auto-maintenance", "--refmap="];
const POLL_MS = 60_000;
const LONGEST_MINUTES = 240;

export function gitIn(cwd) {
  return (args, input) => {
    const { status, stdout, stderr } = spawnSync("git", args, { cwd, input, encoding: "utf8", timeout: 60_000, env: { ...process.env, GIT_TERMINAL_PROMPT: "0" } });
    return { status, stdout: (stdout || "").trim(), stderr: (stderr || "").trim() };
  };
}

const readable = (reason) => (typeof reason === "string" ? reason.replace(/[^\x20-\x7e]/g, " ").trim().slice(0, 120) : "");

export function lookAtLane(git) {
  const listed = git(["ls-remote", "--exit-code", "origin", BRANCH]);
  if (listed.status === 2) return { lane: { mode: "normal" }, at: "" };
  if (listed.status !== 0) return { lane: { mode: "normal", unread: listed.stderr || "git didn't answer" }, at: "" };
  const at = listed.stdout.split(/\s/)[0];
  git(["fetch", ...WITHOUT_A_TRACE, "origin", BRANCH]);
  const shown = git(["show", `${at}:lane.json`]);
  try {
    const { mode, reason, until } = JSON.parse(shown.stdout);
    const why = readable(reason);
    if (mode === "release" && why && Number.isFinite(Date.parse(until))) return { lane: { mode, reason: why, until }, at };
    return { lane: { mode: "normal" }, at };
  } catch {
    return { lane: { mode: "normal", unread: shown.stderr || "lane.json isn't readable" }, at };
  }
}

export const readLane = (git) => lookAtLane(git).lane;

export function held(lane, now) {
  const left = lane.mode === "release" ? Date.parse(lane.until) - now : 0;
  return left > 0 && left <= LONGEST_MINUTES * 60_000;
}

export function writeLane(git, lane, seen) {
  const must = (args, input) => {
    const result = git(args, input);
    if (result.status !== 0) throw new Error(`git ${args[0]} failed: ${result.stderr}`);
    return result.stdout;
  };
  const blob = must(["hash-object", "-w", "--stdin"], `${JSON.stringify(lane)}\n`);
  const tree = must(["mktree"], `100644 blob ${blob}\tlane.json\n`);
  const commit = must(["commit-tree", tree, "-m", `CI lane: ${lane.mode}`]);
  const unlessChanged = seen === undefined ? "--force" : `--force-with-lease=${BRANCH}:${seen}`;
  must(["push", "--quiet", "--no-verify", unlessChanged, "origin", `${commit}:${BRANCH}`]);
}

export async function waitForLane(git, { now = Date.now, sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms)), log = console.error } = {}) {
  let said = "";
  for (;;) {
    const lane = readLane(git);
    if (lane.unread) log(`ci-lane: couldn't read the switch, so nothing waits (${lane.unread.slice(0, 160)})`);
    if (!held(lane, now())) return;
    if (said !== lane.until) log(`ci-lane: CI is held for a release until ${lane.until} (${lane.reason}); waiting. The InstaBox and mini2 are free of this.`);
    said = lane.until;
    await sleep(Math.min(POLL_MS, Date.parse(lane.until) - now()));
  }
}

function parseRelease(args) {
  const options = {};
  for (let i = 0; i < args.length; i += 2) {
    const name = /^--(minutes|reason)$/.exec(args[i])?.[1];
    if (!name || !args[i + 1]) return null;
    options[name] = args[i + 1];
  }
  const minutes = Number(options.minutes);
  const reason = readable(options.reason);
  return reason && Number.isInteger(minutes) && minutes >= 1 && minutes <= LONGEST_MINUTES ? { minutes, reason } : null;
}

export async function cli([command, ...rest], { cwd = process.cwd(), env = process.env, now = Date.now, log = console.log, ...clock } = {}) {
  const git = gitIn(cwd);
  if (command === "show" && !rest.length) {
    const lane = readLane(git);
    log(held(lane, now()) ? `release until ${lane.until}: ${lane.reason}` : `normal${lane.unread ? ` (the switch couldn't be read: ${lane.unread})` : ""}`);
    return 0;
  }
  if (command === "wait" && !rest.length) {
    if (env.ARDIA_CI_LANE !== "release") await waitForLane(git, { now, ...clock });
    return 0;
  }
  if (command === "normal" && !rest.length) {
    writeLane(git, { mode: "normal" });
    return 0;
  }
  const release = command === "release" && parseRelease(rest);
  if (release) {
    const until = new Date(now() + release.minutes * 60_000).toISOString();
    writeLane(git, { mode: "release", reason: release.reason, until });
    log(`CI is held for a release until ${until}`);
    return 0;
  }
  const asked = command === "-h" || command === "--help";
  (asked ? log : console.error)(HELP);
  return asked ? 0 : 2;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  process.exitCode = await cli(process.argv.slice(2));
}
