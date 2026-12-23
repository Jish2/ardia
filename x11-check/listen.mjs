import { chmodSync, existsSync, rmSync } from "node:fs";
import net from "node:net";

export async function listen(display, shift, who, log) {
  const number = Number(display.slice(1)) + shift;
  const path = `/tmp/.X11-unix/X${number}`;
  if (existsSync(path)) throw new Error(`${path} is taken`);
  const lines = new Set();
  const reader = (line) => {
    let held = Buffer.alloc(0);
    let greeted = false;
    let skip = 0;
    const pad = (n) => (n + 3) & ~3;
    return (chunk) => {
      if (skip >= chunk.length) { skip -= chunk.length; return; }
      held = Buffer.concat([held, chunk.subarray(skip)]);
      skip = 0;
      if (!greeted) {
        if (held.length < 12) return;
        const hello = 12 + pad(held.readUInt16LE(6)) + pad(held.readUInt16LE(8));
        if (held.length < hello) return;
        held = held.subarray(hello);
        greeted = true;
      }
      while (held.length >= 4) {
        let length = held.readUInt16LE(2) * 4;
        if (length === 0) { if (held.length < 8) return; length = held.readUInt32LE(4) * 4; }
        if (length < 4) throw new Error("the X request stream lost its place");
        const kind = held[0];
        if ((kind === 42 || kind === 25) && held.length < length) return;
        if (kind === 42) log.push({ at: Date.now(), who, base: line.base, what: "focus", window: held.readUInt32LE(4), time: held.readUInt32LE(8) });
        if (kind === 25 && (held[12] & 0x7f) === 33) log.push({ at: Date.now(), who, what: "message", window: held.readUInt32LE(4), type: held.readUInt32LE(20), first: held.readUInt32LE(24), time: held.readUInt32LE(28) });
        if (length > held.length) { skip = length - held.length; held = Buffer.alloc(0); return; }
        held = held.subarray(length);
      }
    };
  };
  const server = net.createServer((app) => {
    const x = net.connect(`/tmp/.X11-unix/X${display.slice(1)}`);
    const line = { base: null };
    let hello = Buffer.alloc(0);
    const read = reader(line);
    let lost = false;
    lines.add(app).add(x);
    app.on("data", (chunk) => { if (!lost) try { read(chunk); } catch (error) { lost = true; log.push({ at: Date.now(), who, what: "lost", why: error.message }); } x.write(chunk); });
    x.on("data", (chunk) => {
      if (line.base === null && hello.length < 20) {
        hello = Buffer.concat([hello, chunk.subarray(0, 20)]);
        if (hello.length >= 20 && hello[0] === 1) line.base = hello.readUInt32LE(12);
      }
      app.write(chunk);
    });
    for (const [one, other] of [[app, x], [x, app]]) { one.on("error", () => other.destroy()); one.on("close", () => other.destroy()); }
  });
  await new Promise((done, failed) => server.once("error", failed).listen(path, done));
  chmodSync(path, 0o777);
  return { display: `:${number}`, close: () => { for (const line of lines) line.destroy(); server.close(); rmSync(path, { force: true }); } };
}
