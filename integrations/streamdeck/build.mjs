// Bundles the plugin into the .sdPlugin folder, with the licenses of the packages in the bundle.
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { build } from "esbuild";

const out = "org.flexdrum.streamdeck.sdPlugin";
const { metafile } = await build({
  entryPoints: ["src/plugin.ts"],
  bundle: true,
  platform: "node",
  target: "node24",
  format: "esm",
  outfile: `${out}/bin/plugin.js`,
  // `ws` is CommonJS and asks for Node's modules with require().
  banner: { js: 'import { createRequire } from "node:module"; const require = createRequire(import.meta.url);' },
  // The ES modules, so only the icons that the plugin uses go in.
  mainFields: ["module", "main"],
  legalComments: "none",
  metafile: true,
});
// Node reads bin/plugin.js as an ES module.
writeFileSync(`${out}/bin/package.json`, '{ "type": "module" }\n');

const used = Object.values(metafile.outputs).flatMap((o) =>
  Object.entries(o.inputs).filter(([, i]) => i.bytesInOutput > 0).map(([path]) => path),
);
const packages = new Set(
  used.flatMap((p) => p.match(/^.*node_modules\/(?:@[^/]+\/)?[^/]+/)?.[0] ?? []),
);
const texts = [...packages].sort().map((dir) => {
  const { name, version, license } = JSON.parse(readFileSync(`${dir}/package.json`, "utf8"));
  const file = readdirSync(dir).find((f) => /^licen[cs]e/i.test(f));
  if (!file || !existsSync(`${dir}/${file}`)) throw new Error(`${name} has no license file`);
  return `${name} ${version} (${license})\n\n${readFileSync(`${dir}/${file}`, "utf8").trim()}\n`;
});
writeFileSync(
  `${out}/THIRD-PARTY-LICENSES.txt`,
  `The Flexdrum plugin for Stream Deck contains these packages.\n\n${texts.join(`\n${"-".repeat(80)}\n\n`)}`,
);
