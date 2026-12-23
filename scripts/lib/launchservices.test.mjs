import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { forgetApps, forgetAppsChecked, installedCopy, lsregisterTool } from "./launchservices.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const helper = join(here, "launchservices.sh");

const helperOf = (app) => join(app, "Contents/Frameworks/Helper.app");

function fixture() {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "ac-launchservices-")));
  const log = join(dir, "lsregister.log");
  const dump = join(dir, "dump.txt");
  const tool = join(dir, "lsregister");
  writeFileSync(log, "");
  writeFileSync(dump, "");
  writeFileSync(tool, `#!/usr/bin/env bash\n[ "$1" = -dump ] && { cat ${JSON.stringify(dump)}; exit 0; }\nprintf '%s\\0' "$*" >> ${JSON.stringify(log)}\n[ "$1" = -f ] && [ -n "\${ARDIA_TEST_FAIL_REGISTER:-}" ] && exit 1\n[ "$1" = -u ] && [ -n "\${ARDIA_TEST_FAIL_UNREGISTER:-}" ] && exit 1\ncase "$1 $2" in "-u "*"\${ARDIA_TEST_UNLISTED:-/nothing}") echo "failed to scan $2: \${ARDIA_TEST_ANSWER:--10814}" >&2; exit 1 ;; esac\nexit 0\n`);
  chmodSync(tool, 0o755);
  const installed = join(dir, "Installed/Ardia.app");
  mkdirSync(join(installed, "Contents"), { recursive: true });
  const env = { ...process.env, ARDIA_LSREGISTER: tool, ARDIA_INSTALLED_APP: installed, ARDIA_LS_HOME: join(dir, "home") };
  const calls = () => readFileSync(log, "utf8").split("\0").filter(Boolean);
  const run = (args, extraEnv = {}) => spawnSync("bash", [helper, ...args], { encoding: "utf8", env: { ...env, ...extraEnv } });
  const app = (path) => {
    mkdirSync(join(path, "Contents/Frameworks/Helper.app/Contents"), { recursive: true });
    return path;
  };
  const record = (path, id) => `--------------------------------------------------------------------------------\nbundle id:                  Ardia (0x1)\npath:                       ${path} (0xe56c)\nname:                       Ardia\nidentifier:                 ${id}\n`;
  return { dir, dump, tool, installed, env, calls, run, app, record };
}

test("forget unregisters each scratch app bundle and its helpers, never anything of an installed app, then re-registers the installed app", () => {
  const f = fixture();
  const work = join(f.dir, "work");
  const fresh = f.app(join(work, "new/Ardia.app"));
  const old = f.app(join(work, "old/Ardia Old.app"));
  const owned = f.app(join(f.dir, "home/Applications/Ardia Main.app"));
  const res = f.run(["forget", work, f.installed, owned]);
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls().sort(), [`-f ${f.installed}`, ...[fresh, old].flatMap((app) => [`-u ${app}`, `-u ${helperOf(app)}`])].sort());
  assert.equal(f.calls().at(-1), `-f ${f.installed}`);
});

test("forget takes an app path directly, skips missing paths and does nothing without lsregister", () => {
  const f = fixture();
  const one = f.app(join(f.dir, "one/Ardia.app"));
  assert.equal(f.run(["forget", one, join(f.dir, "missing")]).status, 0);
  assert.deepEqual(f.calls(), [`-u ${helperOf(one)}`, `-u ${one}`, `-f ${f.installed}`]);
  const none = fixture();
  const res = none.run(["forget", one], { ARDIA_LSREGISTER: join(none.dir, "no-lsregister") });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(none.calls(), []);
});

test("forget skips re-registering when no app is installed", () => {
  const f = fixture();
  const one = f.app(join(f.dir, "one/Ardia.app"));
  assert.equal(f.run(["forget", one], { ARDIA_INSTALLED_APP: join(f.dir, "nowhere/Ardia.app") }).status, 0);
  assert.deepEqual(f.calls(), [`-u ${helperOf(one)}`, `-u ${one}`]);
});

