import { spawnSync } from "node:child_process";
import { lstatSync, mkdtempSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, isAbsolute, join, sep } from "node:path";

const onWindows = process.platform === "win32";
const runningBefore = new Map();
const identity = ({ pid, started }) => `${pid} ${started}`;

function processes() {
  const columns = "pid=,ppid=,pgid=,uid=,lstart=,args=";
  const { status, stdout, stderr, error } = spawnSync("ps", ["-A", "-ww", "-o", columns], { encoding: "utf8", env: { ...process.env, LC_ALL: "C" }, maxBuffer: 1 << 26 });
  if (error || status !== 0) throw error ?? new Error(`ps ended with ${status}: ${stderr}`);
  return stdout.split("\n").flatMap((line) => {
    const row = /^\s*(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s+((?:\S+\s+){4}\d{4})\s+(.*)$/.exec(line);
    return row ? [{ pid: Number(row[1]), ppid: Number(row[2]), pgid: Number(row[3]), uid: Number(row[4]), started: row[5], args: row[6].trimEnd() }] : [];
  });
}

export function scratchFolder(prefix) {
  const before = onWindows ? [] : processes().map(identity);
  const folder = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
  runningBefore.set(folder, new Set(before));
  return folder;
}

export function checkedScratchFolder(folder) {
  const refuse = (why) => {
    throw new Error(`refusing to end processes for ${JSON.stringify(folder)}: ${why}`);
  };
  if (typeof folder !== "string" || !isAbsolute(folder)) refuse("not an absolute path");
  if (!lstatSync(folder, { throwIfNoEntry: false })?.isDirectory() || realpathSync(folder) !== folder) refuse("not an existing folder under its real path");
  if (!folder.startsWith(realpathSync(tmpdir()) + sep)) refuse("not inside the temp folder");
  if (!/-[A-Za-z0-9]{6}$/.test(basename(folder))) refuse("no random ending");
  if (!runningBefore.has(folder)) refuse("not made by scratchFolder in this process");
  return folder;
}

export function watchersIn(folder, rows, before, own = process.pid, uid = process.getuid()) {
  const byPid = new Map(rows.map((row) => [row.pid, row]));
  const ownLine = new Set();
  for (let pid = own; byPid.has(pid) && !ownLine.has(pid); pid = byPid.get(pid).ppid) ownLine.add(pid);
  const path = folder.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const watcher = new RegExp(`^\\S*python\\S* ${path}/(?:\\S+/)?ci-status --serve$`, "i");
  return rows.filter((row) => watcher.test(row.args) && row.pid > 1 && row.uid === uid && row.pid !== own && !ownLine.has(row.pid) && !before.has(identity(row)));
}

function end(target) {
  try {
    process.kill(target, "SIGKILL");
  } catch (error) {
    if (error.code !== "ESRCH") throw error;
  }
}

export async function endCiStatusWatchers(scratch, patience = 10_000) {
  const folder = checkedScratchFolder(scratch);
  if (onWindows) return;
  const groups = new Set();
  for (const deadline = Date.now() + patience; ; ) {
    const rows = processes();
    const ownGroup = rows.find(({ pid }) => pid === process.pid).pgid;
    const watchers = watchersIn(folder, rows, runningBefore.get(folder));
    for (const { pid, pgid } of watchers) if (pid === pgid && pgid !== ownGroup) groups.add(pgid);
    const left = rows.filter((row) => (watchers.includes(row) || groups.has(row.pgid)) && !row.args.endsWith("<defunct>"));
    if (left.length === 0) return;
    if (Date.now() > deadline) throw new Error(`ci-status watchers still run in ${folder}:\n${left.map(({ pid, args }) => `${pid} ${args}`).join("\n")}`);
    for (const target of new Set(left.map(({ pid, pgid }) => (groups.has(pgid) ? -pgid : pid)))) end(target);
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}
