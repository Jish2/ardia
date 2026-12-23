import { readFileSync } from "node:fs";
import { unusable } from "./traces.mjs";

export function rehearsed(run) {
  if (run.problem) return [run.problem.split("\n")[0]];
  const { browsing, inspecting, farBehind } = run.listeners;
  const why = [];
  for (const [what, part] of Object.entries({ "following tabs": browsing, "following a tab's DevTools": inspecting, "far behind": farBehind })) if (part?.problem) why.push(`${what}: ${part.problem}`);
  for (const [what, { problem, pause }] of Object.entries({ "following tabs": browsing, "following a tab's DevTools": inspecting })) {
    if (!problem && !(pause.events > 0 && pause.ms >= 3_000)) why.push(`${what}: ${pause.events} events came in during a pause of ${pause.ms} ms`);
  }
  if (farBehind && !farBehind.problem && farBehind.far.received >= farBehind.sent) why.push(`far behind: it got all ${farBehind.sent} events, so it never fell behind`);
  if (!run.traces.some((trace) => !unusable(trace))) why.push(`no valid trace: ${run.traces.map(unusable).join("; ")}`);
  return why;
}

if (process.argv[1]?.endsWith("rehearse.mjs")) {
  const why = rehearsed(JSON.parse(readFileSync(process.argv[2], "utf8")));
  console.log(why.length ? `REHEARSAL FAILED: ${why.join(" | ")}` : "REHEARSAL PASSED");
  process.exit(why.length ? 1 : 0);
}