test("a sourcing script's EXIT trap forgets its scratch copies before deleting them", () => {
  const f = fixture();
  const work = join(f.dir, "trap-work");
  const copy = f.app(join(work, "installed/Ardia.app"));
  const script = `. ${JSON.stringify(helper)}\nset -euo pipefail\nwork=${JSON.stringify(work)}\ntrap 'ardia_ls_forget "$work"; rm -rf "$work"' EXIT\nfalse\n`;
  const res = spawnSync("bash", ["-c", script], { encoding: "utf8", env: f.env });
  assert.equal(res.status, 1);
  assert.deepEqual(f.calls(), [`-u ${helperOf(copy)}`, `-u ${copy}`, `-f ${f.installed}`]);
  assert.equal(existsSync(work), false);
});

function sweepFixture() {
  const f = fixture();
  const scratch = f.app(join(f.dir, "home/ardia-scratch/n5-lc/Ardia.app"));
  const stale = "/tmp/ac-gone-8263/Ardia.app";
  writeFileSync(
    f.dump,
    [
      f.record("/Applications/Ardia.app", "com.ardia.browser"),
      f.record(f.installed, "com.ardia.browser"),
      f.record("/Users/owner/Applications/Ardia Main.app", "com.ardia.browser"),
      f.record(scratch, "com.ardia.browser"),
      f.record(`${scratch}/Contents/Frameworks/Helper.app`, "com.ardia.browser"),
      f.record(join(f.dir, "home/ardia-scratch/other/Other.app"), "com.example.other"),
      f.record(stale, "com.ardia.browser"),
    ].join("\n"),
  );
  return { ...f, scratch, stale };
}

test("sweep --dry-run lists scratch com.ardia.browser bundles and changes nothing", () => {
  const f = sweepFixture();
  const res = f.run(["sweep", "--dry-run"]);
  assert.equal(res.status, 0, res.stderr);
  const lines = res.stdout.trim().split("\n").map((line) => line.replace(/\s+/, " "));
  assert.deepEqual(lines.sort(), [`would-register ${f.installed}`, `would-unregister ${f.scratch}`, `stale ${f.stale}`].sort());
  assert.deepEqual(f.calls(), []);
});

test("sweep unregisters the scratch bundles and re-registers the installed app", () => {
  const f = sweepFixture();
  const res = f.run(["sweep"]);
  assert.equal(res.status, 0, res.stderr);
  assert.match(res.stdout, new RegExp(`^unregistered +${f.scratch}$`, "m"));
  assert.match(res.stdout, new RegExp(`^registered +${f.installed}$`, "m"));
  assert.deepEqual(f.calls(), [`-u ${f.scratch}`, `-f ${f.installed}`]);
});

test("sweep exits non-zero when a scratch bundle fails to unregister", () => {
  const f = sweepFixture();
  const res = f.run(["sweep"], { ARDIA_TEST_FAIL_UNREGISTER: "1" });
  assert.equal(res.status, 1, res.stderr);
  assert.match(res.stdout, new RegExp(`^failed +${f.scratch}$`, "m"));
  assert.match(res.stdout, new RegExp(`^registered +${f.installed}$`, "m"));
  assert.deepEqual(f.calls(), [`-u ${f.scratch}`, `-f ${f.installed}`]);
});

test("sweep reports an empty index and refuses unknown flags", () => {
  const f = fixture();
  const res = f.run(["sweep", "--dry-run"]);
  assert.equal(res.status, 0, res.stderr);
  assert.match(res.stdout, /no scratch com\.ardia\.browser bundles registered/);
  assert.equal(f.run(["sweep", "--apply"]).status, 2);
  assert.equal(f.run(["bogus"]).status, 2);
  assert.match(f.run(["--help"]).stdout, /^usage: scripts\/lib\/launchservices\.sh/);
});

