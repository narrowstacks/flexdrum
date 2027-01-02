// The connection to the Flexdrum that runs on this computer. docs/control-protocol.md has the
// messages.
import { EventEmitter } from "node:events";
import { readFile } from "node:fs/promises";
import { connect, type Socket } from "node:net";
import { homedir } from "node:os";
import { join } from "node:path";
import { createInterface, type Interface } from "node:readline";

const PROTOCOL = 1;
const RETRY_MS = 2000;
/** A Flexdrum that does not answer for this long hangs. */
const ANSWER_MS = 5000;

export type Named = { id: string; name: string; group: string };
export type Catalog = { protocol: number; commands: Named[]; sliders: Named[]; setups: Named[] };
export type State = {
  window: boolean;
  off: string[];
  on: string[];
  sliders: Record<string, { value: string; at: number }>;
  scan: { busy: boolean; percent: number | null; caption: string };
};
export type Request =
  | { do: "command"; name: string }
  | { do: "step"; slider: string; steps: number }
  | { do: "reset"; slider: string }
  | { do: "setup"; id: string };

/** "other-version": Flexdrum and the plugin do not understand each other. */
export type Link = "off" | "on" | "other-version";

/** The same folder as the app's `ConfigDir::resolve`. */
export function configFolder(env = process.env, platform = process.platform, home = homedir()): string {
  if (env.FLEXDRUM_CONFIG_DIR) return env.FLEXDRUM_CONFIG_DIR;
  switch (platform) {
    case "darwin":
      return join(home, "Library", "Application Support", "Flexdrum");
    case "win32":
      return join(env.APPDATA ?? join(home, "AppData", "Roaming"), "Flexdrum");
    default:
      return join(env.XDG_CONFIG_HOME ?? join(home, ".config"), "Flexdrum");
  }
}

/** Emits "change" when the link, the catalog or the state changed. */
export class Flexdrum extends EventEmitter<{ change: [] }> {
  link: Link = "off";
  catalog: Catalog | undefined;
  state: State | undefined;
  #folder: string;
  #asking: Promise<unknown> = Promise.resolve();
  #asks: { socket: Socket; lines: Interface } | undefined;
  #watch: Socket | undefined;
  #retry: NodeJS.Timeout | undefined;
  #stopped = false;

  constructor(folder = configFolder()) {
    super();
    this.#folder = folder;
  }

  /** Connects, and again each time that the connection ends, until `stop`. */
  start(): void {
    void this.#follow();
  }

  stop(): void {
    this.#stopped = true;
    clearTimeout(this.#retry);
    this.#watch?.destroy();
    this.#asks?.socket.destroy();
  }

  /** True when Flexdrum did it. One request at a time, in order. */
  ask(request: Request): Promise<boolean> {
    const answer = this.#asking.then(() => this.#ask(request));
    this.#asking = answer.catch(() => undefined);
    return answer.catch(() => false);
  }

  async #ask(request: Request): Promise<boolean> {
    if (this.link !== "on") return false;
    if (!this.#asks) {
      const socket = await this.#connect();
      this.#asks = { socket, lines: createInterface({ input: socket }) };
    }
    const { socket, lines } = this.#asks;
    const line = await new Promise<string>((resolve, reject) => {
      const late = setTimeout(() => socket.destroy(), ANSWER_MS);
      const end = (then: () => void) => {
        clearTimeout(late);
        lines.off("line", answered);
        socket.off("close", closed);
        then();
      };
      const answered = (text: string) => end(() => resolve(text));
      const closed = () => end(() => reject(new Error("closed")));
      lines.on("line", answered);
      socket.on("close", closed);
      socket.write(`${JSON.stringify(request)}\n`);
    });
    return JSON.parse(line).ok === true;
  }

  async #connect(): Promise<Socket> {
    const { protocol, address } = JSON.parse(await readFile(join(this.#folder, "control.json"), "utf8"));
    if (protocol !== PROTOCOL) throw new OtherVersion();
    return new Promise((resolve, reject) => {
      const socket = connect(address);
      socket.once("connect", () => resolve(socket));
      socket.on("error", reject);
      socket.on("close", () => {
        if (this.#asks?.socket === socket) this.#asks = undefined;
      });
    });
  }

  async #follow(): Promise<void> {
    try {
      const socket = (this.#watch = await this.#connect());
      if (this.#stopped) return void socket.destroy();
      socket.once("close", () => this.#ended("off"));
      createInterface({ input: socket }).on("line", (line) => this.#heard(JSON.parse(line)));
      socket.write('{"do":"watch"}\n');
    } catch (e) {
      this.#ended(e instanceof OtherVersion ? "other-version" : "off");
    }
  }

  #heard(message: { catalog?: Catalog; state?: State }): void {
    if (message.catalog) this.catalog = message.catalog;
    if (message.state) {
      this.state = message.state;
      this.link = "on";
    }
    this.emit("change");
  }

  #ended(link: Link): void {
    if (this.#stopped) return;
    this.#asks?.socket.destroy();
    this.state = undefined;
    if (this.link !== link) {
      this.link = link;
      this.emit("change");
    }
    this.#retry = setTimeout(() => void this.#follow(), RETRY_MS);
  }
}

class OtherVersion extends Error {}
