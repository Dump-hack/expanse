import { readFileSync, writeFileSync } from "node:fs";

const app = new URL("../app/", import.meta.url);
const files = new Map();
const read = (path) => {
  const contents = readFileSync(new URL(path, app), "utf8");
  files.set(path, contents);
  return contents;
};

const [option, ...extra] = process.argv.slice(2);
const check = option === "--check";
const pkg = JSON.parse(read("package.json"));
const version = option && !check ? option : pkg.version;
const semver = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;
if (extra.length || typeof version !== "string" || !semver.test(version)) {
  throw new Error("Usage: node scripts/sync-app-version.mjs [VERSION|--check]");
}

const lock = JSON.parse(read("package-lock.json"));
const cargo = read("src-tauri/Cargo.toml");
const cargoLock = read("src-tauri/Cargo.lock");
const config = JSON.parse(readFileSync(new URL("src-tauri/tauri.conf.json", app), "utf8"));
if (config.version !== "../package.json") {
  throw new Error("Tauri version must reference ../package.json");
}

function updateRustVersion(contents, pattern, path) {
  if (!pattern.test(contents)) throw new Error(`Could not locate the application version in ${path}`);
  return contents.replace(pattern, (_match, prefix) => `${prefix}${version}"`);
}

pkg.version = version;
lock.version = version;
lock.packages[""].version = version;
const json = (value) => `${JSON.stringify(value, null, 2)}\n`;
const updated = new Map([
  ["package.json", json(pkg)],
  ["package-lock.json", json(lock)],
  ["src-tauri/Cargo.toml", updateRustVersion(cargo, /(^\[package\]\s*\nname = "expanse"\s*\nversion = ")[^"]+"/m, "Cargo.toml")],
  ["src-tauri/Cargo.lock", updateRustVersion(cargoLock, /(^\[\[package\]\]\s*\nname = "expanse"\s*\nversion = ")[^"]+"/m, "Cargo.lock")],
]);

const changes = [...updated].filter(([path, contents]) => files.get(path) !== contents);
if (check && changes.length) {
  throw new Error(`Version differs in ${changes.map(([path]) => path).join(", ")}. Run npm --prefix app run version:sync.`);
}
for (const [path, contents] of changes) writeFileSync(new URL(path, app), contents);
console.log(`Expanse ${version}`);
