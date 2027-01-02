// The built plugin between a stand-in Stream Deck app and a stand-in Flexdrum.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { face, wrap } from "../src/faces.ts";
import { configFolder } from "../src/flexdrum.ts";
import { FakeFlexdrum, FakeStreamDeck, until } from "./fakes.ts";

const app = new FakeFlexdrum();
const deck = new FakeStreamDeck();
const grid = { id: "ToggleGrid", name: "Grid (old name)" };
const exposure = { id: "exp", name: "Exposure" };

before(async () => {
  await app.open();
  await deck.run(app.folder);
});
after(() => {
  deck.stop();
  app.clean();
});

const title = (context: string) => deck.last("setTitle", context)?.title;
const image = (context: string) => decodeURIComponent(deck.last("setImage", context)?.image ?? "");

test("a command key has the app's name, does the command and lights up", async () => {
  deck.event("willAppear", "command", "key-1", grid);
  await until(() => title("key-1") === "Show Grid", "the name");
  const plain = image("key-1");
  deck.event("keyDown", "command", "key-1", grid);
  await until(() => app.asked.length === 1, "the request");
  assert.deepEqual(app.asked.pop(), { do: "command", name: "ToggleGrid" });
  app.tell({ on: ["ToggleGrid"] });
  await until(() => image("key-1") !== plain, "the lit key");
});

test("a quick turn of a dial goes as few requests and loses no tick", async () => {
  deck.event("willAppear", "slider", "dial-1", exposure);
  await until(() => deck.last("setFeedback", "dial-1")?.title === "Exposure", "the strip");
  app.slow = 50;
  for (let i = 0; i < 20; i++) deck.event("dialRotate", "slider", "dial-1", exposure, { ticks: 1, pressed: false });
  const sum = () => app.asked.reduce((n, r) => n + (r.do === "step" ? r.steps : 0), 0);
  await until(() => sum() === 20, "20 steps");
  assert.ok(app.asked.length < 10, `${app.asked.length} requests`);
  app.slow = 0;
  app.asked.length = 0;
  app.tell({ sliders: { exp: { value: "+1.00 EV", at: 0.75 } } });
  await until(() => deck.last("setFeedback", "dial-1").value.value === "+1.00 EV", "the value");
  assert.equal(deck.last("setFeedback", "dial-1").indicator.value, 75);
  deck.event("dialDown", "slider", "dial-1", exposure);
  await until(() => app.asked.length === 1, "the reset");
  assert.deepEqual(app.asked.pop(), { do: "reset", slider: "exp" });
});

test("a press after a quick turn leaves the slider at its start", async () => {
  app.slow = 50;
  for (let i = 0; i < 5; i++) deck.event("dialRotate", "slider", "dial-1", exposure, { ticks: 1, pressed: false });
  deck.event("dialDown", "slider", "dial-1", exposure);
  await until(() => app.asked.some((r) => r.do === "reset"), "the reset");
  await new Promise((r) => setTimeout(r, 200));
  assert.equal(app.asked.at(-1)?.do, "reset");
  app.slow = 0;
  app.asked.length = 0;
});

test("a key that is held down goes on until it is let go", async () => {
  const down = { ...exposure, way: "down", steps: 5 };
  deck.event("willAppear", "slider", "key-2", down);
  deck.event("keyDown", "slider", "key-2", down);
  await until(() => app.asked.length >= 3, "the repeats");
  deck.event("keyUp", "slider", "key-2", down);
  await new Promise((r) => setTimeout(r, 150));
  const n = app.asked.length;
  assert.deepEqual(app.asked[0], { do: "step", slider: "exp", steps: -5 });
  await new Promise((r) => setTimeout(r, 250));
  assert.equal(app.asked.length, n);
  app.asked.length = 0;
});

test("the scan key shows how far the scan is", async () => {
  deck.event("willAppear", "scan", "key-3", {});
  await until(() => title("key-3") === "Scan", "the name");
  app.tell({ off: ["Scan"], scan: { busy: true, percent: 42, caption: "1/2" } });
  await until(() => title("key-3") === "42%", "the progress");
});

test("what Flexdrum refuses shows an alert", async () => {
  app.refuse = true;
  deck.event("willAppear", "setup", "key-4", { id: "flexdrum/vivid" });
  deck.event("keyDown", "setup", "key-4", { id: "flexdrum/vivid" });
  await until(() => deck.sent.some((m) => m.event === "showAlert" && m.context === "key-4"), "the alert");
  app.refuse = false;
});

test("the settings get the lists", async () => {
  deck.event("propertyInspectorDidAppear", "command", "key-1", grid);
  deck.event("sendToPlugin", "command", "key-1", {}, { ask: "catalog" });
  const message = await until(() => deck.sent.find((m) => m.event === "sendToPropertyInspector"), "the lists");
  assert.equal(message.payload.link, "on");
  assert.equal(message.payload.catalog.setups[0].name, "Vivid");
});

test("after Flexdrum closes the keys keep their names and alert", async () => {
  app.close();
  await until(() => deck.last("setFeedback", "dial-1").value.value === "Closed", "the closed strip");
  assert.equal(title("key-1"), "Show Grid");
  deck.event("keyDown", "command", "key-1", grid);
  await until(() => deck.sent.some((m) => m.event === "showAlert" && m.context === "key-1"), "the alert");
});

test("the config folder is the app's", () => {
  assert.equal(configFolder({ FLEXDRUM_CONFIG_DIR: "/x" }, "darwin", "/h"), "/x");
  assert.match(configFolder({}, "darwin", "/Users/a"), /Application Support.Flexdrum$/);
  assert.match(configFolder({ APPDATA: "/roam" }, "win32", "/h"), /^.roam.Flexdrum$/);
});

test("titles fit on a key", () => {
  assert.equal(wrap("Preview and Scan"), "Preview and\nScan");
  assert.equal(wrap("Show or Hide the Densitometer", 2), "Show or\nHide the\u2026");
  assert.match(face({ icon: "<svg><path/></svg>", percent: 50 }), /width="56"/);
});
