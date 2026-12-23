import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { Readable } from "node:stream";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { LIMITS, clean, folderName, inUse, recordOf, store, writeRecord } from "./fetch-ci-store.mjs";

const script = fileURLToPath(new URL("./fetch-ci", import.meta.url));
const scratch = () => fs.realpathSync(fs.mkdtempSync(path.join(tmpdir(), "fetch-ci-test-")));
const HOUR = 3_600_000;
const now = Date.now();
const quiet = { log() {}, busy: () => false };
const roomy = { free: () => 500 * 2 ** 30 };

function put(root, id, { hours = 5, kib = 64, name = "app" } = {}) {
  const artifact = { run: "77", name, id, digest: `sha256:${id}`, bytes: 10 };
  const dir = path.join(root, folderName(artifact));
  fs.mkdirSync(path.join(dir, "files"), { recursive: true });
  fs.writeFileSync(path.join(dir, "files/data"), Buffer.alloc(kib * 1024, 1));
  writeRecord(dir, artifact);
  const at = new Date(now - hours * HOUR);
  fs.utimesSync(path.join(dir, ".ardia-ci-artifact.json"), at, at);
  return dir;
}

function zipped(files = { "Ardia.app/Contents/Info.plist": "plist", "notes.txt": "hello" }) {
  const dir = scratch();
  for (const [name, text] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), text);
  }
  assert.equal(spawnSync("zip", ["-qry", "out.zip", "."], { cwd: dir }).status, 0);
  const data = fs.readFileSync(path.join(dir, "out.zip"));
  return { data, artifact: { run: "51", name: "mac app/arm64", id: 9, bytes: data.length, digest: `sha256:${createHash("sha256").update(data).digest("hex")}` } };
}

const chunks = (data) => Readable.from([Buffer.from("\n"), data.subarray(0, 40), data.subarray(40)]);

test("the clean-up removes what nobody used for 3 days and what is over the size limit, oldest first", () => {
  const root = scratch();
  const old = put(root, 1, { hours: 73 });
  const second = put(root, 2, { hours: 40 });
  const third = put(root, 3, { hours: 20 });
  const fresh = put(root, 4, { hours: 0.5 });
  assert.deepEqual(clean(root, { ...quiet, now }).removed, [old]);
  const limits = { ...LIMITS, maxBytes: 150 * 1024 };
  assert.deepEqual(clean(root, { ...quiet, now, limits }).removed, [second]);
  assert.deepEqual(clean(root, { ...quiet, now, limits, need: 150 * 1024 }).removed, [third]);
  assert.ok(fs.existsSync(fresh));
});

test("the clean-up never touches anything it can't prove it stored itself", () => {
  const root = scratch();
  const outside = scratch();
  const precious = path.join(outside, "77-app-9");
  fs.mkdirSync(precious);
  fs.writeFileSync(path.join(precious, "work.txt"), "mine");
  writeRecord(precious, { run: "77", name: "app", id: 9 });
  const foreign = path.join(root, "film");
  fs.mkdirSync(foreign);
  fs.writeFileSync(path.join(root, "notes.md"), "mine");
  fs.symlinkSync(precious, path.join(root, "77-app-9"));
  const original = put(root, 1, { hours: 1 });
  const copied = path.join(root, "77-app-2");
  fs.cpSync(original, copied, { recursive: true });
  const replaced = put(root, 3, { hours: 90 });
  const record = fs.readFileSync(path.join(replaced, ".ardia-ci-artifact.json"));
  fs.renameSync(replaced, path.join(outside, "moved"));
  fs.mkdirSync(replaced);
  fs.writeFileSync(path.join(replaced, ".ardia-ci-artifact.json"), record);
  const renamed = path.join(root, "keep this one");
  fs.renameSync(put(root, 5, { hours: 90 }), renamed);
  const linkedRecord = path.join(root, "77-app-4");
  fs.mkdirSync(linkedRecord);
  fs.symlinkSync(path.join(original, ".ardia-ci-artifact.json"), path.join(linkedRecord, ".ardia-ci-artifact.json"));
  const before = fs.readdirSync(root).sort();
  const said = [];
  const result = clean(root, { now: now + 1000 * HOUR, busy: () => false, log: (line) => said.push(line), limits: { ...LIMITS, maxBytes: 0 } });
  assert.deepEqual(result.removed, [original]);
  assert.deepEqual(fs.readdirSync(root).sort(), before.filter((name) => name !== path.basename(original)));
  assert.equal(fs.readFileSync(path.join(precious, "work.txt"), "utf8"), "mine");
  assert.equal(said.filter((line) => line.includes("left ")).length, 7);
});

