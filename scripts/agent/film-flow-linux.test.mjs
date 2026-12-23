import assert from "node:assert/strict";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { DEFAULT_FRAME, SCENARIOS, UsageError, buildSessionSeed, checkAppPath, checkScenarioFits, findSyncAnchor, inspectFootage } from "./film-flow-lib.mjs";
import { FILMED, SCREEN, linuxDeps, linuxEnvironment, pressAsLinux, recorderArgs, recordingStartMs, screenArgs, screenPainted } from "./film-flow-linux.mjs";

function extractedPackage(t) {
  const dir = mkdtempSync(join(tmpdir(), "film-linux-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const root = join(dir, "Ardia-1.2.3");
  mkdirSync(join(root, "bin"), { recursive: true });
  writeFileSync(join(root, "bin/ardia"), "#!/bin/sh\n");
  chmodSync(join(root, "bin/ardia"), 0o755);
  mkdirSync(join(root, "lib/ardia"), { recursive: true });
  writeFileSync(join(root, "lib/ardia/libardia_app.so"), "");
  return { dir, root };
}

test("the video's start time comes from ffmpeg's own clock", () => {
  assert.equal(recordingStartMs("Input #0, x11grab, from ':99':\n  Duration: N/A, start: 1766353471.123456, bitrate: N/A"), 1766353471123);
  assert.equal(recordingStartMs("ffmpeg version 7"), null);
});

test("the recorder films exactly the window film-flow seeds, inside the private screen", () => {
  const args = recorderArgs({ display: ":7", videoPath: "/x/window-0-0.mp4" });
  assert.equal(args[args.indexOf("-i") + 1], ":7+80,80");
  assert.equal(args[args.indexOf("-video_size") + 1], "1280x800");
  assert.deepEqual([FILMED.x, FILMED.y, FILMED.width, FILMED.height], DEFAULT_FRAME);
  assert.ok(FILMED.x + FILMED.width <= SCREEN.width && FILMED.y + FILMED.height <= SCREEN.height);
  assert.equal(args.at(-1), "/x/window-0-0.mp4");
});

test("two windows start side by side inside the filmed area, and one window starts as before", () => {
  const two = buildSessionSeed({ scenario: SCENARIOS["close-second-window"], mode: "light" });
  assert.deepEqual(two.windows.map(({ id, tabIds }) => [id, tabIds]), [["w1", ["tab-ff-1"]], ["w2", ["tab-ff-2"]]]);
  assert.deepEqual(two.tabs.map(({ id, windowId }) => [id, windowId]), [["tab-ff-1", "w1"], ["tab-ff-2", "w2"]]);
  assert.deepEqual([two.windowOrder, two.focusedWindowId], [["w1", "w2"], "w1"]);
  const [left, right] = two.windows.map(({ frame: [x, y, width, height] }) => ({ x, y, right: x + width, bottom: y + height }));
  assert.ok(left.right < right.x, "they don't overlap");
  for (const { x, y, right: end, bottom } of [left, right]) assert.ok(x >= FILMED.x && y >= FILMED.y && end <= FILMED.x + FILMED.width && bottom <= FILMED.y + FILMED.height);
  const one = buildSessionSeed({ scenario: SCENARIOS.peek, mode: "light" });
  assert.deepEqual([one.windows.length, one.tabs.length, one.windows[0].frame], [1, 1, DEFAULT_FRAME]);
});

test("no scenario times a still from a pause before the step that both sides are lined up on", () => {
  const early = Object.values(SCENARIOS).flatMap(({ name, actions }) => actions.slice(0, findSyncAnchor(actions).index).filter(({ capture }) => capture).map(({ capture }) => `${name}: ${capture}`));
  assert.deepEqual(early, [], "leave out capture there, and the still is taken at its atSec");
});

test("a scenario with two windows is refused where only one window is filmed", () => {
  const scenario = SCENARIOS["close-second-window"];
  assert.doesNotThrow(() => checkScenarioFits(scenario, "linux"));
  for (const platform of ["darwin", "win32"]) {
    assert.throws(() => checkScenarioFits(scenario, platform), UsageError);
    assert.doesNotThrow(() => checkScenarioFits(SCENARIOS.peek, platform));
  }
});

test("the space a closed window leaves is white, so it isn't taken for see-through areas filmed as black", () => {
  assert.ok(screenArgs().includes("-wr"));
  const frame = (empty) => Buffer.alloc(16_000, 200).fill(90, 0, 1_600).fill(empty, 8_000);
  const inspect = (empty) => inspectFootage("x.mp4", { mode: "light", side: "after", sample: () => [frame(empty)] });
  assert.equal(inspect(255).frames, 1);
  assert.throws(() => inspect(0), /50% solid black/);
  assert.equal(screenPainted(new Uint8Array(100).fill(255)), false, "a white screen without a window isn't painted");
});

test("the app opens on the private screen, never on the person's display or Wayland session", () => {
  const person = { DISPLAY: ":0", WAYLAND_DISPLAY: "wayland-0", PATH: "/bin", HOME: "/home/person", XDG_CONFIG_HOME: "/home/person/.config" };
  const env = linuxEnvironment({ ARDIA_DATA_DIR: "/d", ARDIA_FRAME_TAP: "/d/tap" }, ":7", person);
  assert.equal(env.DISPLAY, ":7");
  assert.equal(env.WAYLAND_DISPLAY, undefined);
  assert.equal(env.ARDIA_BACKGROUND, "1");
  for (const name of ["HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"]) assert.match(env[name], /^\/d\/home/, name);
});

test("a Linux package is copied to scratch and its launcher found", (t) => {
  const { dir, root } = extractedPackage(t);
  const deps = linuxDeps();
  assert.equal(deps.prepareAppCopy(root, join(dir, "copy")), join(dir, "copy", "Ardia-1.2.3"));
  assert.throws(() => deps.prepareAppCopy(join(dir, "copy"), join(dir, "nested")), /holds no bin\/ardia/);
});

test("a build that ignores ARDIA_DATA_DIR is refused before it can open the real profile", (t) => {
  const { dir, root } = extractedPackage(t);
  rmSync(join(root, "lib/ardia/libardia_app.so"));
  assert.throws(() => linuxDeps().prepareAppCopy(root, join(dir, "copy")), /opens the real profile/);
});

test("each OS takes its own kind of build, and never an installed one", (t) => {
  const { root } = extractedPackage(t);
  assert.ok(checkAppPath(root, { platform: "linux" }));
  assert.ok(checkAppPath(join(homedir(), "Ardia-linux-x64.tar.xz"), { platform: "linux" }));
  assert.throws(() => checkAppPath(join(homedir(), "Ardia.app"), { platform: "linux" }), UsageError);
  assert.throws(() => checkAppPath(root, { platform: "darwin" }), /\.app bundle/);
  for (const installed of ["/opt/ardia", "/usr/lib/ardia"]) assert.throws(() => checkAppPath(installed, { platform: "linux" }), /installed/);
});

test("finishing a recording that never started is harmless", async () => {
  await linuxDeps().finishRecording("/nowhere");
});

test("an empty screen isn't painted, and one with a window is", () => {
  assert.equal(screenPainted(Buffer.alloc(100, 0)), false);
  assert.equal(screenPainted(Buffer.from([0, 0, 200, 0])), true);
  assert.equal(screenPainted(Buffer.alloc(0)), false);
});

test("Mac chords press the keys Linux binds, as chord_on in ardia-ui's tests does", () => {
  const pressed = (key) => pressAsLinux({ window: "main", actions: [{ type: "key", key }] }).actions[0].key;
  assert.equal(pressed("cmd-t"), "ctrl-t");
  assert.equal(pressed("ctrl-cmd-m"), "super-ctrl-m");
  assert.equal(pressed("ctrl-tab"), "ctrl-tab");
  const click = { actions: [{ type: "click", x: 1, y: 2 }] };
  assert.deepEqual(pressAsLinux(click), click);
  assert.deepEqual(pressAsLinux({ tab: "a" }), { tab: "a" });
});
