import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

export const GIB = 2 ** 30;
export const LIMITS = { maxBytes: 30 * GIB, maxAgeMs: 3 * 86_400_000, restMs: 3_600_000, floorBytes: 35 * GIB };
const RECORD = ".ardia-ci-artifact.json";
const PARTIAL = ".partial-";
const gib = (bytes) => `${(bytes / GIB).toFixed(1)} GiB`;

export const folderName = ({ run, name, id }) => `${run}-${name.replace(/[^A-Za-z0-9._-]/g, "_")}-${id}`;

const finalPath = (dir) => (path.basename(dir).startsWith(PARTIAL) ? path.join(path.dirname(dir), path.basename(dir).slice(PARTIAL.length)) : dir);

export function writeRecord(dir, artifact) {
  const { dev, ino } = fs.lstatSync(dir);
  fs.writeFileSync(path.join(dir, RECORD), `${JSON.stringify({ ...artifact, path: finalPath(dir), dev, ino }, null, 2)}\n`);
}

export function recordOf(root, dir) {
  try {
    const at = fs.lstatSync(dir);
    const file = path.join(dir, RECORD);
    if (!at.isDirectory() || path.dirname(dir) !== root) return null;
    const record = JSON.parse(fs.readFileSync(file, "utf8"));
    return record.path === finalPath(dir) && record.dev === at.dev && record.ino === at.ino ? { ...record, usedMs: fs.statSync(file).mtimeMs } : null;
  } catch {
    return null;
  }
}

function sizeOf(dir) {
  let bytes = 0;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const file = path.join(dir, entry.name);
    bytes += entry.isDirectory() ? sizeOf(file) : fs.lstatSync(file).blocks * 512;
  }
  return bytes;
}

export function inUse(dir) {
  const result = spawnSync("lsof", ["-t", "+D", dir], { encoding: "utf8", maxBuffer: 1 << 26 });
  return Boolean(result.error) || result.stdout.trim() !== "" || !(result.status === 0 || result.status === 1);
}

export function clean(root, { need = 0, skip = null, now = Date.now(), limits = LIMITS, busy = inUse, log = console.error } = {}) {
  const stored = [];
  for (const entry of fs.readdirSync(root, { withFileTypes: true })) {
    const dir = path.join(root, entry.name);
    if (entry.name === ".lock" || dir === skip) continue;
    const record = recordOf(root, dir);
    if (record) stored.push({ dir, record, bytes: sizeOf(dir), partial: entry.name.startsWith(PARTIAL) });
    else log(`fetch-ci: left ${dir} alone: fetch-ci has no record of storing it`);
  }
  stored.sort((a, b) => Number(b.partial) - Number(a.partial) || a.record.usedMs - b.record.usedMs);
  let total = stored.reduce((sum, item) => sum + item.bytes, 0);
  const removed = [];
  for (const { dir, record, bytes, partial } of stored) {
    const idle = now - record.usedMs;
    const why = partial ? "its download never finished" : idle > limits.maxAgeMs ? "nobody used it for 3 days" : total + need > limits.maxBytes ? "the oldest over the limit" : null;
    if (!why) continue;
    if (!partial && idle < limits.restMs) continue;
    if (busy(dir)) {
      log(`fetch-ci: kept ${dir}: it has open files`);
      continue;
    }
    if (!recordOf(root, dir)) continue;
    fs.rmSync(dir, { recursive: true });
    total -= bytes;
    removed.push(dir);
    log(`fetch-ci: removed ${dir} (${gib(bytes)}): ${why}`);
  }
  return { removed, total };
}

function unpackedBytes(zip) {
  const result = spawnSync("unzip", ["-Z", "-t", zip], { encoding: "utf8" });
  const bytes = /, (\d+) bytes uncompressed/.exec(result.stdout ?? "")?.[1];
  if (bytes === undefined) throw new Error("the download isn't a readable zip");
  return Number(bytes);
}

