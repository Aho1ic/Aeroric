// What goes into Aeroric.app beside the xcodebuild output, and the list of the
// code in it. Runs anywhere: the binaries are made-up headers.
import assert from "node:assert/strict";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { CODE, DRIVER, HELPER, HOST, inventoryProblems, isMachO, placeDriver, placeHelper, placeHost } from "./bundle.mjs";

const THIN = Buffer.from([0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1]);
const UNIVERSAL = Buffer.from([0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2]);
const JAVA = Buffer.from([0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 0x41]);

function withApp(check) {
  const root = mkdtempSync(path.join(tmpdir(), "bundle-"));
  try {
    const app = path.join(root, "Aeroric.app");
    const put = (file, bytes) => {
      mkdirSync(path.dirname(path.join(app, file)), { recursive: true });
      writeFileSync(path.join(app, file), bytes);
      return path.join(app, file);
    };
    for (const file of CODE) put(file, THIN);
    check({ root, app, put });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

test("the four programs are the whole list", () => {
  withApp(({ app, put }) => {
    chmodSync(put("Contents/Resources/run.sh", "#!/bin/sh\necho script\n"), 0o755);
    put("Contents/Resources/empty", "");
    symlinkSync("AeroricNative", path.join(app, "Contents/MacOS/link"));
    assert.deepEqual(inventoryProblems(app), []);
  });
});

test("code nobody listed is found wherever it is", () => {
  withApp(({ app, put }) => {
    put("Contents/Resources/deep/plugin.dylib", UNIVERSAL);
    assert.deepEqual(inventoryProblems(app), ["包里多了没登记的程序：Contents/Resources/deep/plugin.dylib"]);
  });
});

test("a missing driver is a problem, and so is one that is not a program", () => {
  withApp(({ app, put }) => {
    rmSync(path.join(app, DRIVER));
    assert.deepEqual(inventoryProblems(app), [`包里少了 ${DRIVER}`]);
    put(DRIVER, "not a program");
    assert.deepEqual(inventoryProblems(app), [`包里少了 ${DRIVER}`]);
  });
});

test("a Java class is not a universal binary", () => {
  withApp(({ put }) => {
    assert.equal(isMachO(put("a", UNIVERSAL)), true);
    assert.equal(isMachO(put("b", JAVA)), false);
  });
});

test("the host is put in place by a rename, so a running one keeps its file", () => {
  withApp(({ root, app }) => {
    const before = statSync(path.join(app, HOST)).ino;
    writeFileSync(path.join(root, "aeroric-cli"), "new host");
    placeHost(app, path.join(root, "aeroric-cli"));
    assert.equal(readFileSync(path.join(app, HOST), "utf8"), "new host");
    assert.notEqual(statSync(path.join(app, HOST)).ino, before);
  });
});

test("the helper replaces the old one whole, then takes the driver", () => {
  withApp(({ root, app }) => {
    const calls = [];
    placeHelper(app, "/products/helper.app", (...call) => calls.push(call));
    assert.deepEqual(calls.map(([, command, args]) => [command, ...args]), [
      ["rm", "-rf", path.join(app, HELPER)],
      ["ditto", "/products/helper.app", path.join(app, HELPER)],
    ]);
    writeFileSync(path.join(root, "cua-driver"), "driver");
    placeDriver(app, path.join(root, "cua-driver"));
    assert.equal(readFileSync(path.join(app, DRIVER), "utf8"), "driver");
  });
});
