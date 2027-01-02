// The plugin's four actions. Each one draws what Flexdrum shows, and asks Flexdrum to do the work.
import {
  SingletonAction,
  type Action,
  type DialAction,
  type DialRotateEvent,
  type DidReceiveSettingsEvent,
  type KeyDownEvent,
  type WillAppearEvent,
  type WillDisappearEvent,
} from "@elgato/streamdeck";
import { commandIcon, face, OTHER, wrap, type Look } from "./faces.ts";
import type { Flexdrum, Named, Request } from "./flexdrum.ts";

/** What the person chose in the key's settings. The name shows while Flexdrum is closed. */
type Chosen = { id?: string; name?: string };
type SliderSettings = Chosen & { way?: "up" | "down" | "reset"; steps?: number | string };

const NOT_RUNNING = "Flexdrum is closed";
const OTHER_VERSION = "Update the plugin";
/** A key that is held down repeats, as on a keyboard. */
const HOLD_MS = 400;
const REPEAT_MS = 100;

type Place<T extends Chosen> = { action: Action<T>; settings: T; drawn: string };

abstract class Live<T extends Chosen> extends SingletonAction<T> {
  protected readonly app: Flexdrum;
  protected readonly places = new Map<string, Place<T>>();

  constructor(app: Flexdrum) {
    super();
    this.app = app;
    app.on("change", () => {
      for (const place of this.places.values()) this.#draw(place);
    });
  }

  override onWillAppear({ action, payload }: WillAppearEvent<T>): void {
    const place = { action, settings: payload.settings, drawn: "" };
    this.places.set(action.id, place);
    this.#draw(place);
  }

  override onWillDisappear({ action }: WillDisappearEvent<T>): void {
    this.places.delete(action.id);
  }

  override onDidReceiveSettings({ action, payload }: DidReceiveSettingsEvent<T>): void {
    const place = this.places.get(action.id);
    if (!place) return;
    place.settings = payload.settings;
    this.#draw(place);
  }

  protected abstract look(settings: T): Look & { title: string };

  /** The touch strip over a dial. */
  protected strip(_settings: T): { title: string; value: string; at: number; on: boolean } | undefined {
    return undefined;
  }

  /** Only what changed goes to the Stream Deck, which takes ten updates a second. */
  #draw(place: Place<T>): void {
    const { action, settings } = place;
    if (action.isKey()) {
      const { title, ...look } = this.look(settings);
      const image = face(look);
      const now = title + image;
      if (now === place.drawn) return;
      place.drawn = now;
      void action.setImage(`data:image/svg+xml,${encodeURIComponent(image)}`);
      void action.setTitle(title);
    } else if (action.isDial()) {
      const strip = this.strip(settings);
      const now = JSON.stringify(strip);
      if (!strip || now === place.drawn) return;
      place.drawn = now;
      const opacity = strip.on ? 1 : 0.4;
      void action.setFeedback({
        title: strip.title,
        value: { value: strip.value, opacity },
        indicator: { value: Math.round(strip.at * 100), opacity, bar_fill_c: "#f2a93b" },
      });
    }
  }

  protected async run(action: { showAlert(): Promise<void> }, request: Request | undefined): Promise<void> {
    if (!request || !(await this.app.ask(request))) await action.showAlert();
  }

  /** The name in the app's language now, else the one from when the person chose it. */
  protected nameOf(list: Named[] | undefined, { id, name }: Chosen): string | undefined {
    return list?.find((n) => n.id === id)?.name ?? name;
  }

  protected offline(): string | undefined {
    if (this.app.link === "other-version") return OTHER_VERSION;
    return this.app.link === "on" ? undefined : NOT_RUNNING;
  }

  protected commandWorks(id: string): boolean {
    const { state } = this.app;
    return !!state?.window && !state.off.includes(id);
  }
}

/** Any command of Flexdrum's menus. */
export class Command extends Live<Chosen> {
  override readonly manifestId = "org.flexdrum.streamdeck.command";

  protected look(chosen: Chosen) {
    const id = chosen.id ?? "";
    return {
      icon: commandIcon(id),
      title: wrap(this.nameOf(this.app.catalog?.commands, chosen) ?? "Command"),
      on: !!this.app.state?.on.includes(id),
      dim: !this.commandWorks(id),
    };
  }

  override onKeyDown({ action, payload }: KeyDownEvent<Chosen>): Promise<void> {
    const { id } = payload.settings;
    return this.run(action, id ? { do: "command", name: id } : undefined);
  }
}

/** A setup, applied to the selected pictures. */
export class Setup extends Live<Chosen> {
  override readonly manifestId = "org.flexdrum.streamdeck.setup";

  protected look(chosen: Chosen) {
    return {
      icon: OTHER.setup,
      title: wrap(this.nameOf(this.app.catalog?.setups, chosen) ?? "Setup"),
      // Sliders work in the same places as setups: with a picture open and no sheet over it.
      dim: Object.keys(this.app.state?.sliders ?? {}).length === 0,
    };
  }

