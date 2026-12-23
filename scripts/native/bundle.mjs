// The parts of Aeroric.app that xcodebuild does not make: the host and the
// desktop helper with its driver. build.mjs (local builds) and release.mjs
// (public builds) put the same files in the same places; what differs between
// the two is only what happens when a part is missing.
import { copyFileSync, mkdirSync, openSync, readdirSync, readSync, closeSync, renameSync } from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

export const HOST = "Contents/MacOS/aeroric-cli";
export const APP_EXECUTABLE = "Contents/MacOS/AeroricNative";
export const HELPER_NAME = "Aeroric Computer Use.app";
export const HELPER = `Contents/Helpers/${HELPER_NAME}`;
export const HELPER_EXECUTABLE = `${HELPER}/Contents/MacOS/AeroricComputerUse`;
export const DRIVER = `${HELPER}/Contents/MacOS/cua-driver`;

/// Every piece of machine code in the bundle, innermost first: that is the
/// order to sign in, because a signature covers what is already inside.
export const CODE = [DRIVER, HELPER_EXECUTABLE, HOST, APP_EXECUTABLE];

/// Copies the host into the bundle.
export function placeHost(app, binary) {
  mkdirSync(path.join(app, "Contents/MacOS"), { recursive: true });
  // A new file renamed into place, not an overwrite of the old one: a host
  // still running from the old helper keeps its own file, and nothing reads a
  // half-written binary (2026-11-18: two rebuilds ended with a broken helper
  // signature while the review app was running).
  const host = path.join(app, HOST);
  copyFileSync(binary, `${host}.new`);
  renameSync(`${host}.new`, host);
}

/// Copies the helper app into the bundle; `run(label, command, args)` runs a
/// command and stops the build when it fails.
export function placeHelper(app, source, run) {
  const helper = path.join(app, HELPER);
  mkdirSync(path.dirname(helper), { recursive: true });
  run("helper-clean", "rm", ["-rf", helper]);
  run("helper-copy", "ditto", [source, helper]);
}

export function placeDriver(app, binary) {
  copyFileSync(binary, path.join(app, DRIVER));
}

/// Builds cua-driver at its pinned commit, or takes the cached one. Gives the
/// path of the binary, or "" when it could not be built.
export function buildDriver() {
  const built = spawnSync("bash", [path.join(repoRoot, "scripts/native/build-cua-driver.sh")], {
    cwd: repoRoot,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
  return built.status === 0 ? built.stdout.trim().split("\n").pop() : "";
}

/// Every regular file under `root`, relative to it, sorted. Links are not followed.
export function filesUnder(root) {
  const found = [];
  const walk = (dir) => {
    for (const entry of readdirSync(path.join(root, dir), { withFileTypes: true })) {
      const child = dir ? `${dir}/${entry.name}` : entry.name;
      if (entry.isDirectory()) walk(child);
      else if (entry.isFile()) found.push(child);
    }
  };
  walk("");
  return found.sort();
}

/// Machine code by its first bytes: a Mach-O file, thin or universal. The
/// executable bit says nothing, scripts have it too.
export function isMachO(file) {
  const head = Buffer.alloc(8);
  const fd = openSync(file, "r");
  try {
    if (readSync(fd, head, 0, 8, 0) < 8) return false;
  } finally {
    closeSync(fd);
  }
  const magic = head.readUInt32BE(0);
  if ([0xcffaedfe, 0xcefaedfe, 0xfeedfacf, 0xfeedface].includes(magic)) return true;
  // A Java class file begins like a universal binary; its next four bytes are
  // a version (45 and up), not a small number of architectures.
  return (magic === 0xcafebabe || magic === 0xcafebabf) && head.readUInt32BE(4) < 30;
}

/// What is wrong with the code in the bundle: anything that is not on the list
/// would be shipped unsigned, anything missing is a feature that does not work.
export function inventoryProblems(app) {
  const present = new Set(filesUnder(app).filter((file) => isMachO(path.join(app, file))));
  return [
    ...CODE.filter((file) => !present.has(file)).map((file) => `包里少了 ${file}`),
    ...[...present].filter((file) => !CODE.includes(file)).map((file) => `包里多了没登记的程序：${file}`),
  ];
}
