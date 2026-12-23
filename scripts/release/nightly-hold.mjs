import { held } from "../agent/ci-lane.mjs";

export const HOLD_MINUTES = 60;

const ownReason = (version, run) => `Nightly ${version}, Release run ${run}`;
const clock = (until) => `${new Date(until).toISOString().slice(11, 16)} UTC`;
const firstLine = (text) => String(text).trim().split("\n")[0].slice(0, 160);

function look(io) {
  const seen = io.lane.look();
  if (seen.lane.unread) throw new Error(`the switch couldn't be read: ${seen.lane.unread}`);
  return seen;
}

export function holdCi(io, version, run) {
  try {
    const { lane, at } = look(io);
    if (held(lane, io.now()) && !lane.reason.startsWith(ownReason(version, ""))) return io.say(`CI is already held until ${clock(lane.until)} (${lane.reason}); that hold stays as it is`);
    const until = new Date(io.now() + HOLD_MINUTES * 60_000).toISOString();
    io.lane.write({ mode: "release", reason: ownReason(version, run), until }, at);
    io.say(`Other agents' checks on CI wait for this build, until ${clock(until)} at the latest`);
  } catch (error) {
    io.say(`CI isn't held for this build, which goes on as usual: ${firstLine(error.message)}`);
  }
}

export function reviewHold(io, version, runs, mayWrite) {
  try {
    const { lane, at } = look(io);
    const run = lane.mode === "release" && runs.find(({ id }) => lane.reason === ownReason(version, id));
    if (!run) return;
    const [holding, building] = [held(lane, io.now()), run.status !== "completed"];
    if (holding && building) io.say(`Other agents' checks on CI wait for run ${run.id}, until ${clock(lane.until)} at the latest`);
    else if (building) io.say(`The hold on CI ended at ${clock(lane.until)}: other agents' checks start again while run ${run.id} is still building`);
    else if (holding && !mayWrite) io.say(`Run ${run.id} has ended, but CI is held for it until ${clock(lane.until)}: the next --go or --publish gives it back`);
    else if (holding) {
      io.lane.write({ mode: "normal" }, at);
      io.say(`Run ${run.id} has ended: other agents' checks on CI start again`);
    }
  } catch (error) {
    io.say(`The hold on CI is left as it is, and ends by itself: ${firstLine(error.message)}`);
  }
}