  override onKeyDown({ action, payload }: KeyDownEvent<Chosen>): Promise<void> {
    const { id } = payload.settings;
    return this.run(action, id ? { do: "setup", id } : undefined);
  }
}

/** Starts a scan or a preview, and shows how far the scan is. */
export class Scan extends Live<Chosen> {
  override readonly manifestId = "org.flexdrum.streamdeck.scan";

  protected look(chosen: Chosen) {
    const id = chosen.id ?? "Scan";
    const scan = this.app.state?.scan;
    const name = this.nameOf(this.app.catalog?.commands, { id, name: chosen.name }) ?? "Scan";
    return {
      icon: commandIcon(id),
      title: scan?.percent == null ? wrap(name) : `${scan.percent}%`,
      on: !!scan?.busy,
      dim: !scan?.busy && !this.commandWorks(id),
      percent: scan?.percent,
    };
  }

  /** A press during a scan does nothing: Flexdrum refuses it, so no scan stops by accident. */
  override onKeyDown({ action, payload }: KeyDownEvent<Chosen>): Promise<void> {
    return this.run(action, { do: "command", name: payload.settings.id ?? "Scan" });
  }
}

/** A slider on a dial, or a step of it on a key. */
export class Slider extends Live<SliderSettings> {
  override readonly manifestId = "org.flexdrum.streamdeck.slider";
  /** Steps that wait for the answer to the ones before. */
  readonly #turned = new Map<string, number>();
  readonly #held = new Map<string, NodeJS.Timeout>();

  protected look(chosen: SliderSettings) {
    const now = chosen.id ? this.app.state?.sliders[chosen.id] : undefined;
    const name = this.nameOf(this.app.catalog?.sliders, chosen) ?? "Slider";
    return {
      icon: chosen.id ? OTHER[chosen.way ?? "up"] : OTHER.slider,
      title: now ? `${wrap(name, 1)}\n${now.value}` : wrap(name),
      dim: !now,
    };
  }

  protected override strip(chosen: SliderSettings) {
    const now = chosen.id ? this.app.state?.sliders[chosen.id] : undefined;
    return {
      title: this.nameOf(this.app.catalog?.sliders, chosen) ?? "Choose a slider",
      value: now?.value ?? (this.offline() ? "Closed" : "Not now"),
      at: now?.at ?? 0,
      on: !!now,
    };
  }

  override onDialRotate({ action, payload }: DialRotateEvent<SliderSettings>): Promise<void> {
    return this.#step(action, payload.settings, payload.ticks);
  }

  override onDialDown({ action, payload }: { action: DialAction<SliderSettings>; payload: { settings: SliderSettings } }) {
    return this.#reset(action, payload.settings);
  }

  override onKeyDown({ action, payload }: KeyDownEvent<SliderSettings>): Promise<void> {
    const { settings } = payload;
    if (settings.way === "reset") return this.#reset(action, settings);
    const ticks = settings.way === "down" ? -1 : 1;
    // A multi action has no key to hold down.
    if (!payload.isInMultiAction) {
      this.#release(action.id);
      const repeat = () => {
        void this.#step(action, settings, ticks);
        this.#held.set(action.id, setTimeout(repeat, REPEAT_MS));
      };
      this.#held.set(action.id, setTimeout(repeat, HOLD_MS));
    }
    return this.#step(action, settings, ticks);
  }

  override onKeyUp({ action }: { action: { id: string } }): void {
    this.#release(action.id);
  }

  override onWillDisappear(ev: WillDisappearEvent<SliderSettings>): void {
    // A key that left with its page sends no key up.
    this.#release(ev.action.id);
    super.onWillDisappear(ev);
  }

  #release(id: string): void {
    clearTimeout(this.#held.get(id));
    this.#held.delete(id);
  }

  #reset(action: { id: string; showAlert(): Promise<void> }, { id }: SliderSettings): Promise<void> {
    // Turns from before the press do not go after the reset.
    if (this.#turned.has(action.id)) this.#turned.set(action.id, 0);
    return this.run(action, id ? { do: "reset", slider: id } : undefined);
  }

  /** A quick turn gives many events: those that come while Flexdrum works go as one request. */
  async #step(
    action: { id: string; showAlert(): Promise<void> },
    { id, steps }: SliderSettings,
    ticks: number,
  ): Promise<void> {
    const waiting = this.#turned.get(action.id);
    this.#turned.set(action.id, (waiting ?? 0) + ticks * (Number(steps) || 1));
    if (waiting !== undefined) return;
    try {
      for (let sum = this.#turned.get(action.id); sum; sum = this.#turned.get(action.id)) {
        this.#turned.set(action.id, 0);
        if (!id || !(await this.app.ask({ do: "step", slider: id, steps: sum }))) {
          this.#release(action.id);
          await action.showAlert();
          return;
        }
      }
    } finally {
      this.#turned.delete(action.id);
    }
  }
}