test("unregister-builds re-registers the installed app after unregistering agent builds", () => {
  const f = fixture();
  const build = f.app(join(f.dir, "target/gpui-app/Ardia.app"));
  writeFileSync(f.dump, f.record(build, "com.ardia.browser"));
  const res = spawnSync(join(root, "scripts/agent/unregister-builds"), [], { encoding: "utf8", env: f.env });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-u ${build}`, `-f ${f.installed}`]);
});

test("forget unregisters an app whose path holds a newline as one bundle", () => {
  const f = fixture();
  const work = join(f.dir, "nl-work");
  const odd = f.app(join(work, "line one\nline two/Ardia.app"));
  const direct = f.app(join(f.dir, "nl-direct\n/Ardia.app"));
  const res = f.run(["forget", work, direct]);
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-u ${helperOf(odd)}`, `-u ${odd}`, `-u ${helperOf(direct)}`, `-u ${direct}`, `-f ${f.installed}`]);
});

test("reclaim and sweep report a failed re-registration while forget stays best-effort", () => {
  const f = sweepFixture();
  const fail = { ARDIA_TEST_FAIL_REGISTER: "1" };
  assert.notEqual(f.run(["reclaim"], fail).status, 0);
  const sweep = f.run(["sweep"], fail);
  assert.equal(sweep.status, 1, sweep.stderr);
  assert.match(sweep.stdout, new RegExp(`^register-failed +${f.installed}$`, "m"));
  assert.doesNotMatch(sweep.stdout, /^registered /m);
  const copy = f.app(join(f.dir, "fail-work/Ardia.app"));
  const forget = f.run(["forget", join(f.dir, "fail-work")], fail);
  assert.equal(forget.status, 0, forget.stderr);
  assert.ok(f.calls().includes(`-u ${copy}`));
  assert.equal(f.run(["reclaim"]).status, 0);
});

test("unregister-builds never unregisters the installed app or an app the owner keeps in ~/Applications", () => {
  const f = fixture();
  const build = f.app(join(f.dir, "target/gpui-app/Ardia.app"));
  const owned = f.app(join(f.dir, "home/Applications/Ardia Main.app"));
  const candidate = f.app(join(f.dir, "dist/v1-rc/export/Ardia.app"));
  writeFileSync(f.dump, [build, owned, f.installed, candidate].map((path) => f.record(path, "com.ardia.browser")).join("\n"));
  const res = spawnSync(join(root, "scripts/agent/unregister-builds"), [], { encoding: "utf8", env: f.env });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-u ${build}`, `-f ${f.installed}`]);
});

test("forgetApps unregisters copies, protects installed apps and re-registers the installed app", () => {
  const f = fixture();
  const calls = [];
  const copy = f.app(join(f.dir, "copy/Ardia.app"));
  const owned = f.app(join(f.dir, "home/Applications/Ardia Main.app"));
  const forgotten = forgetApps([copy, f.installed, owned, "/Applications/Other.app", ""], { tool: f.tool, installed: f.installed, home: join(f.dir, "home"), run: (tool, args) => calls.push(args.join(" ")) });
  assert.deepEqual(forgotten, [copy]);
  assert.deepEqual(calls, [`-u ${helperOf(copy)}`, `-u ${copy}`, `-f ${f.installed}`]);
  assert.deepEqual(forgetApps([copy], { tool: join(f.dir, "missing"), installed: f.installed, run: () => assert.fail("ran") }), []);
  assert.equal(installedCopy("/applications/Ardia.app", f.installed), true);
  assert.equal(installedCopy(copy, f.installed, join(f.dir, "home")), false);
});

test("forget never unregisters an app in an Applications folder reached through a symlink", () => {
  const f = fixture();
  const volume = join(f.dir, "Volumes/Apps");
  const owned = f.app(join(volume, "Ardia Main.app"));
  mkdirSync(join(f.dir, "home"), { recursive: true });
  symlinkSync(volume, join(f.dir, "home/Applications"));
  const res = f.run(["forget", join(f.dir, "home/Applications/Ardia Main.app"), join(f.dir, "home/Applications/")]);
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-f ${f.installed}`]);
  const home = join(f.dir, "home");
  assert.equal(installedCopy(join(home, "Applications/Ardia Main.app"), f.installed, home), true);
  assert.equal(installedCopy(owned, f.installed, home), true);
  const calls = [];
  assert.deepEqual(forgetApps([owned], { tool: f.tool, installed: f.installed, home, run: (tool, args) => calls.push(args.join(" ")) }), []);
  assert.deepEqual(calls, [`-f ${f.installed}`]);
});

