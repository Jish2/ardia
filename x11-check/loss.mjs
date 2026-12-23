import { spawn, spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { closeSync, mkdirSync, mkdtempSync, openSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { CONTROL_PROTOCOL, RUN_MARKER, SOCKET_NAME, captureX11Frame, encodePng, isTransientStartupTimeout, resolveAppLayout, seedSession, statusReady, tryConnectUnix, watchProcessFamily } from "../scripts/linux/smoke-gpui.mjs";
import { buildSessionSeed } from "../scripts/agent/film-flow-lib.mjs";
import { listen } from "./listen.mjs";

const TRACED = process.env.TRACED === "1";
const [side, app, where, manager] = process.argv.slice(2);
const out = resolve(where);
const ROUNDS = Number(process.env.ROUNDS ?? 10);
const STARTS = Number(process.env.STARTS ?? 5);
const ended = Date.now() + Number(process.env.CHECK_SECONDS ?? 700) * 1000;
const START = { xfwm4: ["xfwm4", ["--compositor=off"]], openbox: ["openbox", ["--sm-disable"]] };
const here = (name) => fileURLToPath(new URL(name, import.meta.url));
const CHECKS = {
  start: "after a start with a page open, the page hears a letter",
  first: "the first Save dialog gets the keyboard",
  second: "the second Save dialog, opened after the first has closed, gets the keyboard",
  waiting: "two Save dialogs waiting at once: the second gets the keyboard when the first closes",
  waitingLetter: "and after both have closed, the page hears a letter",
  dialog: "after a Save dialog has closed, the page hears a letter",
  bar: "Ctrl+L and typing, with the pointer over the page",
  back: "after Ctrl+L and typing, a click into the page and the page hears a letter",
  altTab: "after Alt+Tab away and back, the page hears a letter",
  tool: "after another window and back with xdotool, the page hears a letter",
  closing: "a tab closes while another app has the keyboard: the app keeps it",
};
const only = process.env.ONLY?.split(",");
for (const name of Object.keys(CHECKS)) if (only && !only.includes(name)) delete CHECKS[name];
const rows = [];
mkdirSync(out, { recursive: true });

async function session(name, body) {
  const file = join(out, `${side}-${manager}-${name}`);
  const scratch = mkdtempSync(join(tmpdir(), "loss-"));
  const marker = randomUUID();
  const env = { ...process.env, XDG_SESSION_TYPE: "x11", XDG_CURRENT_DESKTOP: manager === "xfwm4" ? "XFCE" : "Openbox", GSETTINGS_BACKEND: "memory", NO_AT_BRIDGE: "1", LC_ALL: "C.UTF-8", RUST_LOG: "info", [RUN_MARKER]: marker };
  for (const n of ["DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "GNOME_KEYRING_CONTROL", "ARDIA_BACKGROUND", "ARDIA_TEST", "XMODIFIERS"]) delete env[n];
  for (const [n, d] of Object.entries({ HOME: "home", XDG_RUNTIME_DIR: "run", XDG_CONFIG_HOME: "config", XDG_DATA_HOME: "share", XDG_CACHE_HOME: "cache", XDG_STATE_HOME: "state", ARDIA_DATA_DIR: "data" })) mkdirSync((env[n] = join(scratch, d)), { mode: 0o700 });
  mkdirSync(join(scratch, "saved"));
  const heard = [];
  const waiting = new Map();
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    const n = url.searchParams.get("n");
    if (url.pathname === "/wait") return void waiting.set(n, res);
    if (url.pathname === "/file") return res.writeHead(200, { "Content-Type": "application/octet-stream", "Content-Disposition": 'attachment; filename="report.bin"' }).end("test file");
    if (url.pathname !== "/page") { heard.push({ what: url.pathname.slice(1), n, key: url.searchParams.get("key") }); return res.writeHead(204, { "Cache-Control": "no-store" }).end(); }
    res.writeHead(200, { "Content-Type": "text/html", "Cache-Control": "no-store" });
    res.end(`<!doctype html><title>Page ${n}</title><style>body{margin:0;height:100vh;background:#def}</style><h1>Page ${n}</h1><a href="/file" download="report.bin"></a><script>const tell=(what,more="")=>fetch("/"+what+"?n=${n}"+more).catch(()=>{});addEventListener("load",()=>tell("loaded"));addEventListener("keydown",(e)=>tell("letter","&key="+encodeURIComponent(e.key)),true);(async()=>{for(;;){const what=await fetch("/wait?n=${n}").then((r)=>r.text(),()=>"");if(what==="download")document.querySelector("a").click();if(what==="close")window.close();if(!what)await new Promise((d)=>setTimeout(d,200))}})()</script>`);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  let family = null;
  let client = null;
  let broken = null;
  const sent = [];
  const taps = [];
  const begin = (label, command, args, { stdio, cwd, display } = {}) => {
    const log = openSync(`${file}.${label}.log`, "a");
    const proc = spawn(command, args, { env: display ? { ...env, DISPLAY: display } : env, cwd, detached: true, stdio: stdio?.(log) ?? ["ignore", log, log] });
    closeSync(log);
    proc.on("error", (error) => (broken ??= `${label} didn't start: ${error.message}`));
    if (!family && proc.pid) family = watchProcessFamily(proc.pid, { marker });
    return proc;
  };
  const wait = async (what, ms, probe) => {
    for (const end = Date.now() + ms; ; await sleep(40)) {
      const found = await probe();
      if (found) return found;
      if (broken) throw new Error(broken);
      if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    }
  };
  const soon = (ms, probe) => wait("it", ms, probe).catch(() => null);
  const lines = (proc) => { const list = []; createInterface({ input: proc.stdout }).on("line", (line) => list.push(JSON.parse(line))); return list; };
  const firstLine = async (what, proc) => { let text = ""; proc.stdio[3].on("data", (c) => (text += c)); return (await wait(what, 15_000, () => /^(.+)\n/.exec(text)))[1]; };
  const s = { sent, heard, wait, soon, begin, lines, env, file, page: (n) => `http://127.0.0.1:${server.address().port}/page?n=${n}`, saved: join(scratch, "saved") };
  s.tell = async (n, what) => { const res = await wait(`page ${n} to listen`, 5_000, () => waiting.get(n)); waiting.delete(n); res.end(what); };
  s.picture = (label) => { try { writeFileSync(`${file}-${label}.png`, encodePng(captureX11Frame({ DISPLAY: env.DISPLAY }, join(scratch, "f.ppm")))); } catch {} };
  try {
    env.DBUS_SESSION_BUS_ADDRESS = await firstLine("dbus", begin("dbus", "dbus-daemon", ["--session", "--nofork", "--print-address=3"], { stdio: (log) => ["ignore", log, log, "pipe"] }));
    env.DISPLAY = `:${await firstLine("Xvfb", begin("xvfb", "Xvfb", ["-displayfd", "3", "-screen", "0", "1280x900x24", "-nolisten", "tcp", "-noreset"], { stdio: (log) => ["ignore", log, log, "pipe"] }))}`;
    if (TRACED) taps.push(await listen(env.DISPLAY, 41, "window manager", sent), await listen(env.DISPLAY, 40, "Ardia", sent));
    begin("manager", ...START[manager], { display: taps[0]?.display });
    const eyes = begin("eyes", "python3", ["-I", here("./switcher.py")], { stdio: (log) => ["pipe", "pipe", log] });
    eyes.stdin.on("error", () => {});
    const answers = lines(eyes);
    await wait("the watcher", 10_000, () => answers.length);
    s.ask = async (words) => {
      const before = answers.length;
      eyes.stdin.write(`${JSON.stringify(words)}\n`);
      const answer = await wait(`the watcher: ${words.do}`, 15_000, () => answers[before]);
      if (answer.problem) throw new Error(answer.problem);
      return answer;
    };
    s.look = () => s.ask({ do: "look" });
    s.key = (...keys) => s.ask({ do: "chord", keys });
    await wait(manager, 15_000, async () => (await s.look()).supporting);
    spawnSync("gnome-keyring-daemon", ["--unlock", "--components=secrets"], { env, input: randomBytes(16).toString("hex"), encoding: "utf8", timeout: 10_000 });
    seedSession(env.ARDIA_DATA_DIR);
    writeFileSync(join(env.ARDIA_DATA_DIR, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));
    const layout = resolveAppLayout(app);
    s.launch = async () => {
      const proc = begin("app", layout.launcher, ["--no-onboarding", "--ozone-platform=x11"], { cwd: layout.runtime, display: taps[1]?.display });
      let gone = false;
      proc.on("exit", () => (gone = true));
      client = await wait("the control socket", 90_000, () => tryConnectUnix(join(env.ARDIA_DATA_DIR, SOCKET_NAME)).catch(() => null));
      let id = 0;
      s.call = (m, p = {}) => client.request((id += 1), m, p, 20_000);
      const early = (m, p) => s.call(m, p).catch((e) => (isTransientStartupTimeout(e) ? null : Promise.reject(e)));
      await wait("hello", 40_000, () => early("hello", { protocol: CONTROL_PROTOCOL }));
      await wait("a window", 40_000, async () => statusReady(await early("status")));
      s.main = await wait("Ardia's window", 15_000, async () => (await s.look()).windows.find((w) => /ardia/i.test(w.class) && w.place?.[2] > 300)?.id);
      s.quit = async () => { await s.call("quit").catch(() => {}); await wait("Ardia to quit", 20_000, () => gone); client.close(); };
    };
    s.where = async () => { const at = await s.look(); const top = at.windows.find((w) => w.id === at.focusTop); return at.holder === "in" ? `in "${top?.title || top?.class}"` : at.holder; };
    s.letter = async (n) => {
      const before = heard.length;
      await s.key("x");
      return Boolean(await soon(1_500, () => heard.slice(before).some((one) => one.what === "letter" && one.n === n && one.key === "x")));
    };
    await body(s);
  } finally {
    client?.close();
    for (const res of waiting.values()) res.end("");
    for (const tap of taps) tap.close();
    server.close();
    server.closeAllConnections();
    await family?.stop();
    rmSync(scratch, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
}
const note = async (s, check, ok, more = "") => {
  if (!CHECKS[check]) return ok;
  const row = { check, ok, focus: ok ? null : await s.where().catch(() => "not read"), more };
  rows.push(row);
  if (!ok) { console.log(`LOST | ${side} | ${manager} | ${CHECKS[check]} | X focus was ${row.focus}${more ? ` | ${more}` : ""}`); if (rows.filter((one) => one.check === check && !one.ok).length === 1) s.picture(`lost-${check}`); }
  return ok;
};
const problems = [];
const guard = async (name, body) => { try { await body(); } catch (error) { problems.push(`${name}: ${error.message.slice(0, 200)}`); console.log(`NOT RUN | ${side} | ${manager} | ${name}: ${error.message.slice(0, 200)}`); } };

if (CHECKS.start) await guard("starts", () => session("start", async (s) => {
  for (let n = 1; n <= STARTS && Date.now() < ended; n += 1) {
    const before = s.heard.length;
    const seed = buildSessionSeed({ scenario: { route: s.page("start"), seed: {} }, mode: "light" });
    seed.settings = { ...seed.settings, cliControl: true, restoreSession: true, warnBeforeQuitting: false, warnBeforeClosingWindow: false };
    writeFileSync(join(s.env.ARDIA_DATA_DIR, "session.json"), JSON.stringify(seed), { mode: 0o600 });
    writeFileSync(join(s.env.ARDIA_DATA_DIR, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }), { mode: 0o600 });
    await s.launch();
    await s.wait("the page of the saved session", 40_000, () => s.heard.slice(before).some((one) => one.what === "loaded"));
    await sleep(2_500);
    await note(s, "start", await s.letter("start"));
    await sleep(500);
    await s.quit();
    await sleep(500);
  }
}));
await guard("one start, many steps", () => session("steps", async (s) => {
  await s.launch();
  await s.call("downloads.setSettings", { folder: s.saved, askWhereToSave: true });
  await s.call("new_tab", { url: s.page("home") });
  await s.wait("the page", 40_000, () => s.heard.some((one) => one.what === "loaded" && one.n === "home"));
  await s.ask({ do: "move", target: s.main, x: 0, y: 30, width: 900, height: 640 });
  await sleep(2_000);
  const inPage = { x: 520, y: 420 };
  const click = async () => { await s.ask({ do: "press", ...inPage }); await sleep(400); };
  await click();
  if (!(await s.letter("home"))) throw new Error("the page doesn't hear a letter even after a click");
  const round = async (name, step) => { for (let n = 1; n <= ROUNDS && Date.now() < ended; n += 1) { await step(n); } };
  const dialogs = async () => (await s.look()).windows.filter((w) => /save/i.test(w.title));
  if (CHECKS.first) await guard("Save dialogs", () => round("dialogs", async () => {
    for (const which of ["first", "second"]) {
      const told = Date.now();
      await s.tell("home", "download");
      const dialog = await s.wait("the Save dialog", 12_000, async () => (await dialogs())[0]);
      await sleep(900);
      const at = await s.look();
      const got = await note(s, which, at.focusTop === dialog.id);
      if (TRACED) {
        const name = (id) => (id === dialog.id ? "the dialog" : id === s.main ? "Ardia's window" : id < 2 ? "nobody" : `0x${id.toString(16)}`);
        const own = s.main & ~0x1fffff;
        const seen = s.sent.filter((one) => one.what === "focus" && one.at >= told - 1_200).slice(-14).map((one) => `${one.at - told} ms: ${one.who}${one.who === "Ardia" ? (one.base === own ? " (interface)" : " (engine)") : ""} to ${name(one.window)}, time ${one.time || "now"}`);
        console.log(`REQUESTS | ${side} | ${which} dialog ${got ? "GOT" : "MISSED"} the keyboard | 0 ms is the download | ${seen.join("; ") || "none"}`);
      }
      if (at.focusTop === dialog.id) await s.key("Escape");
      else { await s.ask({ do: "press", x: dialog.place[0] + 60, y: dialog.place[1] - 10 }); await sleep(400); await s.key("Escape"); }
      if (!(await s.soon(4_000, async () => !(await dialogs()).length))) throw new Error("the Save dialog didn't close");
      await sleep(700);
      if (!(await note(s, "dialog", await s.letter("home"), `after the ${which} dialog`))) await click();
    }
  }));
  if (CHECKS.waiting) await guard("two waiting Save dialogs", () => round("waiting", async (n) => {
    const helper = `helper-${n}`;
    const made = await s.call("new_tab", { url: s.page(helper), background: true });
    await s.wait(`page ${helper}`, 20_000, () => s.heard.some((one) => one.what === "loaded" && one.n === helper));
    await sleep(600);
    await click();
    await s.letter("home");
    await s.tell("home", "download");
    await sleep(120);
    await s.tell(helper, "download");
    const first = await s.wait("the first waiting dialog", 12_000, async () => (await dialogs())[0]);
    await sleep(1_200);
    const at = await s.look();
    if (at.focusTop !== first.id) { await s.ask({ do: "press", x: first.place[0] + 60, y: first.place[1] - 10 }); await sleep(400); }
    await s.key("Escape");
    const next = await s.soon(6_000, async () => (await dialogs()).find((w) => w.id !== first.id));
    if (!next) throw new Error("no second dialog was waiting");
    await sleep(900);
    const then = await s.look();
    await note(s, "waiting", then.focusTop === next.id);
    if (then.focusTop !== next.id) { await s.ask({ do: "press", x: next.place[0] + 60, y: next.place[1] - 10 }); await sleep(400); }
    await s.key("Escape");
    if (!(await s.soon(4_000, async () => !(await dialogs()).length))) throw new Error("the second dialog didn't close");
    await sleep(700);
    if (!(await note(s, "waitingLetter", await s.letter("home")))) await click();
    const tab = made?.id ?? ((all) => (Array.isArray(all) ? all : (all?.tabs ?? [])))(await s.call("tabs.list").catch(() => [])).find((one) => one.url?.endsWith(`n=${helper}`))?.id;
    if (tab) await s.call("close_tab", { tab }).catch(() => {});
    await sleep(500);
  }));
  if (!CHECKS.bar) { s.picture("end"); return; }
  await guard("the address bar", () => round("bar", async () => {
    await click();
    const before = s.heard.length;
    await s.key("Control_L", "l");
    await sleep(700);
    for (const one of ["a", "b", "c"]) await s.key(one);
    await sleep(500);
    const count = s.heard.slice(before).filter((one) => one.what === "letter" && /^[abc]$/.test(one.key)).length;
    await note(s, "bar", count === 0, `count ${count}`);
    await click();
    await sleep(300);
    if (!(await note(s, "back", await s.letter("home")))) await click();
  }));
  const other = s.begin("other", "python3", ["-I", here("./other.py")], { stdio: (log) => ["ignore", "pipe", log] });
  const typed = s.lines(other);
  const text = () => typed.filter((one) => "text" in one).at(-1)?.text ?? "";
  await s.wait("the other app", 15_000, () => typed.some((one) => one.ready));
  const otherId = (await s.wait("the other app in the list", 8_000, async () => (await s.look()).windows.find((w) => w.title === "Other app"))).id;
  const toOther = async () => { const at = (await s.look()).windows.find((w) => w.id === otherId).place; await s.ask({ do: "press", x: at[0] + 100, y: at[1] + 50 }); await s.wait("the other app to have the keyboard", 3_000, async () => (await s.look()).focusTop === otherId); };
  const corner = () => s.ask({ do: "point", x: 1270, y: 855 });
  await sleep(800);
  await guard("Alt+Tab", () => round("altTab", async () => {
    await click();
    await corner();
    await s.ask({ do: "switch", way: "Alt+Tab", target: otherId });
    if ((await s.look()).active !== otherId) { await toOther(); await corner(); }
    await s.ask({ do: "switch", way: "Alt+Tab", target: s.main });
    const at = await s.look();
    await note(s, "altTab", await s.letter("home"), at.active === s.main ? "Ardia was the active window" : "Ardia wasn't the active window");
  }));
  await guard("xdotool", () => round("tool", async () => {
    await click();
    await toOther();
    await corner();
    await s.ask({ do: "switch", way: "xdotool", target: s.main });
    const at = await s.look();
    await note(s, "tool", await s.letter("home"), at.active === s.main ? "Ardia was the active window" : "Ardia wasn't the active window");
  }));
  await guard("closing tabs", () => round("closing", async (n) => {
    const name = `closing-${n}`;
    await s.call("new_tab", { url: s.page(name) });
    await s.wait(`page ${name}`, 20_000, () => s.heard.some((one) => one.what === "loaded" && one.n === name));
    await sleep(500);
    await click();
    await toOther();
    await s.key("a");
    await sleep(200);
    const before = text();
    await s.tell(name, "close");
    await sleep(1_300);
    const from = s.heard.length;
    await s.key("b");
    await sleep(500);
    await note(s, "closing", text().length === before.length + 1, `count ${s.heard.slice(from).filter((one) => one.what === "letter").length}`);
  }));
  s.picture("end");
  if (readdirSync(s.saved).length) problems.push("a file was saved");
}));
writeFileSync(join(out, `${side}-${manager}.json`), JSON.stringify({ rows, problems }, null, 1));
let missing = 0;
for (const [check, text] of Object.entries(CHECKS)) {
  const mine = rows.filter((row) => row.check === check);
  if (!mine.length) missing += 1;
  const lost = mine.filter((row) => !row.ok);
  console.log(`CHECK | ${side} | ${manager} | ${text} | ${mine.length ? `${mine.length - lost.length} of ${mine.length}` : "NOT RUN"}${lost.length ? ` | X focus then: ${[...new Set(lost.map((row) => row.focus))].map((at) => `${at} ${lost.filter((row) => row.focus === at).length}`).join(", ")}` : ""}`);
}
console.log(`VERDICT ${side} ${manager} | ${missing || problems.length ? `NOT RUN in part: ${missing} checks missing${problems.length ? `, ${problems.join("; ")}` : ""}` : "complete"} | lost ${rows.filter((row) => !row.ok).length} of ${rows.length}`);
process.exit(missing || problems.length ? 3 : 0);