test("a link inside a stored artifact goes without what it points to", () => {
  const root = scratch();
  const outside = path.join(scratch(), "keep");
  fs.mkdirSync(outside);
  fs.writeFileSync(path.join(outside, "work.txt"), "mine");
  const dir = put(root, 1, { hours: 80 });
  fs.symlinkSync(outside, path.join(dir, "files/link"));
  assert.deepEqual(clean(root, { ...quiet, now }).removed, [dir]);
  assert.equal(fs.readFileSync(path.join(outside, "work.txt"), "utf8"), "mine");
});

test("an artifact with an open file stays", { timeout: 20_000 }, async (t) => {
  const root = scratch();
  const dir = put(root, 1, { hours: 80 });
  const reader = spawn("tail", ["-f", path.join(dir, "files/data")], { stdio: ["ignore", "pipe", "ignore"] });
  t.after(() => reader.kill());
  await new Promise((resolve) => reader.stdout.once("data", resolve));
  assert.deepEqual(clean(root, { now, log() {} }).removed, []);
  reader.kill();
  await new Promise((resolve) => reader.once("close", resolve));
  assert.equal(inUse(dir), false);
  assert.deepEqual(clean(root, { now, log() {} }).removed, [dir]);
});

test("a download is checked, unpacked once and found again under its run and name", async () => {
  const root = scratch();
  const { data, artifact } = zipped();
  const said = [];
  const dir = await store(root, artifact, chunks(data), { ...quiet, ...roomy, say: (line) => said.push(line) });
  assert.equal(path.basename(dir), "51-mac_app_arm64-9");
  assert.equal(fs.readFileSync(path.join(dir, "files/notes.txt"), "utf8"), "hello");
  assert.equal(recordOf(root, dir).name, "mac app/arm64");
  assert.deepEqual(fs.readdirSync(dir).sort(), [".ardia-ci-artifact.json", "files"]);
  await store(root, artifact, null, { ...quiet, ...roomy, say: (line) => said.push(line) });
  assert.deepEqual(said, ["ADDRESS", "SEND", `HAVE ${dir}/files`, `HAVE ${dir}/files`]);
});

test("a cut-off or damaged download leaves nothing behind", async () => {
  const { data, artifact } = zipped();
  const damaged = Buffer.from(data);
  damaged[50] ^= 1;
  for (const [sent, why] of [[data.subarray(0, 60), /cut off/], [damaged, /damaged/], [Buffer.concat([data, data]), /more than/]]) {
    const root = scratch();
    await assert.rejects(store(root, artifact, chunks(sent), { ...quiet, ...roomy, say() {} }), why);
    assert.deepEqual(fs.readdirSync(root), []);
  }
});

test("a crashed download is cleared by the next one", async () => {
  const root = scratch();
  const { data, artifact } = zipped();
  const partial = path.join(root, `.partial-${folderName(artifact)}`);
  fs.mkdirSync(partial);
  writeRecord(partial, artifact);
  fs.writeFileSync(path.join(partial, "download.zip"), "half");
  const dir = await store(root, artifact, chunks(data), { ...quiet, ...roomy, say() {} });
  assert.deepEqual(fs.readdirSync(root), [path.basename(dir)]);
});

test("nothing is fetched into a full Mac or past the limit", async () => {
  const { data, artifact } = zipped();
  const root = scratch();
  const say = () => assert.fail("nothing may be asked for or sent");
  await assert.rejects(store(root, artifact, chunks(data), { ...quiet, free: () => 35 * 2 ** 30, say }), /would go below 35.0 GiB/);
  const used = put(root, 1, { hours: 0.2 });
  await assert.rejects(store(root, artifact, chunks(data), { ...quiet, ...roomy, say, limits: { ...LIMITS, maxBytes: 65 * 1024 } }), /no room/);
  assert.ok(fs.existsSync(used));
});

