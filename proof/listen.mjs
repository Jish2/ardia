import { setTimeout as sleep } from "node:timers/promises";
import { Program } from "./socket.mjs";

export const PAUSE_MS = 5_000;
export const SWITCHES = 5_000;

async function until(what, met, within = 60_000) {
  const over = Date.now() + within;
  while (!met()) {
    if (Date.now() > over) throw new Error(`${what} never happened`);
    await sleep(20);
  }
}

const path = (event) => (event.data?.url ? new URL(event.data.url).pathname : "");
const short = (event) => `${event.event} ${event.data?.method ?? path(event)}`.trim();

function pause(program) {
  const pause = { from: Date.now() };
  program.socket.pause();
  setTimeout(() => {
    pause.to = Date.now();
    program.socket.resume();
  }, PAUSE_MS);
  return pause;
}

function heard(program, first) {
  const events = program.events.slice(Math.max(0, program.events.findIndex(first)));
  return {
    connection: program.number,
    received: events.length,
    dropped: events.reduce((sum, event) => sum + (event.dropped ?? 0), 0),
    ended: program.ended,
    shown: events.map(short),
    lines: events.map((event) => event.line),
  };
}

function during(program, { from, to }) {
  const events = program.events.filter((event) => event.at >= from && event.at <= to);
  return { ms: to - from, events: events.length, bytes: events.reduce((sum, event) => sum + event.bytes, 0) };
}

function summary(quick, other, name, first) {
  const [a, b] = [heard(quick, first), heard(other, first)];
  const same = JSON.stringify(a.lines) === JSON.stringify(b.lines);
  for (const one of [a, b]) delete one.lines;
  return { quick: a, [name]: b, same };
}

async function browsing(at, driver, open) {
  const [quick, brief] = [await open(), await open()];
  for (const listener of [quick, brief]) await listener.ask("subscribe", { events: ["*"] });
  const pages = [];
  let paused = null;
  for (let n = 0; n < 36 || !paused.to; n++) {
    if (n === 4) paused = pause(brief);
    const url = `${at}/${n % 2 ? "heavy" : "small"}/${n}`;
    pages.push(new URL(url).pathname);
    const { tab } = await driver.ask("new_tab", { url, background: n % 4 === 3 });
    await until(`the load of ${url}`, () => quick.events.some((event) => event.event === "tab.navigated" && event.data.url === url));
    if (n % 3) await driver.ask("close_tab", { tab });
  }
  const last = `${at}/small/last`;
  await driver.ask("new_tab", { url: last });
  for (const listener of [quick, brief]) await until("the last page's event", () => listener.events.some((event) => event.event === "tab.navigated" && event.data.url === last));
  await sleep(500);
  return { pages, pause: during(quick, paused), ...summary(quick, brief, "brief", (event) => path(event) === "/small/0") };
}

const STOP = '(()=>{const all=window.timers??new Map();const names=[...all].map(([id,name])=>(clearInterval(id),name));all.clear();return (names.join(" and ")||"none")+", page "+document.readyState})()';

