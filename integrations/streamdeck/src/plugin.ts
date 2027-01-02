import streamDeck from "@elgato/streamdeck";
import { Command, Scan, Setup, Slider } from "./actions.ts";
import { Flexdrum } from "./flexdrum.ts";

const app = new Flexdrum();
for (const action of [new Command(app), new Slider(app), new Setup(app), new Scan(app)]) {
  streamDeck.actions.registerAction(action);
}

// The settings of a key list what Flexdrum has: on request, and again when that changes.
const tellSettings = () => {
  void streamDeck.ui.sendToPropertyInspector({ link: app.link, catalog: app.catalog ?? null });
};
streamDeck.ui.onSendToPlugin(tellSettings);
let told = "";
app.on("change", () => {
  const now = `${app.link} ${JSON.stringify(app.catalog)}`;
  if (now === told) return;
  told = now;
  if (streamDeck.ui.action) tellSettings();
});

await streamDeck.connect();
app.start();
