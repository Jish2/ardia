import { spawn, spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { closeSync, mkdirSync, mkdtempSync, openSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { CONTROL_PROTOCOL, RUN_MARKER, SOCKET_NAME, captureX11Frame, encodePng, isTransientStartupTimeout, resolveAppLayout, seedSession, statusReady, tryConnectUnix, watchProcessFamily } from "../scripts/linux/smoke-gpui.mjs";

import { listen } from "./listen.mjs";

const [side, app, where] = process.argv.slice(2);
const out = resolve(where);
const ROUNDS = Number(process.env.ROUNDS ?? 10);
const ended = Date.now() + Number(process.env.CHECK_SECONDS ?? 900) * 1000;
const MANAGERS = (process.env.MANAGERS ?? "xfwm4,openbox").split(",");
const START = { xfwm4: ["xfwm4", ["--compositor=off"]], openbox: ["openbox", ["--sm-disable"]] };
const PLAN = [
  { second: "incognito", main: "nothing", inSecond: "nothing", pointer: "in the corner", ways: ["xdotool", "Alt+Tab", "click in a taskbar"] },
  { second: "incognito", main: "a page", inSecond: "nothing", pointer: "in the corner", ways: ["xdotool", "Alt+Tab", "click in a taskbar"] },
  { second: "incognito", main: "the address bar", inSecond: "nothing", pointer: "in the corner", ways: ["xdotool"] },
  { second: "incognito", main: "a page", inSecond: "nothing", pointer: "over", ways: ["xdotool", "real click into the window"] },
].slice(0, Number(process.env.SETUPS ?? 9));
const FEWER = PLAN.slice(0, 2).map((one) => ({ ...one, ways: ["xdotool", "Alt+Tab"] }));
const TRACED = process.env.TRACED === "1";
const SHORTER = { xfwm4: TRACED ? FEWER : PLAN, openbox: FEWER };
const wantedWays = process.env.WAYS?.split(",");
const rows = [];
const here = (name) => fileURLToPath(new URL(name, import.meta.url));
mkdirSync(out, { recursive: true });

async function once(manager, setup) {
  const label = `${manager} | second window ${setup.second} with ${setup.inSecond}, main with ${setup.main}, pointer ${setup.pointer}`;
  const file = join(out, `${side}-${manager}-${setup.second}-${setup.main}-${setup.pointer}`.replaceAll(" ", "-"));
  const scratch = mkdtempSync(join(tmpdir(), "win-"));
  const marker = randomUUID();
  const env = { ...process.env, XDG_SESSION_TYPE: "x11", XDG_CURRENT_DESKTOP: manager === "xfwm4" ? "XFCE" : "Openbox", GSETTINGS_BACKEND: "memory", NO_AT_BRIDGE: "1", LC_ALL: "C.UTF-8", RUST_LOG: "info", [RUN_MARKER]: marker };
  for (const n of ["DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "GNOME_KEYRING_CONTROL", "ARDIA_BACKGROUND", "ARDIA_TEST", "XMODIFIERS"]) delete env[n];
  for (const [n, d] of Object.entries({ HOME: "home", XDG_RUNTIME_DIR: "run", XDG_CONFIG_HOME: "config", XDG_DATA_HOME: "share", XDG_CACHE_HOME: "cache", XDG_STATE_HOME: "state", ARDIA_DATA_DIR: "data" })) mkdirSync((env[n] = join(scratch, d)), { mode: 0o700 });
  const heard = [];
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    const n = url.searchParams.get("n");
    if (url.pathname !== "/page") { heard.push({ at: Date.now(), what: url.pathname.slice(1), n }); return res.writeHead(204).end(); }
    res.writeHead(200, { "Content-Type": "text/html", "Cache-Control": "no-store" });
    res.end(`<!doctype html><title>Window ${n}</title><style>body{margin:0;height:100vh;background:#def}</style><h1>Page in window ${n}</h1><script>addEventListener("load",()=>fetch("/loaded?n=${n}"));addEventListener("keydown",()=>fetch("/letter?n=${n}"))</script>`);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const page = (n) => `http://127.0.0.1:${server.address().port}/page?n=${n}`;
  let family = null;
  let client = null;
  let broken = null;
  const heardBy = [];
  const sent = [];
  const begin = (name, command, args, { stdio, cwd, display } = {}) => {
    const log = openSync(`${file}.${name}.log`, "a");
    const proc = spawn(command, args, { env: display ? { ...env, DISPLAY: display } : env, cwd, detached: true, stdio: stdio?.(log) ?? ["ignore", log, log] });
    closeSync(log);
    proc.on("error", (error) => (broken ??= `${name} didn't start: ${error.message}`));
    if (!family && proc.pid) family = watchProcessFamily(proc.pid, { marker });
    return proc;
  };
  const wait = async (what, ms, probe) => {
    for (const end = Date.now() + ms; ; await sleep(50)) {
      const found = await probe();
      if (found) return found;
      if (broken) throw new Error(broken);
      if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    }
  };
  const firstLine = async (what, proc) => { let text = ""; proc.stdio[3].on("data", (c) => (text += c)); return (await wait(what, 15_000, () => /^(.+)\n/.exec(text)))[1]; };
  try {
    env.DBUS_SESSION_BUS_ADDRESS = await firstLine("dbus", begin("dbus", "dbus-daemon", ["--session", "--nofork", "--print-address=3"], { stdio: (log) => ["ignore", log, log, "pipe"] }));
    env.DISPLAY = `:${await firstLine("Xvfb", begin("xvfb", "Xvfb", ["-displayfd", "3", "-screen", "0", "1280x900x24", "-nolisten", "tcp", "-noreset"], { stdio: (log) => ["ignore", log, log, "pipe"] }))}`;
    const [command, args] = START[manager];
    const [managerLine, appLine] = TRACED ? [await listen(env.DISPLAY, 41, "window manager", sent), await listen(env.DISPLAY, 40, "Ardia", sent)] : [];
    heardBy.push(...[managerLine, appLine].filter(Boolean));
    begin("manager", command, args, { display: managerLine?.display });
    const eyes = begin("eyes", "python3", ["-I", here("./switcher.py")], { stdio: (log) => ["pipe", "pipe", log] });
    eyes.stdin.on("error", () => {});
    const answers = [];
    createInterface({ input: eyes.stdout }).on("line", (line) => answers.push(JSON.parse(line)));
    await wait("the watcher", 10_000, () => answers.length);
    const ask = async (words) => {
      const before = answers.length;
      eyes.stdin.write(`${JSON.stringify(words)}\n`);
      const answer = await wait(`the watcher: ${words.do}`, 15_000, () => answers[before]);
      if (answer.problem) throw new Error(answer.problem);
      return answer;
    };
    await wait(manager, 15_000, async () => (await ask({ do: "look" })).supporting);
    spawnSync("gnome-keyring-daemon", ["--unlock", "--components=secrets"], { env, input: randomBytes(16).toString("hex"), encoding: "utf8", timeout: 10_000 });
    seedSession(env.ARDIA_DATA_DIR);
    writeFileSync(join(env.ARDIA_DATA_DIR, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));
    const layout = resolveAppLayout(app);
    begin("app", layout.launcher, ["--no-onboarding", "--ozone-platform=x11"], { cwd: layout.runtime, display: appLine?.display });
    client = await wait("the control socket", 90_000, () => tryConnectUnix(join(env.ARDIA_DATA_DIR, SOCKET_NAME)).catch(() => null));
    let id = 0;
    const call = (m, p = {}) => client.request((id += 1), m, p, 20_000);
    const early = (m, p) => call(m, p).catch((e) => (isTransientStartupTimeout(e) ? null : Promise.reject(e)));
    await wait("hello", 40_000, () => early("hello", { protocol: CONTROL_PROTOCOL }));
    await wait("a window", 40_000, async () => statusReady(await early("status")));
    const ardias = async () => (await ask({ do: "look" })).windows.filter((w) => /ardia/i.test(w.class) && w.place?.[2] > 300);
    const main = (await wait("the main window", 15_000, async () => (await ardias())[0])).id;
    if (setup.main === "a page") { await call("new_tab", { url: page("main") }); await wait("the main page", 40_000, () => heard.some((one) => one.what === "loaded" && one.n === "main")); }
    await sleep(3_000);
    if (setup.inSecond === "a page") { await call("windows.create", { url: page("second") }); await wait("the second page", 30_000, () => heard.some((one) => one.what === "loaded" && one.n === "second")); }
    else await ask({ do: "chord", keys: setup.second === "incognito" ? ["Control_L", "Shift_L", "n"] : ["Control_L", "n"] });
    const second = (await wait("the second window", 15_000, async () => (await ardias()).find((w) => w.id !== main))).id;
    await sleep(2_500);
    await ask({ do: "move", target: main, x: 0, y: 30, width: 640, height: 600 });
    await ask({ do: "move", target: second, x: 500, y: 120, width: 640, height: 600 });
    await sleep(1_000);
    let bar = null;
    if (setup.ways.includes("click in a taskbar") && (!wantedWays || wantedWays.includes("click in a taskbar"))) {
      begin("taskbar", "tint2", ["-c", here("./taskbar.conf")]);
      bar = await wait("the taskbar", 8_000, () => /Width: \d+/.test(spawnSync("xwininfo", ["-name", "tint2"], { env, encoding: "utf8", timeout: 5_000 }).stdout ?? "")).catch(() => null);
      await sleep(2_000);
    }
    const places = Object.fromEntries((await ardias()).map((w) => [w.id, w.place]));
    const right = (id) => places[id][0] + places[id][2];
    const spot = { [main]: [places[main][0] + 90, places[main][1] + places[main][3] - 60], [second]: [Math.min(right(second), 1280) - 20, places[second][1] + places[second][3] - 40] };
    if (spot[main][0] >= places[second][0] - 5 || spot[second][0] <= right(main) + 5) throw new Error(`the windows cover each other: ${places[main]} and ${places[second]}`);
    const pointer = setup.pointer === "in the corner" ? { x: 1270, y: 855 } : { x: Math.round((places[second][0] + right(main)) / 2), y: 420 };
    if (setup.pointer === "in the corner" && pointer.x <= right(second) && pointer.y <= places[second][1] + places[second][3]) throw new Error(`no free place for the pointer beside ${places[second]}`);
    await ask({ do: "watch", windows: [main, second] });
    const ownerOf = (base) => (base === null || base === undefined ? "an unknown connection" : (main & ~0x1fffff) === base ? "the interface's connection" : "another connection");
    const takeFocus = TRACED ? (await ask({ do: "atom", name: "WM_TAKE_FOCUS" })).atom : null;
    const name = (one) => (one === main ? "main" : one === second ? "second" : one === null || one === undefined ? "nobody" : "something else");
    const prepare = async () => {
      if (setup.main === "a page") await ask({ do: "press", x: places[main][0] + 300, y: places[main][1] + 300 });
      if (setup.main === "the address bar") { await ask({ do: "press", x: spot[main][0], y: spot[main][1] }); await sleep(300); await ask({ do: "chord", keys: ["Control_L", "l"] }); }
      await sleep(500);
    };
    for (const way of setup.ways) {
      if (wantedWays && !wantedWays.includes(way)) continue;
      const row = { manager, second: setup.second, inSecond: setup.inSecond, main: setup.main, way, tries: [] };
      rows.push(row);
      if (Date.now() > ended) { row.notRun = "no time left"; continue; }
      try {
        await prepare();
        await ask({ do: "switch", way: "real click into the window", target: second, point: spot[second] });
        for (let round = 1; round <= ROUNDS; round += 1) for (const target of [main, second]) {
          const before = await ask({ do: "look" });
          let point = spot[target];
          if (way === "click in a taskbar") {
            const shown = (await ask({ do: "look" })).windows.map((w) => w.id).filter((w) => w === main || w === second);
            const panel = bar && spawnSync("xwininfo", ["-name", "tint2"], { env, encoding: "utf8", timeout: 5_000 }).stdout;
            const at = (key) => Number(new RegExp(`${key}:\\s+(-?\\d+)`).exec(panel ?? "")?.[1]);
            if (!Number.isFinite(at("Width"))) throw new Error("no taskbar to click");
            const width = Number(process.env.TASK_WIDTH ?? 150);
            point = [at("Absolute upper-left X") + width * shown.indexOf(target) + Math.round(width / 2), at("Absolute upper-left Y") + Math.round(at("Height") / 2)];
          }
          if (!/click/.test(way)) { await ask({ do: "point", ...pointer }); await sleep(60); }
          const seen = await ask({ do: "switch", way, target, point });
          const early = seen.steps.filter(([at]) => at <= 400).at(-1);
          const letters = heard.length;
          await ask({ do: "chord", keys: ["x"] });
          await sleep(200);
          const letter = heard.slice(letters).filter((one) => one.what === "letter").map((one) => one.n);
          const moved = seen.steps.some((step) => step[3] === target);
          const activated = seen.steps.some((step) => step[1] === target);
          const right = seen.active === target && seen.focusTop === target;
          const sort = right ? "right" : seen.active === target ? "active without the keyboard" : activated || moved ? "came and went back" : "never happened";
          row.tries.push({ round, to: name(target), needed: before.active !== target, wasActive: name(before.active), right, sort, early: name(early?.[1]), active: name(seen.active), focus: name(seen.focusTop), front: name(seen.front), letter: letter.join("+") || "no page", tool: seen.tool, requests: sent.filter((one) => one.at >= seen.clock - 350 && one.at <= seen.clock + 500 && (one.what !== "message" || one.first === takeFocus)).map((one) => `${Math.round(one.at - seen.clock)} ms: ${one.who}${one.who === "Ardia" && one.what === "focus" ? ` on ${ownerOf(one.base)}` : ""} ${one.what === "focus" ? `sets the focus to ${one.window < 2 ? "nobody" : `0x${one.window.toString(16)}`}` : one.what === "message" ? `asks 0x${one.window.toString(16)} to take the focus` : one.why}, time ${one.time || "now"}`), events: (seen.events ?? []).map(([at, way, window, mode, detail]) => `${at} ms: focus ${way} ${name(window)}, ${mode}, ${detail}`), steps: seen.steps.map(([at, active, , top]) => `${at} ms: active ${name(active)}, keyboard ${name(top)}`) });
        }
      } catch (error) {
        row.notRun = error.message.slice(0, 200);
      }
      try { writeFileSync(`${file}-${way.replaceAll(/\W+/g, "-")}.png`, encodePng(captureX11Frame({ DISPLAY: env.DISPLAY }, join(scratch, "f.ppm")))); } catch {}
      const good = row.tries.filter((one) => one.right).length;
      const wrong = row.tries.filter((one) => !one.right);
      const sorts = [...new Set(wrong.map((one) => one.sort))].map((sort) => `${sort} ${wrong.filter((one) => one.sort === sort).length}`);
      console.log(`WAY | ${side} | ${label} | ${way} | ${row.notRun ? `NOT RUN after ${row.tries.length}: ${row.notRun}` : `${good} of ${row.tries.length} right, where a change was needed ${row.tries.filter((one) => one.needed && one.right).length} of ${row.tries.filter((one) => one.needed).length}`}${wrong.length ? ` | wrong: ${wrong.map((one) => `${one.round}→${one.to}`).join(" ")} | ${sorts.join(", ")} | in front: ${wrong.filter((one) => one.front === one.to).length} of ${wrong.length}` : ""} | letters to pages: ${[...new Set(row.tries.map((one) => `${one.to}:${one.letter}`))].map((kind) => `${kind} ${row.tries.filter((one) => `${one.to}:${one.letter}` === kind).length}`).join(", ")}`);
      if (TRACED) for (const one of [...wrong.slice(0, 2), ...row.tries.filter((t) => t.right && t.needed).slice(0, 2)]) console.log(`  REQUESTS | ${side} | ${way} | round ${one.round} to ${one.to}, ${one.sort} | main is 0x${main.toString(16)}, second is 0x${second.toString(16)} | ${one.requests.slice(0, 16).join("; ") || "none"}`);
      for (const one of [...wrong.slice(0, 2), ...row.tries.filter((t) => t.right && t.needed).slice(0, 1)]) console.log(`  EVENTS | ${side} | ${way} | round ${one.round} to ${one.to}, ${one.sort} | ${one.events.slice(0, 14).join("; ") || "none"}`);
      for (const one of wrong.slice(0, 2)) console.log(`  STEPS | ${side} | ${way} | round ${one.round} to ${one.to} | ${one.steps.slice(0, 8).join("; ")}`);
    }
  } catch (error) {
    rows.push({ manager, ...setup, way: "all", tries: [], notRun: error.message.slice(0, 300) });
    console.log(`WAY | ${side} | ${label} | all | NOT RUN: ${error.message.slice(0, 300)}`);
    if (env.DISPLAY) try { writeFileSync(`${file}-stopped.png`, encodePng(captureX11Frame({ DISPLAY: env.DISPLAY }, join(scratch, "f.ppm")))); } catch {}
  } finally {
    client?.close();
    for (const line of heardBy) line.close();
    server.close();
    server.closeAllConnections();
    await family?.stop();
    rmSync(scratch, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
}

for (const manager of MANAGERS) for (const setup of SHORTER[manager]) if (Date.now() < ended) await once(manager, setup); else rows.push({ manager, ...setup, way: "all", tries: [], notRun: "no time left" });
writeFileSync(join(out, `${side}.json`), JSON.stringify(rows, null, 1));
const asked = rows.filter((row) => !row.notRun).reduce((sum, row) => sum + row.tries.length, 0);
const missing = rows.filter((row) => row.notRun && row.way !== "click in a taskbar");
const first = rows.find((row) => row.manager === "xfwm4" && row.way === "xdotool" && !row.notRun);
console.log(`VERDICT ${side} | ${missing.length ? `NOT RUN in ${missing.length} rows, first: ${missing[0].notRun}` : "complete"} | ${asked} switches | xfwm4, incognito, xdotool: ${first ? `${first.tries.filter((one) => one.right).length} of ${first.tries.length} right` : "not run"}`);
process.exit(missing.length ? 3 : 0);