async function inspecting(at, driver, open) {
  const { tab } = await driver.ask("new_tab", { url: `${at}/small/inspected` });
  await sleep(1_000);
  const [quick, brief] = [await open(), await open()];
  const sessions = [];
  for (const listener of [quick, brief]) {
    const { session } = await listener.ask("devtools.attach", { tab });
    for (const method of ["Page.enable", "Network.enable", "Runtime.enable"]) await listener.ask("devtools.send", { session, method });
    sessions.push(session);
  }
  const attached = Date.now();
  await sleep(500);
  const paused = pause(brief);
  await driver.ask("tabs.navigate", { tab, url: `${at}/heavy/inspected` });
  await until("the end of the pause", () => paused.to);
  await sleep(2_000);
  const evaluate = (expression) => quick.ask("devtools.send", { session: sessions[0], method: "Runtime.evaluate", params: { expression } });
  const quiet = () => [quick, brief].every((listener) => Date.now() - (listener.events.at(-1)?.at ?? 0) > 1_000);
  const stops = [];
  for (const over = Date.now() + 60_000; !quiet(); await sleep(1_200)) {
    if (Date.now() > over) throw new Error(`a quiet page never happened; the last events were ${quick.events.slice(-5).map(short).join(", ")}; timers stopped: ${stops.join(" | ")}`);
    const answer = await evaluate(STOP);
    stops.push(String((answer?.result?.result ?? answer?.result)?.value ?? "no answer"));
  }
  await evaluate('console.log("proof-end")');
  const end = (event) => event.data?.method === "Runtime.consoleAPICalled" && event.data.params?.args?.[0]?.value === "proof-end";
  for (const listener of [quick, brief]) await until("the last DevTools event", () => listener.events.some(end));
  const first = (event) => event.data?.method === "Network.requestWillBeSent" && event.data.params?.request?.url === `${at}/heavy/inspected`;
  const cut = (listener) => {
    listener.events = listener.events.slice(0, listener.events.findIndex(end) + 1);
    return listener.events.reduce((sum, event) => sum + (event.data.dropped ?? 0) + (event.data.droppedByHost ?? 0) + Number(event.data.cut === true), 0);
  };
  const engine = [cut(quick), cut(brief)];
  const id = ({ data }) => `${data.method} ${data.params?.requestId ?? data.params?.loaderId ?? data.params?.frameId ?? ""}`;
  const early = (listener) => listener.events.filter((event) => event.data?.method).slice(0, Math.max(0, listener.events.filter((event) => event.data?.method).findIndex(first)));
  const alone = (one, other) => {
    const got = new Set(other.events.filter((event) => event.data?.method).map(id));
    return early(one).filter((event) => !got.has(id(event))).map((event) => ({ method: event.data.method, url: event.data.params?.request?.url ?? event.data.params?.response?.url, afterAttachMs: event.at - attached, beforePauseMs: paused.from - event.at }));
  };
  const edge = { onlyQuick: alone(quick, brief), onlyBrief: alone(brief, quick) };
  return { pause: during(quick, paused), engine, edge, stops, ...summary(quick, brief, "brief", first) };
}

async function farBehind(at, driver, open) {
  const pad = "x".repeat(4_000);
  const tabs = [];
  for (const name of ["first", "second", "end"]) tabs.push((await driver.ask("new_tab", { url: `${at}/small/${name}?${pad}`, background: true })).tab);
  await sleep(1_500);
  const [quick, far] = [await open(), await open()];
  for (const listener of [quick, far]) await listener.ask("subscribe", { events: ["tab.activated"], fullUrls: true });
  far.socket.pause();
  for (let n = 0, over = Date.now() + 120_000; quick.events.length < SWITCHES && Date.now() < over; n++) await driver.ask("activate_tab", { tab: tabs[n % 2] });
  await sleep(500);
  far.socket.resume();
  await until("the end of catching up", () => Date.now() - (far.events.at(-1)?.at ?? Date.now()) > 1_000);
  await driver.ask("activate_tab", { tab: tabs[2] });
  for (const listener of [quick, far]) await until("the last switch", () => listener.events.some((event) => path(event) === "/small/end"));
  await sleep(300);
  const { quick: all, far: rest } = summary(quick, far, "far", () => true);
  return { sent: all.received, quick: { ...all, shown: [] }, far: { ...rest, shown: [] } };
}

export const PARTS = { browsing, inspecting, farBehind };

export async function listen(socket, at, driver, parts = PARTS) {
  const result = {};
  for (const [name, part] of Object.entries(parts)) {
    const programs = [];
    const open = async () => (programs.push(await Program.connect(socket)), programs.at(-1));
    result[name] = await part(at, driver, open).catch((problem) => ({ problem: String(problem?.message ?? problem) }));
    for (const program of programs) program.socket.destroy();
    for (const { id, url } of await driver.ask("list_tabs")) if (url.startsWith(at)) await driver.ask("close_tab", { tab: id }).catch(() => {});
    await sleep(300);
  }
  return result;
}
