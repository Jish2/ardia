import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const folder = mkdtempSync(join(tmpdir(), "scratch-git-"));
process.on("exit", () => rmSync(folder, { recursive: true, force: true }));

export const SCRATCH_GIT_CONFIG = join(folder, "config");
writeFileSync(SCRATCH_GIT_CONFIG, "[maintenance]\n\tauto = false\n[gc]\n\tauto = 0\n[receive]\n\tautogc = false\n");
process.env.GIT_CONFIG_GLOBAL = SCRATCH_GIT_CONFIG;
