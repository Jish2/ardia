import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { displayLaunch, seedSession, unpackPackage } from "../scripts/linux/smoke-gpui.mjs";
import { listen, PARTS } from "./listen.mjs";
import { serve } from "./page.mjs";
import { Program } from "./socket.mjs";
import { record, withSends } from "./traces.mjs";

const [pkg, out] = process.argv.slice(2);
mkdirSync(out, { recursive: true });
const layout = unpackPackage(pkg, mkdtempSync(join(tmpdir(), "proof-app-")));
const data = mkdtempSync(join(tmpdir(), "proof-data-"));
seedSession(data);
const { server, at, seen } = await serve();
const { command, args, env } = displayLaunch({}, layout.launcher, { ...process.env, ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: data });
const app = spawn(command, args, { cwd: layout.runtime, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
let log = "";
let ended = null;
for (const stream of [app.stdout, app.stderr]) stream.on("data", (chunk) => (log += chunk));
app.on("exit", (code, signal) => (ended = code ?? signal));
const path = join(data, "ArdiaControl.sock");
const result = { traces: [] };
try {
  let driver = null;
  for (const over = Date.now() + 90_000; !driver; await sleep(100)) {
    if (ended !== null || Date.now() > over) throw new Error(`Ardia never answered (exit ${ended})`);
    const program = await Program.connect(path).catch(() => null);
    const status = await program?.ask("status").catch(() => null);
    if (status?.started && status.windows >= 1) driver = program;
  }
  const from = Date.now();
  let adBlocker = null;
  while (!(adBlocker?.ready && adBlocker.networkFilters > 0) && Date.now() - from < 60_000) {
    ({ adBlocker } = await driver.ask("features.status"));
    await sleep(200);
  }
  result.blocker = { ready: adBlocker.ready, filters: adBlocker.networkFilters, afterMs: Date.now() - from };
  console.log("BLOCKER", JSON.stringify(result.blocker));
  const { browsing, inspecting } = PARTS;
  result.listeners = await listen(path, at, driver, { browsing, inspecting });
  const recorder = await Program.connect(path);
  result.traces = await record(driver, recorder, at, seen);
  await driver.ask("quit").catch(() => {});
  for (const over = Date.now() + 20_000; ended === null && Date.now() < over; ) await sleep(50);
} catch (problem) {
  result.problem = String(problem?.stack ?? problem);
  console.error(result.problem, log.slice(-3_000));
} finally {
  if (ended === null) process.kill(-app.pid, "SIGKILL");
  server.close();
  server.closeAllConnections();
}
const proof = join(data, "proof.jsonl");
result.measured = existsSync(proof) ? readFileSync(proof, "utf8").trim().split("\n").filter(Boolean).map((line) => JSON.parse(line)) : [];
const answered = result.traces.filter((trace) => !trace.problem);
for (const [n, { trace }] of result.measured.filter((line) => line.trace).entries()) Object.assign(answered[n] ?? {}, { entries: trace.entries, kinds: trace.kinds, requests: trace.kinds.ResourceSendRequest ?? 0, deliverMs: trace.deliverMs, main: trace.main, starts: trace.starts });
withSends(result.traces, result.measured);
for (const { kinds, starts, ...trace } of result.traces) console.log("DETAIL", JSON.stringify(trace));
const peaks = new Map(result.measured.filter((line) => line.waiting).map(({ waiting }) => [waiting.connection, waiting]));
for (const peak of peaks.values()) console.log("PEAK", JSON.stringify(peak));
for (const line of result.measured.filter((line) => line.read || line.bus)) console.log("READ", JSON.stringify(line));
for (const [name, { quick, pause, problem, stops }] of Object.entries(result.listeners ?? {})) console.log("PART", name, JSON.stringify({ problem, stops, pause, connection: quick?.connection, received: quick?.received }));
writeFileSync(join(out, "result.json"), JSON.stringify(result));
writeFileSync(join(out, "app.log"), log);
process.exit(result.problem ? 1 : 0);
