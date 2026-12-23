import { readFileSync } from "node:fs";
import { unusable } from "./traces.mjs";

const LONG = 20_000;
const T95 = [12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262];
const ALLOWED = 0.02;
const PER_EVENT_MS = 0.05;
const mean = (list) => list.reduce((sum, n) => sum + n, 0) / list.length;
export const middle = (list) => {
  const sorted = [...list].sort((a, b) => a - b);
  const half = sorted.length >> 1;
  return sorted.length % 2 ? sorted[half] : (sorted[half - 1] + sorted[half]) / 2;
};

export function range(list) {
  const at = mean(list);
  const spread = Math.sqrt(list.reduce((sum, n) => sum + (n - at) ** 2, 0) / (list.length - 1));
  const half = (T95[list.length - 2] * spread) / Math.sqrt(list.length);
  return { at, low: at - half, high: at + half };
}

const KINDS = {
  "later 5 s traces": (trace, n) => n > 0 && trace.durationMs < LONG,
  "20 s traces": (trace) => trace.durationMs === LONG,
};
const VALUES = { "the whole call": (trace) => trace.tookMs, "delivery after Tracing.end": (trace) => trace.deliverMs };

export function timing({ old, plain }) {
  const lines = [];
  const say = (result, what) => lines.push(`${result.padEnd(10)}  timing, ${what}`);
  const check = (good, what) => say(good ? "PASS" : "FAIL", what);
  const builds = Object.entries({ old, plain });

  for (const [name, runs] of builds) {
    const broken = runs.flatMap((run, index) => [run.problem, ...run.traces.map((trace) => trace.problem)].filter(Boolean).map((problem) => `launch ${index + 1}: ${problem.split("\n")[0]}`));
    const says = `${name}: ${broken.length} sends or traces broke${broken.length ? ` (${broken.join("; ")})` : ""}`;
    if (name === "plain") check(broken.length === 0, says);
    else say("INFO", says);
    const first = runs.map((run) => run.traces[0]).map((trace) => (trace && !unusable(trace) ? trace.tookMs : "none"));
    say("INFO", `${name}: the first trace of each launch took ${first.join(", ")} ms`);
    for (const [index, { listeners = {} }] of runs.entries()) {
      for (const [part, { problem, stops, quick, brief }] of Object.entries(listeners)) {
        if (problem) say("INFO", `${name} launch ${index + 1}, ${part}: it didn't finish (${problem})`);
        else if (quick.dropped || brief.dropped || quick.received !== brief.received) (name === "plain" ? check : say)(name === "plain" ? false : "INFO", `${name} launch ${index + 1}, ${part}: ${quick.received} and ${brief.received} events, ${quick.dropped} and ${brief.dropped} dropped`);
        if (stops?.length) say("INFO", `${name} launch ${index + 1}, ${part}: timers stopped, in order: ${stops.join(" | ")}`);
      }
    }
  }

  const later = (runs) => runs.flatMap((run, index) => run.traces.map((trace, n) => ({ ...trace, launch: index + 1, n })).filter((trace) => KINDS["later 5 s traces"](trace, trace.n) && Number.isFinite(trace.tookMs)));
  const usual = later(old).length ? middle(later(old).map((trace) => trace.tookMs)) : null;
  const slow = Object.fromEntries(builds.map(([name, runs]) => [name, later(runs).filter((trace) => trace.tookMs > usual * 1.5)]));
  if (usual === null) check(false, "slow traces: the old build has none to compare with");
  else check(slow.plain.length - slow.old.length < 2, `slow traces, over 1.5 times old's middle of ${usual} ms: ${slow.old.length} of ${later(old).length} by old, ${slow.plain.length} of ${later(plain).length} by plain`);
  const tell = ({ tookMs, firstRequestMs, loadedMs, startMs, endMs, deliverMs, main, machine, entries, launch, n }) => `launch ${launch}, trace ${n + 1}: ${JSON.stringify({ tookMs, firstRequestMs, loadedMs, startMs, endMs, deliverMs, mostHeld: main?.mostHeld, entries, machine })}`;
  for (const [name, traces] of Object.entries(slow)) {
    for (const trace of traces) say("INFO", `${name}, slow ${tell(trace)}`);
    const typical = later(name === "old" ? old : plain).filter((trace) => !traces.includes(trace)).sort((a, b) => a.tookMs - b.tookMs);
    if (typical.length) say("INFO", `${name}, a usual one, ${tell(typical[typical.length >> 1])}`);
  }

  for (const [kind, belongs] of Object.entries(KINDS)) {
    const usable = (run) => (run?.traces ?? []).filter((trace, n) => belongs(trace, n) && !unusable(trace));
    const counts = builds.map(([name, runs]) => [name, runs.flatMap(usable).length]);
    for (const [name, count] of counts) check(count >= 6, `${kind}: ${count} valid by ${name}, 6 needed`);
    const pairs = old.map((run, index) => [usable(run), usable(plain[index])]).filter(([a, b]) => a.length && b.length);
    if (pairs.length < 3) {
      check(false, `${kind}: ${pairs.length} pairs of launches to compare, 3 needed`);
      continue;
    }
    const call = mean(pairs.map(([a]) => mean(a.map(VALUES["the whole call"]))));
    for (const [what, value] of Object.entries(VALUES)) {
      const differences = pairs.map(([a, b]) => mean(b.map(value)) - mean(a.map(value)));
      const { at, low, high } = range(differences);
      const allowed = call * ALLOWED;
      const result = low > 0 && at > allowed ? "FAIL" : high <= allowed ? "PASS" : "CAN'T TELL";
      say(result, `${kind}, ${what}: plain is ${at.toFixed(0)} ms slower per pair, 95% range ${low.toFixed(0)} to ${high.toFixed(0)} ms, 2% of the call is ${allowed.toFixed(0)} ms (pairs: ${differences.map((n) => n.toFixed(0)).join(", ")})`);
    }
  }

  const cost = {};
  for (const [name, runs] of builds) {
    const mains = runs.flatMap((run) => run.traces.filter((trace) => !unusable(trace) && trace.main?.routed).map((trace) => trace.main));
    const sum = (key) => mains.reduce((total, main) => total + (main[key] ?? 0), 0);
    const most = (key) => (Math.max(0, ...mains.map((main) => main[key] ?? 0)) / 1_000).toFixed(1);
    if (!mains.length) continue;
    const per = (key) => sum(key) / sum("routed") / 1_000;
    cost[name] = per("routeUs") + per("absorbUs") + per("spawnUs");
    say("INFO", `${name}: main-thread time per event ${cost[name].toFixed(3)} ms (route ${per("routeUs").toFixed(3)}, absorb ${per("absorbUs").toFixed(3)}, starting the worker ${per("spawnUs").toFixed(3)}), over ${sum("routed")} events`);
    say("INFO", `${name}: longest single block: route ${most("longestRouteUs")} ms, absorb ${most("longestAbsorbUs")} ms, starting the worker ${most("longestSpawnUs")} ms; longest main-thread wait ${most("longestWaitUs")} ms; at most ${Math.max(0, ...mains.map((main) => main.mostHeld ?? 0))} events held`);
  }
  const both = Number.isFinite(cost.old) && Number.isFinite(cost.plain);
  check(both && cost.plain - cost.old <= PER_EVENT_MS, `main-thread time per event: ${both ? `plain costs ${(cost.plain - cost.old).toFixed(3)} ms more, ${PER_EVENT_MS} allowed` : "not measured in both builds"}`);
  return lines;
}

export const outcome = (lines) => (lines.some((line) => line.startsWith("FAIL")) ? 1 : lines.some((line) => line.startsWith("CAN'T TELL")) ? 2 : 0);

if (process.argv[1]?.endsWith("timing.mjs")) {
  const [old, plain] = process.argv.slice(2).map((list) => list.split(",").map((file) => JSON.parse(readFileSync(file, "utf8"))));
  const lines = timing({ old, plain });
  console.log(lines.join("\n"));
  process.exit(outcome(lines));
}
