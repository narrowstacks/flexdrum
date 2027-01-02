// A Flexdrum and a Stream Deck app that stand in for the real ones.
import { spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { WebSocketServer, type WebSocket } from "ws";
import type { Catalog, Request, State } from "../src/flexdrum.ts";

export const CATALOG: Catalog = {
  protocol: 1,
  commands: [
    { id: "Scan", name: "Scan", group: "Scanner" },
    { id: "ToggleGrid", name: "Show Grid", group: "View" },
  ],
  sliders: [{ id: "exp", name: "Exposure", group: "Light" }],
  setups: [{ id: "flexdrum/vivid", name: "Vivid", group: "Standard" }],
};

export const STATE: State = {
  window: true,
  off: [],
  on: [],
  sliders: { exp: { value: "+0.00 EV", at: 0.5 } },
  scan: { busy: false, percent: null, caption: "" },
};

/** Waits until `is` gives something, at most 5 seconds. */
export async function until<T>(is: () => T | undefined | false, what: string): Promise<T> {
  const end = Date.now() + 5000;
  for (;;) {
    const got = is();
    if (got) return got;
    if (Date.now() > end) throw new Error(`waited for ${what}`);
    await new Promise((r) => setTimeout(r, 10));
  }
}

export class FakeFlexdrum {
  readonly folder = mkdtempSync(join(tmpdir(), "fxd-"));
  readonly asked: Request[] = [];
  /** How long an answer takes. */
  slow = 0;
  refuse = false;
  #watchers: Socket[] = [];
  #server = createServer((socket) => {
    socket.on("error", () => undefined);
    createInterface({ input: socket }).on("line", (line) => {
      const request = JSON.parse(line);
      if (request.do === "watch") {
        this.#watchers.push(socket);
        socket.write(`${JSON.stringify({ catalog: CATALOG })}\n${JSON.stringify({ state: STATE })}\n`);
        return;
      }
      this.asked.push(request);
      const answer = this.refuse ? { error: "not-now" } : { ok: true };
      setTimeout(() => socket.write(`${JSON.stringify(answer)}\n`), this.slow);
    });
  });

  async open(protocol = 1): Promise<void> {
    const address =
      process.platform === "win32" ? `\\\\.\\pipe\\fxd-test-${process.pid}-${Date.now()}` : join(this.folder, "s");
    await new Promise<void>((r) => this.#server.listen(address, r));
    writeFileSync(join(this.folder, "control.json"), JSON.stringify({ protocol, address }));
  }

  tell(change: Partial<State>): void {
    for (const w of this.#watchers) w.write(`${JSON.stringify({ state: { ...STATE, ...change } })}\n`);
  }

  close(): void {
    this.#server.close();
    for (const w of this.#watchers) w.destroy();
  }

  clean(): void {
    this.close();
    rmSync(this.folder, { recursive: true, force: true });
  }
}

type Sent = { event: string; context: string; payload: any };

/** Runs the built plugin as the Stream Deck app does, and keeps what it sends. */
export class FakeStreamDeck {
  readonly sent: Sent[] = [];
  #server = new WebSocketServer({ port: 0, host: "127.0.0.1" });
  #plugin: ChildProcess | undefined;
  #socket: WebSocket | undefined;

  async run(folder: string): Promise<void> {
    this.#server.on("connection", (socket) => {
      socket.on("message", (data) => {
        const message = JSON.parse(String(data));
        if (message.event === "registerPlugin") this.#socket = socket;
        else this.sent.push(message);
      });
    });
    await until(() => this.#server.address(), "the server");
    const { port } = this.#server.address() as { port: number };
    const info = {
      application: { font: "", language: "en", platform: "mac", platformVersion: "15", version: "7.1.0" },
      colors: {},
      devicePixelRatio: 2,
      devices: [{ id: "deck", name: "Stream Deck +", size: { columns: 4, rows: 2 }, type: 7 }],
      plugin: { uuid: "org.flexdrum.streamdeck", version: "0.1.0.0" },
    };
    const args = ["-port", port, "-pluginUUID", "plugin", "-registerEvent", "registerPlugin", "-info", JSON.stringify(info)];
    this.#plugin = spawn(process.execPath, ["bin/plugin.js", ...args.map(String)], {
      cwd: "org.flexdrum.streamdeck.sdPlugin",
      env: { ...process.env, FLEXDRUM_CONFIG_DIR: folder },
      stdio: "inherit",
    });
    await until(() => this.#socket, "the plugin");
  }

  event(event: string, action: string, context: string, settings: object, more: object = {}): void {
    const controller = context.startsWith("dial") ? "Encoder" : "Keypad";
    const payload = { settings, controller, coordinates: { column: 0, row: 0 }, isInMultiAction: false, state: 0, ...more };
    const message = { event, action: `org.flexdrum.streamdeck.${action}`, context, device: "deck", payload };
    this.#socket?.send(JSON.stringify(message));
  }

  last(event: string, context: string): any {
    return this.sent.findLast((m) => m.event === event && m.context === context)?.payload;
  }

  stop(): void {
    this.#plugin?.kill();
    this.#server.close();
    this.#socket?.terminate();
  }
}