test("the size limit counts what an artifact takes unpacked", async () => {
  const { data, artifact } = zipped({ "zeros.bin": Buffer.alloc(1 << 20) });
  const limits = { ...LIMITS, maxBytes: 64 * 1024 };
  const root = scratch();
  const small = put(root, 1, { hours: 2, kib: 4 });
  await assert.rejects(store(root, artifact, chunks(data), { ...quiet, ...roomy, say() {}, limits }), /the whole cache may take/);
  assert.deepEqual(fs.readdirSync(root), [path.basename(small)]);
  const older = put(root, 2, { hours: 5, kib: 512 });
  const dir = await store(root, artifact, chunks(data), { ...quiet, ...roomy, say() {}, limits: { ...LIMITS, maxBytes: 1.2 * 2 ** 20 } });
  assert.ok(!fs.existsSync(older));
  assert.deepEqual(fs.readdirSync(root).sort(), [path.basename(small), path.basename(dir)].sort());
});

const locks = { skip: spawnSync("sh", ["-c", "command -v lockf || command -v flock"]).status !== 0 && "needs lockf or flock" };
const ADDRESS = "https://store.example/zip?sig=SIGNATURE-7f3a";
const TOKEN = "gho_LOGIN5c1d";

function twoMacs({ curl = "exit 7" } = {}) {
  const { data, artifact } = zipped();
  const dir = scratch();
  const home = path.join(dir, "home");
  const bin = path.join(dir, "bin");
  fs.mkdirSync(home);
  fs.mkdirSync(bin);
  fs.writeFileSync(path.join(dir, "zip"), data);
  const zip = "https://api.github.com/repos/o/r/actions/artifacts/9/zip";
  const listed = (digest, from = zip) => fs.writeFileSync(path.join(dir, "list"), JSON.stringify({ artifacts: [{ id: 9, name: artifact.name, digest, size_in_bytes: data.length, expired: false, archive_download_url: from }] }));
  const tools = {
    gh: `echo "gh $*" >> ${dir}/calls\ncase "$2" in token) echo "$TEST_TOKEN" ;; */zip) cat ${dir}/zip ;; *) cat ${dir}/list ;; esac`,
    ssh: `echo "ssh $*" >> ${dir}/calls\nwhile [ "$1" = -o ]; do shift 2; done\nshift\nHOME=${home} exec sh -c "$*"`,
    curl: `echo "curl $*" >> ${dir}/calls\nasked=$(cat)\ncase "$asked" in\n  *"${zip}"*"Bearer $TEST_TOKEN"*) printf %s "$TEST_ADDRESS" ;;\n  *"\\"$TEST_ADDRESS\\""*) ${curl} ;;\n  *) exit 3 ;;\nesac`,
  };
  for (const [name, text] of Object.entries(tools)) fs.writeFileSync(path.join(bin, name), `#!/bin/sh\n${text}\n`, { mode: 0o755 });
  const env = { ...process.env, PATH: `${bin}:${path.dirname(process.execPath)}:${process.env.PATH}`, AC_RUN_HOSTS: "mini9 mini8", TEST_TOKEN: TOKEN, TEST_ADDRESS: ADDRESS };
  listed(artifact.digest);
  return {
    dir, artifact, listed,
    run: (...args) => spawnSync(script, args, { encoding: "utf8", env, timeout: 30_000 }),
    calls: () => fs.readFileSync(path.join(dir, "calls"), "utf8"),
    files: path.join(home, ".cache/ardia-ci-artifacts/51-mac_app_arm64-9/files"),
    enough: Number(fs.statfsSync(home).bavail) * Number(fs.statfsSync(home).bsize) > 36 * 2 ** 30,
  };
}

const relayed = (calls) => (calls.match(/^gh api .*\/zip$/gm) ?? []).length;

function everythingUnder(dir) {
  return fs.readdirSync(dir, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile()).map((entry) => fs.readFileSync(path.join(entry.parentPath, entry.name), "latin1")).join("\n");
}

