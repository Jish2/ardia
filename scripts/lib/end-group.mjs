import { once } from "node:events";
import { groupAlive } from "./pid.mjs";

export async function endGroup(child, patience = 10_000) {
  if (child.pid === undefined) return;
  const running = child.exitCode === null && child.signalCode === null;
  const exited = running ? once(child, "exit") : null;
  if (running) child.kill("SIGKILL");
  for (const deadline = Date.now() + patience; groupAlive(child.pid); ) {
    if (Date.now() > deadline) throw new Error(`the process group of ${child.spawnargs.join(" ").slice(0, 200)} (${child.pid}) still runs`);
    try {
      process.kill(-child.pid, "SIGKILL");
    } catch (error) {
      if (error.code !== "ESRCH" && error.code !== "EPERM") throw error;
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  await exited;
}
