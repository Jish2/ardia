import { existsSync, readFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";

export const WEIGHTS = [120, 60, 30];
export const LENGTHS = [5_000, 5_000, 5_000, 5_000, 20_000, 20_000];
const EXTRA = 2;

function machine() {
  if (!existsSync("/proc/stat")) return null;
  const read = (name) => readFileSync(`/proc/${name}`, "utf8");
  const ticks = read("stat").split("\n")[0].split(/\s+/).slice(1, 9).map(Number);
  return { load: Number(read("loadavg").split(" ")[0]), all: ticks.reduce((sum, n) => sum + n, 0), idle: ticks[3] + ticks[4], steal: ticks[7], freeMib: Math.round(Number(/MemAvailable:\s+(\d+)/.exec(read("meminfo"))?.[1]) / 1024) };
}

function busy(from, to) {
  if (!from || !to) return null;
  const share = (part) => Math.round((part / Math.max(1, to.all - from.all)) * 100);
  return { loadBefore: from.load, loadAfter: to.load, busyPercent: 100 - share(to.idle - from.idle), stealPercent: share(to.steal - from.steal), freeMib: to.freeMib };
}

export function withSends(traces, measured) {
  const groups = [];
  for (const { send } of measured) {
    if (!send) continue;
    if (send.method === "Tracing.start") groups.push({ startMs: send.ms });
    else if (send.method === "Tracing.end" && groups.length) groups.at(-1).endMs = send.ms;
  }
  for (const [n, trace] of traces.filter((trace) => trace.asked).entries()) Object.assign(trace, groups[n]);
  return traces;
}

export function unusable({ problem, complete, counts, requests = counts?.requests ?? 0, entries = counts?.events ?? 0 }) {
  if (problem) return problem;
  if (!complete) return "it didn't finish in time";
  if (requests < 150) return `the page didn't load in it (${requests} requests)`;
  if (entries <= 1_000) return `it has only ${entries} entries`;
  return null;
}

async function rest(driver, tab, url, seen) {
  for (const over = Date.now() + 30_000; ; await sleep(100)) {
    const row = (await driver.ask("list_tabs")).find(({ id }) => id === tab);
    if (row?.url === url && !row.loading && Date.now() - seen().last > 1_000) return;
    if (Date.now() > over) throw new Error(`the small page never came to rest (${JSON.stringify({ url: row?.url, loading: row?.loading })})`);
  }
}

export async function record(driver, recorder, at, seen) {
  const traces = [];
  let tab = null;
  let weight = 0;
  for (let n = 0; n < LENGTHS.length || (n < LENGTHS.length + EXTRA && !traces.some((trace) => !unusable(trace))); n++) {
    const durationMs = LENGTHS[n] ?? LENGTHS[0];
    const articles = WEIGHTS[weight];
    const small = `${at}/small/rest-${n}`;
    const trace = { durationMs, articles, fresh: tab === null };
    let started = null;
    const before = machine();
    try {
      if (tab === null) ({ tab } = await driver.ask("new_tab", { url: small }));
      else await driver.ask("tabs.navigate", { tab, url: small });
      await rest(driver, tab, small, seen);
      const count = seen().count;
      started = Date.now();
      trace.asked = true;
      const tracing = recorder.ask("devtools.perfTrace", { tab, durationMs }, 110_000);
      tracing.catch(() => {});
      await sleep(400);
      trace.navigated = Date.now();
      await driver.ask("tabs.navigate", { tab, url: `${at}/heavy/trace-${n}?articles=${articles}` });
      const answer = await tracing;
      const { counts, truncated, complete } = answer;
      Object.assign(trace, { counts, truncated, complete, ...("eventsDropped" in answer && { eventsDropped: answer.eventsDropped }) });
      Object.assign(trace, { tookMs: Date.now() - started, served: seen().count - count });
    } catch (problem) {
      trace.problem = String(problem?.message ?? problem);
      if (started) trace.brokeAfterMs = Date.now() - started;
    }
    const page = seen().pages?.[`trace-${n}`];
    Object.assign(trace, { firstRequestMs: page ? page.first - trace.navigated : null, loadedMs: page?.loaded ? page.loaded - trace.navigated : null, machine: busy(before, machine()) });
    delete trace.navigated;
    traces.push(trace);
    console.log("TRACE", JSON.stringify(trace));
    if (trace.complete) continue;
    if (!trace.problem) weight = Math.min(weight + 1, WEIGHTS.length - 1);
    if (tab !== null) await driver.ask("close_tab", { tab }).catch(() => {});
    tab = null;
  }
  return traces;
}
