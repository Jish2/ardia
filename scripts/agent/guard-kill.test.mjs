import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import { tmpdir } from "node:os";
import { SCRATCH_GIT_CONFIG } from "../lib/scratch-git.mjs";

const guard = join(dirname(fileURLToPath(import.meta.url)), "guard-kill");

const isolatedGit = { GIT_CONFIG_GLOBAL: SCRATCH_GIT_CONFIG, GIT_CONFIG_NOSYSTEM: "1" };

function verdict(command, env = { ...process.env, ...isolatedGit, ARDIA_AGENT_GUARDS: "1" }) {
  const run = spawnSync(guard, [], { input: JSON.stringify({ tool_input: { command } }), encoding: "utf8", env, cwd: tmpdir() });
  assert.ok(run.status === 0 || run.status === 2, `guard exited ${run.status}: ${run.stderr}`);
  return run.status === 2 ? "blocked" : "allowed";
}

const blocked = [
  "pkill -f ardia",
  "killall Ardia",
  "pgrep -f gpui-checks | xargs kill",
  "kill $(pgrep -f scripts/agent/run)",
  "for p in $(pgrep -f 'scripts/agent/run|gpui-checks.sh'); do kill $p; done",
  "for p in $(pgrep -f cargo); do kill -TERM \"$p\"; done",
  "pids=$(pgrep -f bb-push); kill $pids",
  "ps -Ao pid,command | grep gpui | awk '{print $1}' | while read p; do kill $p; done",
  "kill -9 $(lsof -t -i :9611)",
  "lsof -t -i :9611 > /tmp/p; kill $(cat /tmp/p)",
  "kill $(lsof -ti :9611)",
  "lsof -nPti :9611 | xargs kill",
  "pids=$(pgrep -f bb-push); command kill $pids",
  "pids=$(pgrep -f bb-push); env kill $pids",
  "pids=\"$(pgrep -f bb-push)\"; kill $pids",
  "echo \"'\"; pkill -f cargo; echo \"'\"",
  "echo \"don't\"; pgrep -f 'cargo' | xargs kill",
  "LC_ALL=C pgrep -f cargo | xargs kill",
  "echo \"$(printf '(')\"; pkill -f cargo",
  "pids=\"$(pgrep -f 'worker[(]')\"; kill $pids",
  "LC_ALL=\"$(printf C)\" pgrep -f cargo | xargs kill",
  "''pkill -f cargo",
  "\"\"pkill -f cargo",
  "''killall Ardia",
  "p\"\"kill -f cargo",
  "ps aux 2>&1 | grep cargo | awk '{print $2}' | xargs kill",
  "/usr/bin/pkill -f cargo",
  "sudo -n true && timeout 5 pkill -f cargo",
  "x=$(echo \"$(echo \"$(pgrep -f cargo)\")\"); kill $x",
  "pkill>/dev/null -f cargo",
  "pgrep -f cargo | xargs kill>/dev/null",
  "2>/dev/null pgrep -f cargo | xargs kill",
  "pgrep -f cargo 2>&1 | xargs kill",
  "/usr/bin/env pkill -f cargo",
  "pgrep -f cargo | /usr/bin/xargs kill",
  "pgrep -f cargo | \\\n  xargs kill",
  "echo \"a\\\nb\"; pgrep -f cargo | \\\nxargs kill",
  "# don't stop peers\npkill -f cargo",
  "pgrep -f cargo | xargs -n 1 kill",
  "sudo -u root pkill -f cargo",
  "nice -n 5 pkill -f cargo",
  "timeout -s KILL 5 pkill -f cargo",
  "bash -c 'pkill -f cargo'",
  "sh -lc \"pgrep -f cargo | xargs kill\"",
  "eval 'pkill -f cargo'",
  "env -S 'pkill -f cargo'",
  "ssh mini 'pkill -f cargo'",
  "ssh -p 22 mini \"pgrep -f cargo | xargs kill\"",
  "scripts/agent/deadline --timeout 60 -- pkill -f cargo",
  "find /tmp -name x -exec pkill -f cargo \\;",
  "kill $(cat <(pgrep -f cargo))",
  "cat <<EOF\n$(pkill -f cargo)\nEOF",
  "cat <<EOF\nnotes\nEOF\npkill -f cargo",
  "bash <<'EOF'\npkill -f cargo\nEOF",
  "bash <<EOF\npgrep -f cargo | xargs kill\nEOF",
  "bash -s <<'EOF'\npkill -f cargo\nEOF",
  "ssh mini <<'EOF'\npkill -f cargo\nEOF",
  "bash <<< 'pkill -f cargo'",
  "echo 'pkill -f cargo' | bash",
  "printf '%s\\n' 'pkill -f cargo' | sh",
  "find /tmp -name x -exec sh -c 'pkill -f cargo' \\;",
  "scripts/agent/locked cargo -- pkill -f cargo",
  "scripts/agent/await --pid 1 -- pkill -f cargo",
  "busybox kill $(pgrep -f victim)",
  "busybox pkill -f cargo",
  "sudo --user root kill $(pgrep -f cargo)",
  "stdbuf -o L kill $(pgrep -f cargo)",
  "arch -arm64 pkill -f cargo",
  "printf 'pkill -f %s\\n' cargo | sh",
  "printf 'echo \\#; pkill -f cargo\\n' | sh",
  "sudo /usr/bin/pkill -f cargo",
  "cat <<EOF\ntext\nEO\\\nF\npkill -f cargo",
];