test("forgetApps reads ARDIA_LSREGISTER and ARDIA_INSTALLED_APP when it runs, not when it is imported", () => {
  const f = fixture();
  const copy = f.app(join(f.dir, "late/Ardia.app"));
  const script = [
    `import { forgetApps } from ${JSON.stringify(join(here, "launchservices.mjs"))};`,
    `process.env.ARDIA_LSREGISTER = ${JSON.stringify(f.tool)};`,
    `process.env.ARDIA_INSTALLED_APP = ${JSON.stringify(f.installed)};`,
    `forgetApps([${JSON.stringify(copy)}]);`,
  ].join("\n");
  const env = { ...process.env, ARDIA_LSREGISTER: join(f.dir, "missing-lsregister"), ARDIA_INSTALLED_APP: join(f.dir, "missing.app") };
  const res = spawnSync(process.execPath, ["--input-type=module", "-e", script], { encoding: "utf8", env });
  assert.equal(res.status, 0, res.stderr);
  assert.deepEqual(f.calls(), [`-u ${helperOf(copy)}`, `-u ${copy}`, `-f ${f.installed}`]);
});

const bothWays = (f, app, extraEnv = {}) => {
  const js = `import { forgetAppsChecked } from ${JSON.stringify(join(here, "launchservices.mjs"))}; process.exitCode = forgetAppsChecked([${JSON.stringify(app)}]).ok ? 0 : 1;`;
  const count = f.calls().length;
  const shell = f.run(["forget", "--strict", app], extraEnv);
  const between = f.calls().length;
  const node = spawnSync(process.execPath, ["--input-type=module", "-e", js], { encoding: "utf8", env: { ...f.env, ...extraEnv } });
  return [{ status: shell.status, calls: f.calls().slice(count, between), stderr: shell.stderr }, { status: node.status, calls: f.calls().slice(between), stderr: node.stderr }];
};

test("forgetting a copy reaches only the helpers inside its real path", () => {
  const f = fixture();
  const real = f.app(join(f.dir, "scratch/Ardia.app"));
  const deep = join(real, "Contents/Frameworks/Engine.framework/Versions/1.2/Helpers/Helper (Alerts).app");
  mkdirSync(deep, { recursive: true });
  const outside = f.app(join(f.dir, "outside/Other.app"));
  symlinkSync(outside, join(real, "Contents/Linked.app"));
  symlinkSync(join(f.dir, "outside"), join(real, "Contents/Outside"));
  symlinkSync(join(f.dir, "scratch"), join(f.dir, "through"));
  symlinkSync(real, join(f.dir, "Link.app"));
  const through = join(f.dir, "through/Ardia.app");
  for (const { status, calls, stderr } of bothWays(f, through)) {
    assert.equal(status, 0, stderr);
    assert.deepEqual(calls.sort(), [`-u ${helperOf(real)}`, `-u ${deep}`, `-u ${through}`, `-f ${f.installed}`].sort());
  }
  for (const refused of ["", f.installed, join(f.dir, "Link.app"), `${join(f.dir, "Link.app")}/`, `${join(f.dir, "Link.app")}//`, "/Applications/Ardia.app", "/Applications/Ardia.app/"]) {
    for (const { calls } of bothWays(f, refused)) assert.ok(!calls.some((call) => /Helper|Other/.test(call)), `${refused}: ${calls}`);
  }
});

test("a folder that can't be read is a failure, and everything else is still forgotten", { skip: process.getuid?.() === 0 && "root reads every folder" }, (t) => {
  const f = fixture();
  const copy = f.app(join(f.dir, "scratch/Ardia.app"));
  const locked = join(copy, "Contents/Locked");
  mkdirSync(join(locked, "Hidden.app"), { recursive: true });
  chmodSync(locked, 0);
  t.after(() => chmodSync(locked, 0o755));
  for (const { status, calls } of bothWays(f, copy)) {
    assert.equal(status, 1);
    assert.deepEqual(calls, [`-u ${helperOf(copy)}`, `-u ${copy}`, `-f ${f.installed}`]);
  }
});