test("the other Mac downloads directly, and only standard input ever carries the address or the login", locks, () => {
  const macs = twoMacs({ curl: 'cat "$(dirname "$0")/../zip"' });
  const got = macs.run("51/mac app/arm64");
  if (!macs.enough) return assert.match(got.stderr, /would go below 35.0 GiB/);
  assert.equal(got.status, 0, got.stderr);
  assert.equal(got.stdout, `mini9:${macs.files}\n`);
  assert.equal(fs.readFileSync(path.join(macs.files, "notes.txt"), "utf8"), "hello");
  assert.equal(relayed(macs.calls()), 0);
  assert.equal(macs.calls().match(/^curl --disable .*--config -$/gm).length, 2);
  const sent = [...macs.calls().matchAll(/[A-Za-z0-9+/=]{40,}/g)].map(([text]) => Buffer.from(text, "base64").toString("latin1"));
  for (const secret of ["SIGNATURE", "LOGIN5c1d"]) {
    for (const [where, text] of Object.entries({ output: got.stdout + got.stderr, "arguments or files": everythingUnder(macs.dir), "the program sent": sent.join("\n") })) assert.ok(!text.includes(secret), `${secret} in ${where}`);
  }
});

for (const [what, curl, why] of [
  ["refused", "exit 22", /direct download failed: curl ended with 22/],
  ["cut off", 'head -c 60 "$(dirname "$0")/../zip"; exit 18', /direct download failed: curl ended with 18/],
  ["damaged", "echo something else", /direct download failed: the download is damaged/],
  ["too long", 'cat "$(dirname "$0")/../zip" "$(dirname "$0")/../zip"', /direct download failed: more than/],
]) {
  test(`a ${what} direct download comes through the asking Mac instead`, locks, () => {
    const macs = twoMacs({ curl });
    const got = macs.run("51/mac app/arm64");
    if (!macs.enough) return assert.match(got.stderr, /would go below 35.0 GiB/);
    assert.equal(got.status, 0, got.stderr);
    assert.match(got.stderr, why);
    assert.equal(relayed(macs.calls()), 1);
    assert.equal(fs.readFileSync(path.join(macs.files, "notes.txt"), "utf8"), "hello");
    assert.ok(!(got.stdout + got.stderr + everythingUnder(macs.dir)).includes("SIGNATURE"));
  });
}

test("the login goes to GitHub's API only", locks, () => {
  const macs = twoMacs();
  macs.listed(macs.artifact.digest, "https://api.github.com.example/repos/o/r/actions/artifacts/9/zip");
  const got = macs.run("51/mac app/arm64");
  if (!macs.enough) return assert.match(got.stderr, /would go below 35.0 GiB/);
  assert.equal(got.status, 0, got.stderr);
  assert.ok(!/^curl|auth token/m.test(macs.calls()));
  assert.equal(relayed(macs.calls()), 1);
});

test("a failure after a direct download ends the command", locks, () => {
  const macs = twoMacs({ curl: 'cat "$(dirname "$0")/../zip"' });
  fs.writeFileSync(path.join(macs.dir, "bin/unzip"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
  const got = macs.run("51/mac app/arm64");
  assert.equal(got.status, 1, got.stderr);
  assert.match(got.stderr, macs.enough ? /isn't a readable zip/ : /would go below 35.0 GiB/);
});

test("the command streams from gh through ssh to the other Mac", locks, () => {
  const { listed, run, calls, files, enough } = twoMacs();
  const first = run("51/mac app/arm64");
  if (!enough) {
    assert.match(first.stderr, /would go below 35.0 GiB/);
    return;
  }
  assert.equal(first.status, 0, first.stderr);
  assert.equal(first.stdout, `mini9:${files}\n`);
  assert.equal(fs.readFileSync(path.join(files, "notes.txt"), "utf8"), "hello");
  const again = run("51/mac app/arm64", "--host", "mini8");
  assert.equal(again.stdout, `mini8:${files}\n`);
  assert.equal(relayed(calls()), 1);
  assert.match(run("--clean").stdout, /^0 removed$/m);
  listed(`sha256:${"0".repeat(64)}`);
  const refused = run("51/mac app/arm64");
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /no matching record|nothing was stored/);
  assert.equal(run("51").status, 64);
  assert.equal(run("51/x", "--host", "-oProxyCommand=x").status, 64);
});
