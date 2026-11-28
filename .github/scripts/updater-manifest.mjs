// Builds the Tauri updater manifest (latest.json) from a release's downloaded assets.
// Runs in the release workflow after every build job, including Windows signing, so each
// signature belongs to the file users actually download.
//
//   node updater-manifest.mjs <assetsDir> <tag> <owner/repo> <out.json>
//
// The app reads https://github.com/<repo>/releases/latest/download/latest.json (see the updater
// plugin config in app/src-tauri/tauri.conf.json). Without any .sig files (no signing key set),
// nothing is written.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [dir, tag, repo, out] = process.argv.slice(2);
if (!dir || !tag || !repo || !out) {
  console.error("usage: node updater-manifest.mjs <assetsDir> <tag> <owner/repo> <out.json>");
  process.exit(2);
}
const files = readdirSync(dir);
const signed = (re) => files.find((f) => re.test(f) && files.includes(`${f}.sig`));
const entry = (file) =>
  file && {
    signature: readFileSync(join(dir, `${file}.sig`), "utf8").trim(),
    url: `https://github.com/${repo}/releases/download/${tag}/${encodeURIComponent(file)}`,
  };

const nsis = entry(signed(/_x64-setup\.exe$/));
const msi = entry(signed(/_x64_[\w-]+\.msi$/));
const mac = entry(signed(/\.app\.tar\.gz$/)); // universal: one archive for both architectures
const appimage = entry(signed(/_amd64\.AppImage$/));

const platforms = {};
// Plain "<os>-<arch>" is what an unpatched binary asks for (the signed Windows build is bundled
// with --no-binary-patching); "<os>-<arch>-<bundle>" is what a patched one asks for first.
if (nsis) Object.assign(platforms, { "windows-x86_64": nsis, "windows-x86_64-nsis": nsis });
if (msi) platforms["windows-x86_64-msi"] = msi;
if (mac) Object.assign(platforms, { "darwin-aarch64": mac, "darwin-x86_64": mac, "darwin-aarch64-app": mac, "darwin-x86_64-app": mac });
if (appimage) Object.assign(platforms, { "linux-x86_64": appimage, "linux-x86_64-appimage": appimage });

if (!Object.keys(platforms).length) {
  console.log("No updater signatures in this release, so no latest.json.");
  process.exit(0);
}
const manifest = {
  version: tag.replace(/^v/i, ""),
  notes: `https://github.com/${repo}/releases/tag/${tag}`,
  pub_date: new Date().toISOString(),
  platforms,
};
writeFileSync(out, JSON.stringify(manifest, null, 2) + "\n");
console.log(`latest.json: ${Object.keys(platforms).join(", ")}`);