const allowed = [
  "kill 4242",
  "kill -TERM 4242 4243",
  "pkill -P 4242",
  "pkill -P $pid",
  "pgrep -fl gpui-checks",
  "ps -Ao pid,command | grep gpui",
  "lsof -t -i :9611",
  "echo 'kill $(pgrep x)'",
  "git log --grep=kill",
  "rg pgrep scripts/agent/guard-kill; kill 4242",
  "printf '%s\\n' pgrep; kill 4242",
  "lsof -ti :9611",
  "echo \"pids are $(echo 4242)\"; kill 4242",
  "echo \"\\$(pkill -f cargo)\"",
  "echo \"x\"pkill",
  "echo \"$(printf ')')\"; kill 4242",
  "echo ''; kill 4242",
  "ps aux 2>&1 | grep cargo",
  "echo \"$((1 + 2))\"; kill 4242",
  "kill 4242 2>/dev/null",
  "echo hi # pkill -f cargo",
  "echo a\\\nb; kill 4242",
  "git commit -F - <<'EOF'\nStop the pkill -f loop\nEOF",
  "cat <<EOF\nno pkill here\nEOF\nkill 4242",
  "ssh mini 'kill 4242'",
  "bash -c 'kill 4242'",
  "sudo -u root kill 4242",
  "echo $# ${#x}; kill 4242",
  "rg -- pkill scripts/agent",
  "git grep -n -- 'pkill -f' scripts",
  "find /tmp -name x -exec printf '%s\\n' 'text; pkill -f cargo' \\;",
  "cat <<'EOF'\npkill -f cargo\nEOF",
  "bash script.sh <<'EOF'\npkill -f cargo\nEOF",
  "echo 'pkill -f cargo' | grep pkill",
  "bash <<'EOF'\nkill 4242\nEOF",
  "printf '%s' 'echo ' 'pkill -f cargo' | sh",
  "find . -name pkill",
  "man pkill",
  "which pkill killall",
  "docker kill abc123",
  "tmux kill-session -t x",
  "git commit -m 'stop the pkill loop'",
  "du -h /usr/bin/pkill",
  "shasum /usr/bin/killall",
  "brew info /opt/homebrew/bin/pkill",
  "cat <<'EOF'\ntext\nEO\\\nF\npkill -f cargo\nEOF",
];

test("a long run of assignments with substitutions is checked quickly", () => {
  const command = "A=" + "$(x)".repeat(20000) + "z; kill 4242";
  const started = Date.now();
  assert.equal(verdict(command), "allowed");
  assert.ok(Date.now() - started < 3000);
});

test("substitutions nested past the limit are refused", () => {
  assert.equal(verdict("echo " + "$(".repeat(200) + "x" + ")".repeat(200)), "blocked");
});

for (const command of blocked) {
  test(`blocks: ${command}`, () => assert.equal(verdict(command), "blocked"));
}

for (const command of allowed) {
  test(`allows: ${command}`, () => assert.equal(verdict(command), "allowed"));
}

test("guards are off unless ARDIA_AGENT_GUARDS=1 or ardia.agentGuards opts in", () => {
  const off = { ...process.env, ...isolatedGit };
  delete off.ARDIA_AGENT_GUARDS;
  delete off.ARDIA_GUARD_COMMON_DIR;
  assert.equal(verdict("pkill -f cargo", off), "allowed");
  assert.equal(verdict("pkill -f cargo", { ...off, ARDIA_AGENT_GUARDS: "0" }), "allowed");
  assert.equal(verdict("pkill -f cargo"), "blocked");
});

test("a repository that opts in turns the guard on for commands run in it", () => {
  const repo = mkdtempSync(join(tmpdir(), "guard-kill-"));
  try {
    const env = { ...process.env, ...isolatedGit };
    delete env.ARDIA_AGENT_GUARDS;
    delete env.ARDIA_GUARD_COMMON_DIR;
    execFileSync("git", ["init", "-q", repo], { env });
    const run = (cwd) => spawnSync(guard, [], { input: JSON.stringify({ tool_input: { command: "pkill -f cargo" }, cwd }), encoding: "utf8", env, cwd: tmpdir() }).status;
    assert.equal(run(repo), 0);
    execFileSync("git", ["-C", repo, "config", "--bool", "ardia.agentGuards", "true"], { env });
    assert.equal(run(repo), 2);
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});
