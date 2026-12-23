// Writes latest.json (what the in-app updater reads) for the files of a release.
// node tools/release-manifest.mjs <folder with the bundles and their .sig files> <version>
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [dir, version] = process.argv.slice(2);
const base = `https://github.com/KingIcyCreamProjects/Roblox-Multi-Instance/releases/download/v${version}/`;
const files = readdirSync(dir);
const platforms = {};
for (const [end, ...keys] of [
  ["_x64_en-US.msi", "windows-x86_64", "windows-x86_64-msi"],
  ["_x64-setup.exe", "windows-x86_64-nsis"],
  ["_amd64.AppImage", "linux-x86_64", "linux-x86_64-appimage"],
  ["_amd64.deb", "linux-x86_64-deb"],
  [".x86_64.rpm", "linux-x86_64-rpm"],
  [
    "_universal.app.tar.gz",
    "darwin-aarch64",
    "darwin-x86_64",
    "darwin-aarch64-app",
    "darwin-x86_64-app",
  ],
]) {
  const found = files.filter((f) => f.endsWith(end));
  // A missing file would leave that system without updates, silently.
  if (found.length !== 1) throw new Error(`${found.length} files end in ${end}, expected 1`);
  const signature = readFileSync(join(dir, `${found[0]}.sig`), "utf8");
  if (!signature.trim()) throw new Error(`${found[0]}.sig is empty`);
  for (const k of keys) platforms[k] = { signature, url: base + found[0] };
}
const notes = "See the assets below to download and install.";
const out = { version, notes, pub_date: new Date().toISOString(), platforms };
writeFileSync(join(dir, "latest.json"), JSON.stringify(out, null, 2));