test("a folder that holds more than one run's scratch copies is refused before anything looks inside", () => {
  const f = fixture();
  const home = join(f.dir, "home");
  f.app(join(home, "ardia-scratch/someone/Ardia.app"));
  const bin = join(f.dir, "bin");
  mkdirSync(bin);
  const searched = join(f.dir, "searched");
  writeFileSync(join(bin, "find"), `#!/bin/sh\necho "$*" >> ${JSON.stringify(searched)}\n`, { mode: 0o755 });
  for (const shared of ["/", "//", `${home}/`, f.dir, join(f.dir, "Installed"), join(home, "ardia-scratch"), "/tmp", tmpdir()]) {
    const [shell, node] = bothWays(f, shared, { PATH: `${bin}:${process.env.PATH}` });
    assert.equal(shell.status, 1, shared);
    assert.match(shell.stderr, /more than one scratch folder/);
    assert.equal(existsSync(searched), false, shared);
    assert.deepEqual([shell.calls, node.calls], [[`-f ${f.installed}`], [`-f ${f.installed}`]], shared);
  }
});

test("a helper that was never listed is no failure, any other answer is", () => {
  const f = fixture();
  const copy = f.app(join(f.dir, "scratch/Ardia.app"));
  for (const { status, calls } of bothWays(f, copy, { ARDIA_TEST_UNLISTED: "Helper.app" })) {
    assert.equal(status, 0);
    assert.ok(calls.includes(`-u ${copy}`));
  }
  for (const { status, calls } of bothWays(f, copy, { ARDIA_TEST_UNLISTED: "Helper.app", ARDIA_TEST_ANSWER: "-10822" })) {
    assert.equal(status, 1);
    assert.ok(calls.includes(`-u ${copy}`), "the copy itself still goes");
  }
});

const REAL = process.env.ARDIA_TEST_REAL_LSREGISTER === "1";

test("real macOS lists nothing of a forgotten copy and keeps every other entry", { skip: !REAL && "changes this Mac's real app list for a moment; set ARDIA_TEST_REAL_LSREGISTER=1 on a Mac" }, (t) => {
  const tool = lsregisterTool();
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "ac-real-ls-")));
  const bundle = (path, id) => {
    mkdirSync(join(path, "Contents/MacOS"), { recursive: true });
    writeFileSync(join(path, "Contents/MacOS/x"), "#!/bin/sh\n", { mode: 0o755 });
    writeFileSync(join(path, "Contents/Info.plist"), `<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.example.ardia-test.${id}</string><key>CFBundleExecutable</key><string>x</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>`);
    return path;
  };
  const withHelpers = (name) => {
    const app = bundle(join(dir, name, "Test.app"), name);
    return [app, bundle(join(app, "Contents/Frameworks/T.framework/Versions/1.2/Helpers/T Helper.app"), `${name}.helper`), bundle(join(app, "Contents/Frameworks/T.framework/Versions/1.2/Helpers/T Helper (Alerts).app"), `${name}.alerts`)];
  };
  const listed = () => spawnSync(tool, ["-dump"], { encoding: "utf8", maxBuffer: 1 << 30 }).stdout.split("\n").flatMap((line) => /^path: +(.*) \(0x[0-9a-f]+\)$/.exec(line)?.[1] ?? []);
  const mine = () => listed().filter((path) => path.startsWith(`${dir}/`)).sort();
  const [shellCopy, nodeCopy, installed] = ["shell", "node", "installed"].map(withHelpers);
  const all = [...shellCopy, ...nodeCopy, ...installed];
  t.after(() => {
    for (const path of all) spawnSync(tool, ["-u", path], { stdio: "ignore" });
    rmSync(dir, { recursive: true, force: true });
  });
  for (const path of all) assert.equal(spawnSync(tool, ["-f", path], { stdio: "ignore" }).status, 0);
  assert.deepEqual(mine(), [...all].sort());
  const others = () => listed().filter((path) => /ardia/i.test(path) && !path.startsWith(`${dir}/`)).sort();
  const before = others();
  const env = { ...process.env, ARDIA_INSTALLED_APP: installed[0] };
  const shell = spawnSync("bash", [helper, "forget", "--strict", join(dir, "shell")], { encoding: "utf8", env });
  assert.equal(shell.status, 0, shell.stderr);
  assert.deepEqual(mine(), [...nodeCopy, ...installed].sort());
  assert.equal(forgetAppsChecked([nodeCopy[0]], { installed: installed[0] }).ok, true);
  assert.deepEqual(mine(), [...installed].sort());
  assert.deepEqual(others(), before);
});