export const isAddress = (text) => /^https:\/\/[^\s"\\]+$/.test(text);

async function lineOf(reader) {
  let text = "";
  while (!text.includes("\n") && text.length < 65_536) {
    const { value, done } = await reader.next();
    if (done) break;
    text += value;
  }
  return text.split("\n")[0];
}

async function* download(address) {
  const curl = spawn("curl", ["--disable", "--silent", "--fail", "--proto", "=https", "--connect-timeout", "10", "--speed-limit", "10000", "--speed-time", "30", "--config", "-"], { stdio: ["pipe", "pipe", "ignore"] });
  const ended = new Promise((resolve) => curl.once("error", () => resolve("missing")).once("close", resolve));
  try {
    curl.stdin.on("error", () => {}).end(`url = "${address}"\n`);
    yield* curl.stdout;
    const code = await ended;
    if (code !== 0) throw new Error(`curl ended with ${code}`);
  } finally {
    curl.kill();
  }
}

async function receive(zip, artifact, chunks) {
  const hash = createHash("sha256");
  const out = fs.openSync(zip, "w");
  let received = 0;
  try {
    for await (const chunk of chunks) {
      received += chunk.length;
      if (received > artifact.bytes) throw new Error(`more than the ${artifact.bytes} bytes GitHub announced arrived`);
      hash.update(chunk);
      fs.writeFileSync(out, chunk);
    }
  } finally {
    fs.closeSync(out);
  }
  const digest = `sha256:${hash.digest("hex")}`;
  if (digest !== artifact.digest) throw new Error(`the download is damaged or cut off: ${received} of ${artifact.bytes} bytes, ${digest} instead of ${artifact.digest}`);
}

export async function store(root, artifact, input, { limits = LIMITS, free = (dir) => { const at = fs.statfsSync(dir); return Number(at.bavail) * Number(at.bsize); }, say = console.log, log = console.error, busy = inUse, now = Date.now } = {}) {
  const dir = path.join(root, folderName(artifact));
  const known = recordOf(root, dir);
  if (known?.digest === artifact.digest) {
    const at = new Date(now());
    fs.utimesSync(path.join(dir, RECORD), at, at);
    say(`HAVE ${path.join(dir, "files")}`);
    return dir;
  }
  if (fs.lstatSync(dir, { throwIfNoEntry: false })) throw new Error(`${dir} is there already, but fetch-ci has no matching record of it`);
  const partial = path.join(root, PARTIAL + folderName(artifact));
  const room = (need, skip) => {
    if (need > limits.maxBytes) throw new Error(`it needs ${gib(need)}, and the whole cache may take ${gib(limits.maxBytes)}`);
    const { total } = clean(root, { need, skip, limits, busy, log, now: now() });
    if (total + need > limits.maxBytes) throw new Error(`no room: ${gib(total)} stored, ${gib(need)} more needed, ${gib(limits.maxBytes)} allowed, and the rest is in use or was used in the last hour`);
    if (free(root) - need < limits.floorBytes) throw new Error(`only ${gib(free(root))} is free there, and ${gib(need)} more would go below ${gib(limits.floorBytes)}`);
  };
  room(2 * artifact.bytes);
  const reader = input[Symbol.asyncIterator]();
  fs.mkdirSync(partial);
  try {
    writeRecord(partial, artifact);
    const zip = path.join(partial, "download.zip");
    say("ADDRESS");
    const address = await lineOf(reader);
    let stored = false;
    if (isAddress(address)) {
      try {
        await receive(zip, artifact, download(address));
        stored = true;
      } catch (error) {
        log(`fetch-ci: the direct download failed: ${error.message}`);
      }
    }
    if (!stored) {
      say("SEND");
      await receive(zip, artifact, { [Symbol.asyncIterator]: () => reader });
    }
    room(unpackedBytes(zip), partial);
    const files = path.join(partial, "files");
    fs.mkdirSync(files);
    const result = spawnSync("unzip", ["-qq", zip, "-d", files], { encoding: "utf8" });
    if (result.status !== 0) throw new Error(`unzip failed: ${(result.stderr || result.error?.message || "").trim()}`);
    fs.rmSync(zip);
    writeRecord(partial, artifact);
    fs.renameSync(partial, dir);
  } catch (error) {
    if (fs.existsSync(partial)) fs.rmSync(partial, { recursive: true });
    throw error;
  } finally {
    await reader.return?.();
  }
  clean(root, { limits, busy, log, now: now() });
  say(`HAVE ${path.join(dir, "files")}`);
  return dir;
}

export async function main(request) {
  const { root, artifact } = JSON.parse(Buffer.from(request, "base64").toString("utf8"));
  const real = fs.realpathSync(root.replace(/^~(?=\/)/, process.env.HOME));
  try {
    if (artifact) await store(real, artifact, process.stdin);
    else console.log(`${clean(real).removed.length} removed`);
  } catch (error) {
    console.error(`fetch-ci: ${error.message}`);
    process.exitCode = 1;
  }
}
