// Writes the plugin's own images (imgs/), from the same icons as the keys: `npm run images`.
import { writeFileSync } from "node:fs";
import { commandIcon, face, OTHER } from "./faces.ts";

const dir = "org.flexdrum.streamdeck.sdPlugin/imgs";
const icons = { command: commandIcon(""), slider: OTHER.slider, setup: OTHER.setup, scan: commandIcon("Scan") };
const list = (icon: string, size: number) =>
  `${icon
    .replace(/<!--.*?-->\s*/s, "")
    .replace(/class="[^"]*"\s*/, "")
    .replace(/width="24"/, `width="${size}"`)
    .replace(/height="24"/, `height="${size}"`)
    .replace("currentColor", "#ffffff")
    .trim()}\n`;
for (const [name, icon] of Object.entries(icons)) {
  writeFileSync(`${dir}/${name}.svg`, list(icon, 20));
  writeFileSync(`${dir}/${name}-key.svg`, `${face({ icon })}\n`);
}
writeFileSync(`${dir}/slider-dial.svg`, list(OTHER.slider, 72));
writeFileSync(`${dir}/category.svg`, list(commandIcon("Scan"), 28));