test("forget --strict exits non-zero when unregister or reclaim fails and forgetAppsChecked exposes failures", () => {
  const f = fixture();
  const copy = f.app(join(f.dir, "strict-work/Ardia.app"));
  const badUnreg = f.run(["forget", "--strict", join(f.dir, "strict-work")], { ARDIA_TEST_FAIL_UNREGISTER: "1" });
  assert.equal(badUnreg.status, 1);
  assert.match(badUnreg.stderr, /failed to unregister/);

  const badReg = f.run(["forget", "--strict", join(f.dir, "strict-work")], { ARDIA_TEST_FAIL_REGISTER: "1" });
  assert.equal(badReg.status, 1);
  assert.match(badReg.stderr, /failed to register/);

  const okStrict = f.run(["forget", "--strict", join(f.dir, "strict-work")]);
  assert.equal(okStrict.status, 0, okStrict.stderr);

  const failedExit = forgetAppsChecked([copy], {
    tool: f.tool,
    installed: f.installed,
    run: () => ({ status: 1 }),
  });
  assert.equal(failedExit.ok, false);
  assert.equal(failedExit.forgotten.length, 0);
  assert.deepEqual(failedExit.failures.map(({ path }) => path), [helperOf(copy), copy, f.installed]);

  const failedSignal = forgetAppsChecked([copy], {
    tool: f.tool,
    installed: f.installed,
    run: () => ({ status: null, signal: "SIGTERM" }),
  });
  assert.equal(failedSignal.ok, false);
  assert.match(failedSignal.failures[0].reason, /SIGTERM/);

  const failedError = forgetAppsChecked([copy], {
    tool: f.tool,
    installed: f.installed,
    run: () => ({ status: null, error: new Error("ETIMEDOUT") }),
  });
  assert.equal(failedError.ok, false);
  assert.match(failedError.failures[0].reason, /ETIMEDOUT/);

  const failedThrow = forgetAppsChecked([copy], {
    tool: f.tool,
    installed: f.installed,
    run: () => {
      throw new Error("boom");
    },
  });
  assert.equal(failedThrow.ok, false);
  assert.match(failedThrow.failures[0].reason, /boom/);
});

const DELETION = /\brm -rf "\$\{?(\w+)\}?"/g;
const COPY_INTO = /^\s*(?:ditto(?: -x -k)?|cp -c?R)\s+\S+\s+"\$\{?(\w+)\}?[/"]/;

function shellScripts() {
  const dirs = [".agents/skills/release/scripts", "scripts/release", "scripts/test-lab"];
  return dirs.flatMap((dir) => readdirSync(join(root, dir)).filter((name) => name.endsWith(".sh")).map((name) => join(dir, name)));
}

test("a script forgets every app copy it made before it deletes that copy, mid-run as well as at exit", () => {
  const late = [];
  for (const file of shellScripts()) {
    const lines = readFileSync(join(root, file), "utf8").split("\n");
    const copied = new Set(lines.map((line) => line.match(COPY_INTO)?.[1]).filter(Boolean));
    lines.forEach((line, index) => {
      for (const [, name] of line.matchAll(DELETION)) {
        if (!copied.has(name)) continue;
        const before = lines.slice(Math.max(0, index - 4), index + 1).join("\n");
        if (!before.includes(`ardia_ls_forget "$${name}"`)) late.push(`${file}:${index + 1} ${name}`);
      }
    });
  }
  assert.deepEqual(late, []);
});
