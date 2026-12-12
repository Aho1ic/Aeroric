#!/usr/bin/env node
// `pnpm native:build` — build and sign Aeroric.app for local use.
// Direct invocation defaults to the Preview product used by the UI runner.
//   1. regenerate the Xcode project from project.yml (kills staleness);
//   2. cargo build the aeroric-cli host binary (Debug);
//   3. xcodebuild the app bundle (Debug, CODE_SIGNING_ALLOWED=NO — the
//      in-linker signature is not an app signature);
//   4. copy the helper binary into the bundle;
//   5. sign inside-out with sign-local.sh (no account: AERORIC_SIGN_IDENTITY,
//      else the build machine's "Aeroric Local Signing", else ad-hoc);
//   6. verify with verify-bundle.sh;
//   7. print the final .app path.
// Every step propagates a non-zero exit; a failing step fails the whole chain.
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, renameSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import process from "node:process";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const ARTIFACTS = path.join(repoRoot, ".artifacts/native");
const productBuild = process.argv.includes("--app");
const PRODUCT_NAME = productBuild ? "Aeroric" : "AeroricNative";
const DERIVED_DATA = path.join(ARTIFACTS, productBuild ? "AeroricDerivedData" : "DerivedData");
const APP = path.join(DERIVED_DATA, "Build", "Products", "Debug", `${PRODUCT_NAME}.app`);
const CLI_BINARY = path.join(repoRoot, "core/target/debug/aeroric-cli");

function run(label, command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: repoRoot,
    encoding: "utf8",
    stdio: options.capture ? "pipe" : "inherit",
    ...options,
  });
  if (result.error) {
    console.error(`native:build: ${label}: failed to spawn ${command}: ${result.error.message}`);
    process.exit(1);
  }
  if (result.status !== 0) {
    console.error(`native:build: ${label}: ${command} exited with ${result.status}`);
    process.exit(result.status ?? 1);
  }
  return result;
}

console.log("native:build: [1/6] regenerating Xcode project");
run("generate", "node", [path.join(repoRoot, "scripts/native/generate.mjs")]);

console.log("native:build: [2/6] cargo build (aeroric-cli, Debug)");
run("cargo", "cargo", [
  "build",
  "--manifest-path",
  path.join(repoRoot, "core/Cargo.toml"),
  "--locked",
  "-p",
  "aeroric-cli",
]);

console.log(`native:build: [3/6] xcodebuild (${PRODUCT_NAME}.app, Debug, no account signing)`);
run("xcodebuild", "xcodebuild", [
  "-project",
  path.join(repoRoot, "macos/AeroricNative.xcodeproj"),
  "-scheme",
  "AeroricNative",
  "-configuration",
  "Debug",
  "-destination",
  "platform=macOS",
  "-derivedDataPath",
  DERIVED_DATA,
  `AERORIC_APP_PRODUCT_NAME=${PRODUCT_NAME}`,
  "CODE_SIGNING_ALLOWED=NO",
  "build",
]);

if (!existsSync(APP)) {
  console.error(`native:build: expected app bundle missing after xcodebuild: ${APP}`);
  process.exit(1);
}
if (!existsSync(CLI_BINARY)) {
  console.error(`native:build: cargo helper binary missing: ${CLI_BINARY}`);
  process.exit(1);
}

console.log("native:build: [4/6] copying aeroric-cli into bundle helpers");
mkdirSync(path.join(APP, "Contents/MacOS"), { recursive: true });
// A new file renamed into place, not an overwrite of the old one: a host
// still running from the old helper keeps its own file, and nothing reads a
// half-written binary (2026-11-18: two rebuilds ended with a broken helper
// signature while the review app was running).
const helper = path.join(APP, "Contents/MacOS/aeroric-cli");
copyFileSync(CLI_BINARY, `${helper}.new`);
renameSync(`${helper}.new`, helper);

// 桌面操作 v1：helper App 拷进 Contents/Helpers/，缓存的 cua-driver 拷进 helper 的 Contents/MacOS/。
// cua-driver 按 scripts/cua-driver-ref.txt 钉死的 commit 在构建机上编好缓存（第一次约 5–20 分钟，之后只拷贝）；
// 编不出来不让构建失败：helper 照样进包，面板会说“包里没有 cua-driver，桌面操作不可用”。
const HELPER_SRC = path.join(path.dirname(APP), "Aeroric Computer Use.app");
if (existsSync(HELPER_SRC)) {
  console.log("native:build: [4b/6] copying Aeroric Computer Use.app into Contents/Helpers");
  const helpersDir = path.join(APP, "Contents/Helpers");
  mkdirSync(helpersDir, { recursive: true });
  const helperApp = path.join(helpersDir, "Aeroric Computer Use.app");
  run("helper-clean", "rm", ["-rf", helperApp]);
  run("helper-copy", "ditto", [HELPER_SRC, helperApp]);
  if (process.env.AERORIC_SKIP_CUA_DRIVER === "1") {
    console.warn("native:build: AERORIC_SKIP_CUA_DRIVER=1 — helper has no cua-driver; desktop operation is unavailable");
  } else {
    const built = spawnSync("bash", [path.join(repoRoot, "scripts/native/build-cua-driver.sh")], {
      cwd: repoRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "inherit"],
    });
    const driver = built.status === 0 ? built.stdout.trim().split("\n").pop() : "";
    if (driver && existsSync(driver)) {
      copyFileSync(driver, path.join(helperApp, "Contents/MacOS/cua-driver"));
    } else {
      console.warn("native:build: cua-driver not built — helper has no cua-driver; desktop operation is unavailable");
    }
  }
}

console.log("native:build: [5/6] inside-out signing (the local certificate when present, else ad-hoc)");
run("sign", "bash", [path.join(repoRoot, "scripts/native/sign-local.sh"), APP]);

console.log("native:build: [6/6] bundle verification");
run("verify", "bash", [path.join(repoRoot, "scripts/native/verify-bundle.sh"), APP]);

console.log(`native:build: OK — ${path.relative(repoRoot, APP)}`);
