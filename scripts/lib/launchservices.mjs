import { spawnSync } from "node:child_process";
import { existsSync, lstatSync, readdirSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const SYSTEM_LSREGISTER = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

export const lsregisterTool = () => process.env.ARDIA_LSREGISTER || SYSTEM_LSREGISTER;
export const installedApp = () => process.env.ARDIA_INSTALLED_APP || "/Applications/Ardia.app";

const realOrResolved = (path) => {
  try {
    return realpathSync(path);
  } catch {
    return resolve(path);
  }
};

const inside = (path, folder) => path.toLowerCase().startsWith(`${folder.toLowerCase().replace(/\/+$/, "")}/`);

export function installedCopy(app, installed = installedApp(), home = process.env.ARDIA_LS_HOME || homedir()) {
  const real = realOrResolved(app);
  if (real === realOrResolved(installed)) return true;
  const folders = ["/Applications", join(home, "Applications")].flatMap((folder) => [folder, realOrResolved(folder)]);
  return folders.some((folder) => inside(real, folder));
}

function spawnFailure(result) {
  if (!result || typeof result !== "object") return null;
  if (result.error) return result.error.message || String(result.error);
  if (result.signal) return `terminated by ${result.signal}`;
  if (typeof result.status === "number" && result.status !== 0) return `exited ${result.status}`;
  return null;
}

const NOT_LISTED = "-10814";

function appsBelow(folder, failures) {
  let entries = [];
  try {
    entries = readdirSync(folder, { withFileTypes: true });
  } catch (error) {
    failures.push({ action: "read", path: folder, reason: error.message });
  }
  return entries
    .filter((entry) => entry.isDirectory())
    .map((entry) => join(folder, entry.name))
    .flatMap((path) => (path.endsWith(".app") ? [path, ...appsBelow(path, failures)] : appsBelow(path, failures)));
}

function helpersIn(app, failures) {
  if (!lstatSync(app, { throwIfNoEntry: false })?.isDirectory()) return [];
  return appsBelow(realpathSync(app), failures);
}

function forgetHelpers(app, { tool, run, timeout }) {
  const failures = [];
  for (const helper of helpersIn(app, failures)) {
    const result = run(tool, ["-u", helper], { encoding: "utf8", stdio: ["ignore", "ignore", "pipe"], timeout });
    const failure = spawnFailure(result);
    if (failure && !result.stderr?.includes(`${helper}: ${NOT_LISTED}`)) failures.push({ action: "unregister", path: helper, reason: failure });
  }
  return failures;
}

export function forgetAppsChecked(apps, { tool = lsregisterTool(), installed = installedApp(), home, run = spawnSync, timeout = 15_000 } = {}) {
  if (!existsSync(tool)) return { ok: true, forgotten: [], failures: [] };
  const forgotten = [];
  const failures = [];
  for (const given of apps) {
    const app = given?.replace(/\/+$/, "");
    if (!app?.endsWith(".app") || installedCopy(app, installed, home)) continue;
    try {
      failures.push(...forgetHelpers(app, { tool, run, timeout }));
      const failure = spawnFailure(run(tool, ["-u", app], { stdio: "ignore", timeout }));
      if (failure) failures.push({ action: "unregister", path: app, reason: failure });
      else forgotten.push(app);
    } catch (error) {
      failures.push({ action: "unregister", path: app, reason: error?.message ?? String(error) });
    }
  }
  if (existsSync(installed)) {
    try {
      const failure = spawnFailure(run(tool, ["-f", installed], { stdio: "ignore", timeout }));
      if (failure) failures.push({ action: "reclaim", path: installed, reason: failure });
    } catch (error) {
      failures.push({ action: "reclaim", path: installed, reason: error?.message ?? String(error) });
    }
  }
  return { ok: failures.length === 0, forgotten, failures };
}

export function forgetApps(apps, options = {}) {
  return forgetAppsChecked(apps, options).forgotten;
}
