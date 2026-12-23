import { readFileSync } from "node:fs";
import { unusable } from "./traces.mjs";

const MIB = 1024 * 1024;
export const LISTENER = { bytes: 32 * MIB, events: 4_096 };
export const INSPECTION = { bytes: 64 * MIB, events: 20_000 };
const share = (part, whole) => `${((part / whole) * 100).toFixed(1)}%`;
const mib = (bytes) => `${(bytes / MIB).toFixed(2)} MiB`;
const tally = (items) => items.reduce((all, item) => all.set(item, (all.get(item) ?? 0) + 1), new Map());
const lacking = (from, to) => [...tally(from)].filter(([item, n]) => (tally(to).get(item) ?? 0) < n).map(([item, n]) => `${item} (${tally(to).get(item) ?? 0} of ${n})`);
const some = (list) => (list.length ? `: ${list.slice(0, 5).join(", ")}${list.length > 5 ? `, and ${list.length - 5} more` : ""}` : "");
const loads = /^tab\.(closed|navigated) \/(small|heavy)\//;

export function verdict(olds, news) {
  const lines = [];
  const check = (good, what) => lines.push(`${good ? "PASS" : "FAIL"}  ${what}`);
  const info = (what) => lines.push(`INFO  ${what}`);
  const room = (what, limit, { bytes, events }, thirdOfBytes) => {
    info(`${what}: at most ${mib(bytes)} of ${limit.bytes / MIB} MiB waited (${share(bytes, limit.bytes)}), and ${events} of ${limit.events.toLocaleString("en")} events (${share(events, limit.events)})`);
    if (thirdOfBytes) check(bytes <= limit.bytes / 3, `${what}: the peak is under a third of ${limit.bytes / MIB} MiB${bytes > limit.bytes / 3 ? `. Raise the limit: the peak was ${mib(bytes)}` : ""}`);
    check(events <= (limit.events * 2) / 3, `${what}: the peak isn't near ${limit.events.toLocaleString("en")} events${events > (limit.events * 2) / 3 ? `. Raise the event limit: the peak was ${events}` : ""}`);
  };
  for (const [name, runs] of [["old", olds], ["new", news]]) check(runs.length > 0 && runs.every((run) => !run.problem && run.listeners), `${name}: every run finished${runs.filter((run) => run.problem).map((run) => ` (${run.problem.split("\n")[0]})`).join("")}`);
  if (lines.some((line) => line.startsWith("FAIL"))) return lines;

  const reads = news.flatMap((run) => run.measured.filter((line) => line.read).map((line) => line.read));
  const all = [["old", olds], ["new", news]].flatMap(([name, runs]) => runs.flatMap((run, index) => run.traces.map((trace, n) => ({ ...trace, name, label: `${name} run ${index + 1}, trace ${n + 1}` }))));
  for (const trace of all) {
    const why = unusable(trace);
    const weight = `${trace.articles} articles, ${trace.requests ?? trace.counts?.requests ?? 0} requests, ${trace.entries ?? trace.counts?.events ?? 0} entries`;
    info(why ? `${trace.label}: skipped, ${why} (${weight})` : `${trace.label}: valid (${weight}, recorded for ${trace.durationMs / 1000} s)`);
  }
  const empty = all.filter((trace) => trace.entries > 1_000 && trace.counts?.events < trace.entries / 10);
  if (empty.length) info(`trace: ${empty.length} of ${all.length} answers used almost nothing of their recording: ${empty.map((trace) => `${trace.label}, ${trace.counts.events} of ${trace.entries}`).join("; ")}`);
  const usable = (name) => all.filter((trace) => trace.name === name && !unusable(trace));
  const [was, now] = [usable("old"), usable("new")];
  check(was.length > 0 && now.length > 0, `trace: ${was.length} valid by the old build, ${now.length} by the new one`);
  const wrong = reads.filter((read) => !read.identical);
  check(reads.length > 0 && wrong.length === 0, `trace: both holders kept the same ${reads.reduce((sum, read) => sum + read.old, 0)} DevTools events from the same input, ${wrong.length} of ${reads.length} reads differ${some(wrong.map((read) => `${read.new} of ${read.old}`))}`);
  check(reads.every((read) => !read.newLost || read.oldLost), "trace: the new holder reports a loss only where the old one did");
  const kinds = was.map((trace) => new Set(Object.keys(trace.kinds ?? {})));
  const always = [...(kinds[0] ?? [])].filter((kind) => kinds.every((set) => set.has(kind)));
  const seen = new Set(now.flatMap((trace) => Object.keys(trace.kinds ?? {})));
  const gone = always.filter((kind) => !seen.has(kind));
  const kindsSay = `trace: ${always.length} kinds of entry are in every old trace, ${gone.length} of them in no new one${some(gone)}`;
  if (Math.min(was.length, now.length) >= 3) check(always.length > 0 && gone.length === 0, kindsSay);
  else info(`${kindsSay}; too few valid traces to judge that`);
  const answers = (runs, met) => runs.flatMap((run) => run.traces).filter(met).length;
  const cut = (trace) => trace.truncated;
  const told = answers(news, (trace) => "eventsDropped" in trace);
  check(told === 0 || reads.some((read) => read.oldLost), `trace: ${told} new answers say that Ardia lost events`);
  info(`trace: ${answers(olds, cut)} old and ${answers(news, cut)} new answers say truncated, ${told} of the new ones because Ardia lost events`);
  const bus = news.flatMap((run) => run.measured).filter((line) => line.bus).length;
  if (bus) info(`trace: the engine's own event queue overflowed ${bus} times`);
  room("trace", INSPECTION, { bytes: Math.max(0, ...reads.map((read) => read.heldBytes)), events: Math.max(0, ...reads.map((read) => read.old)) }, true);

  for (const [index, run] of news.entries()) {
    const peaks = new Map(run.measured.filter((line) => line.waiting).map(({ waiting }) => [waiting.connection, waiting]));
    const { browsing, inspecting, farBehind } = run.listeners;
    const parts = Object.entries({ "following tabs": browsing, "following a tab's DevTools": inspecting, "far behind": farBehind });
    for (const [what, { problem }] of parts) if (problem) check(false, `run ${index + 1}, ${what}: it didn't finish (${problem})`);
    for (const [what, part] of parts.slice(0, 2).filter(([, { problem }]) => !problem)) {
      const [normal, brief] = [`run ${index + 1}, ${what}, reads at once`, `run ${index + 1}, ${what}, paused`];
      const both = [peaks.get(part.quick.connection), peaks.get(part.brief.connection)];
      check(both.every(Boolean), `run ${index + 1}, ${what}: the most that waited was measured for both`);
      check(part.quick.dropped === 0 && part.quick.ended === null && part.quick.received > 0, `${normal}: ${part.quick.received} events, ${part.quick.dropped} lost`);
      if (both[0]) room(normal, LISTENER, both[0], true);
      info(`${brief} for ${(part.pause.ms / 1000).toFixed(1)} s, while ${part.pause.events} events with ${mib(part.pause.bytes)} came in`);
      check(part.pause.events > 0 && part.pause.ms >= 3_000, `${brief}: events really came in during the pause`);
      const absent = lacking(part.quick.shown, part.brief.shown);
      const missing = part.quick.received - part.brief.received;
      const byEngine = part.engine?.some((n) => n > 0) && missing <= part.engine[1] + 1;
      check(part.brief.dropped === 0 && part.brief.ended === null && (absent.length === 0 || byEngine), `${brief}: ${part.brief.received} events, ${part.brief.dropped} dropped, ${absent.length} kinds with events missing${some(absent)}${part.brief.dropped ? ". Raise the limit it hit" : ""}`);
      if (both[1]) room(brief, LISTENER, both[1], false);
    }
    if (!browsing.problem) {
      check(browsing.same, `run ${index + 1}, following tabs: the paused one got the very same lines in the same order`);
      const unseen = browsing.pages.filter((page) => !browsing.quick.shown.includes(`tab.navigated ${page}`));
      check(unseen.length === 0, `run ${index + 1}, following tabs: ${browsing.pages.length} pages loaded, ${unseen.length} without an event${some(unseen)}`);
    }
    for (const [who, events] of Object.entries(inspecting.edge ?? {})) {
      const late = events.filter(({ afterAttachMs }) => afterAttachMs > 0);
      const list = (all) => some(all.map(({ method, url, afterAttachMs, beforePauseMs }) => `${method} ${url ?? ""} ${afterAttachMs} ms after both attached, ${beforePauseMs} ms before the pause`));
      if (events.length > late.length) info(`run ${index + 1}, following a tab's DevTools: ${who} got ${events.length - late.length} events before both had attached${list(events.filter((event) => !late.includes(event)))}`);
      check(late.length === 0, `run ${index + 1}, following a tab's DevTools: ${who} got ${late.length} events after both had attached${list(late)}`);
    }
    if (inspecting.engine?.some((n) => n > 0)) info(`run ${index + 1}, following a tab's DevTools: the engine itself dropped or cut ${inspecting.engine.join(" and ")}`);
    if (farBehind.problem) continue;
    const { sent, quick, far } = farBehind;
    check(quick.dropped === 0 && far.dropped > 0, `run ${index + 1}, far behind: it really fell behind (${far.dropped} dropped)`);
    check(far.received + far.dropped === sent && far.ended === null, `run ${index + 1}, far behind: ${far.received} received and ${far.dropped} told as dropped make ${far.received + far.dropped} of ${sent} sent`);
  }
  for (const [index, run] of olds.entries()) {
    for (const [what, part, other] of [["following tabs, paused", run.listeners.browsing, "brief"], ["following a tab's DevTools, paused", run.listeners.inspecting, "brief"], ["far behind", run.listeners.farBehind, "far"]]) {
      if (part.problem) info(`old run ${index + 1}, ${what}: it didn't finish (${part.problem})`);
      else info(`old run ${index + 1}, ${what}: ${part[other].received} of ${part.quick.received} events, ${part[other].dropped} told as dropped`);
    }
  }
  const pages = (run) => (run.listeners.browsing.brief?.shown ?? []).filter((line) => loads.test(line));
  const common = olds.map(pages).reduce((all, one) => all.filter((line) => one.includes(line)));
  const lost = news.flatMap((run) => lacking([...new Set(common)], pages(run)));
  check(common.length > 0 && lost.length === 0, `following tabs, paused: ${new Set(common).size} loads and closes the old build delivers, ${lost.length} missing from the new one${some(lost)}`);
  return lines;
}

if (process.argv[1]?.endsWith("verdict.mjs")) {
  const [olds, news] = process.argv.slice(2).map((list) => list.split(",").map((file) => JSON.parse(readFileSync(file, "utf8"))));
  const lines = verdict(olds, news);
  console.log(lines.join("\n"));
  process.exit(lines.some((line) => line.startsWith("FAIL")) ? 1 : 0);
}
