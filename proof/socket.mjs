import net from "node:net";

const PROTOCOL = 4;
let connections = 0;

export class Program {
  static async connect(path) {
    const socket = net.createConnection(path);
    await new Promise((done, failed) => socket.once("connect", done).once("error", failed));
    const program = new Program(socket);
    const counted = ++connections;
    const greeting = await program.ask("hello", { protocol: PROTOCOL });
    program.number = greeting?.connection ?? counted;
    return program;
  }

  constructor(socket) {
    Object.assign(this, { socket, text: "", id: 0, waiting: new Map(), events: [], ended: null });
    socket.setEncoding("utf8");
    socket.on("data", (chunk) => this.read(chunk));
    socket.on("error", (error) => this.end(error.message));
    socket.on("close", () => this.end("closed"));
  }

  end(why) {
    this.ended ??= why;
    for (const { failed } of this.waiting.values()) failed(new Error(`the connection ended: ${why}`));
    this.waiting.clear();
  }

  read(chunk) {
    const lines = (this.text + chunk).split("\n");
    this.text = lines.pop();
    for (const line of lines.filter(Boolean)) {
      const message = JSON.parse(line);
      if (typeof message.event === "string") this.events.push({ ...message, line, bytes: Buffer.byteLength(line) + 1, at: Date.now() });
      const waiter = this.waiting.get(message.id);
      if (!waiter) continue;
      this.waiting.delete(message.id);
      if (message.error) waiter.failed(new Error(`${waiter.method}: ${message.error.code}: ${message.error.message}`));
      else waiter.done(message.result);
    }
  }

  ask(method, params = {}, within = 30_000) {
    if (this.ended) return Promise.reject(new Error(`${method}: the connection ended: ${this.ended}`));
    const id = ++this.id;
    return new Promise((done, failed) => {
      const timer = setTimeout(() => this.waiting.delete(id) && failed(new Error(`${method}: no answer within ${within} ms`)), within);
      const once = (settle) => (value) => (clearTimeout(timer), settle(value));
      this.waiting.set(id, { method, done: once(done), failed: once(failed) });
      this.socket.write(`${JSON.stringify({ id, method, params })}\n`);
    });
  }
}
