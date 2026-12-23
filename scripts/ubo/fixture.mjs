import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { patchStart, SEED_PATH, UBO_SCRIPT } from "./seed.mjs";

export const FIXTURE_ENV = ["chromium", "ipaddress", "native_css_has", "ublock", "webext"];
export const FIXTURE_KEYS = ["Main", "NetFilteringEngine", "ExtFilteringEngine"].map((component) => `cache/selfie/staticArdia2${component}`);
export const FIXTURE_MANIFEST_VERSION = "1.77.4.47";
export const FIXTURE_APP_VERSION = "1.77.4b47";
const FIXTURE_START = "µb.isReadyPromise = (async function start() {\n    try {\n        await µb.restoreAdminSettings();\n    } catch (ex) {}\n})();\n";

export function fixtureSeed(overrides = {}) {
  const storage = {
    version: FIXTURE_APP_VERSION,
    selectedFilterLists: ["user-filters", "easylist"],
    assetCacheRegistry: `UOSC_1 ${FIXTURE_KEYS.map((key) => key.slice("cache/".length)).join(" ")}`,
  };
  for (const key of FIXTURE_KEYS) storage[key] = `selfie ${key} builtFrom`;
  return { env: FIXTURE_ENV, storage: { ...storage, ...overrides } };
}

export function writeSeededBlocker(dir, { seed = fixtureSeed(), loader = true } = {}) {
  mkdirSync(join(dir, "js"), { recursive: true });
  mkdirSync(join(dir, "assets"), { recursive: true });
  writeFileSync(join(dir, "manifest.json"), JSON.stringify({ manifest_version: 2, key: "k", version: FIXTURE_MANIFEST_VERSION }));
  writeFileSync(join(dir, "assets/assets.json"), JSON.stringify({ easylist: { content: "filters" }, "DEU-0": { content: "filters", off: true, lang: "de" } }));
  writeFileSync(join(dir, "js/storage.js"), FIXTURE_KEYS.map((key) => `io.toCache('${key.slice("cache/".length)}', {});`).join("\n"));
  writeFileSync(join(dir, "js/start.js"), loader ? patchStart(FIXTURE_START, readFileSync(UBO_SCRIPT, "utf8")) : FIXTURE_START);
  if (seed) {
    mkdirSync(join(dir, "ardia-seed"), { recursive: true });
    writeFileSync(join(dir, SEED_PATH), typeof seed === "string" ? seed : JSON.stringify(seed));
  }
  return dir;
}

export function writeInstalledStamp(ubo) {
  const script = readFileSync(UBO_SCRIPT, "utf8");
  const setting = (name) => new RegExp(`^${name}="([^"]+)"`, "m").exec(script)[1];
  const start = script.indexOf("contents() {");
  const contents = script.slice(start, script.indexOf("\n}\n", start) + 3);
  const held = execFileSync("bash", ["-c", `set -euo pipefail; py=python3; ${contents}contents "$1"`, "contents", join(ubo, "ext")], { encoding: "utf8" });
  writeFileSync(join(ubo, ".version"), `${setting("UBO_VERSION")}-${setting("UBO_PATCH")} ${held}`);
}
