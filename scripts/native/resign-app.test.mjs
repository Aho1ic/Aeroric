// resign-app.sh with stand-ins for security, codesign and plutil on PATH: no
// keychain, no certificate and no Mac needed.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const SCRIPT = path.join(path.dirname(fileURLToPath(import.meta.url)), "resign-app.sh");
const DEV = "A".repeat(40);
const DEV2 = "B".repeat(40);
const DIST = "C".repeat(40);
const NAME = "Apple Development: someone@example.com (TEAM123456)";
const row = (n, sha, name) => `  ${n}) ${sha} "${name}"`;

/// Runs the script on a made-up app; `codesign` answers with the shell in
/// `sign` when it signs, and its calls come back one argv per line.
function resign({ identities = [], env = {}, sign = "exit 0" }, check) {
  const root = mkdtempSync(path.join(tmpdir(), "resign-app-"));
  try {
    const app = path.join(root, "Aeroric.app");
    for (const file of ["MacOS/AeroricNative", "MacOS/aeroric-cli", "Helpers/Aeroric Computer Use.app/Contents/MacOS/AeroricComputerUse", "Info.plist"]) {
      mkdirSync(path.dirname(path.join(app, "Contents", file)), { recursive: true });
      writeFileSync(path.join(app, "Contents", file), file);
    }
    const bin = path.join(root, "bin");
    mkdirSync(bin);
    const calls = path.join(root, "calls");
    const tool = (name, body) => {
      writeFileSync(path.join(bin, name), `#!/bin/bash\n${body}\n`);
      chmodSync(path.join(bin, name), 0o755);
    };
    const listing = [...identities, `     ${identities.length} valid identities found`].join("\n");
    writeFileSync(path.join(root, "identities"), `${listing}\n`);
    tool("security", `[ "$*" = "find-identity -v -p codesigning" ] || exit 9\ncat "${path.join(root, "identities")}"`);
    tool("plutil", "echo AeroricNative");
    tool("codesign", `(IFS='|'; echo "$*") >> "${calls}"\ncase " $* " in *" --sign "*) ${sign} ;; esac`);
    const result = spawnSync("/bin/bash", [SCRIPT, app], {
      encoding: "utf8",
      env: { PATH: `${bin}:/usr/bin:/bin`, ...env },
    });
    const all = existsSync(calls) ? readFileSync(calls, "utf8").trim().split("\n").map((line) => line.split("|")) : [];
    check({
      code: result.status,
      out: result.stdout + result.stderr,
      signed: all.filter((argv) => argv.includes("--sign")).map((argv) => ({ argv, target: path.relative(root, argv.at(-1)) })),
      verified: all.filter((argv) => argv.includes("--verify")).length,
    });
    for (const secret of ["someone@example.com", "TEAM123456"]) {
      assert.ok(!(result.stdout + result.stderr).includes(secret), "the certificate's name is never printed");
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

test("the tool is signed first, then the app, and never the helper", () => {
  // An odd time limit, so that a timer left behind can be told apart.
  resign({ identities: [row(1, DIST, "Apple Distribution: x (T)"), row(2, DEV, NAME)], env: { AERORIC_RESIGN_WAIT: "7391" } }, ({ code, signed, verified }) => {
    assert.equal(code, 0);
    assert.doesNotMatch(spawnSync("ps", ["-axo", "args"], { encoding: "utf8" }).stdout, /^sleep 7391$/m, "no timer is left behind");
    assert.deepEqual(signed.map((s) => s.target), ["Aeroric.app/Contents/MacOS/aeroric-cli", "Aeroric.app"]);
    assert.equal(verified, 2);
    for (const { argv } of signed) {
      assert.equal(argv[argv.indexOf("--sign") + 1], DEV);
      assert.ok(argv.includes("--timestamp=none"));
      assert.ok(!argv.includes("--deep"));
    }
    // codesign ignores --options given before --sign.
    const [tool, app] = signed.map((s) => s.argv);
    assert.ok(tool.indexOf("--options") > tool.indexOf("--sign"));
    assert.equal(tool[tool.indexOf("--options") + 1], "runtime");
    // The keychain knows the tool by this too; an ad-hoc signature's has a hash in it.
    assert.equal(tool[tool.indexOf("--identifier") + 1], "aeroric-cli");
    assert.ok(!app.includes("--identifier"));
    for (const argv of [tool, app]) assert.ok(!argv.some((arg) => /preserve.*identifier/.test(arg)));
    assert.ok(!app.includes("--options"));
  });
});

test("without a certificate, or when told not to, nothing is signed and it is not an error", () => {
  for (const setup of [
    { identities: [row(1, DIST, "Apple Distribution: x (T)")] },
    { identities: [row(1, DEV, NAME)], env: { AERORIC_RESIGN_IDENTITY: "-" } },
  ]) {
    resign(setup, ({ code, out, signed }) => {
      assert.equal(code, 0);
      assert.equal(signed.length, 0);
      assert.match(out, /保留构建机的签名/);
    });
  }
});

test("two different certificates need a choice; a renewed one with the same name does not", () => {
  const two = [row(1, DEV, NAME), row(2, DEV2, "Apple Development: other (T2)")];
  resign({ identities: two }, ({ code, out, signed }) => {
    assert.equal(code, 1);
    assert.equal(signed.length, 0);
    assert.match(out, /AERORIC_RESIGN_IDENTITY/);
  });
  for (const pick of ["Apple Development: other (T2)", DEV2, DEV2.toLowerCase()]) {
    resign({ identities: two, env: { AERORIC_RESIGN_IDENTITY: pick } }, ({ code, signed }) => {
      assert.equal(code, 0);
      assert.ok(signed.every(({ argv }) => argv.includes(DEV2)));
    });
  }
  resign({ identities: [row(1, DEV, NAME), row(2, DEV2, NAME)] }, ({ code, signed }) => {
    assert.equal(code, 0);
    assert.equal(signed.length, 2);
  });
});

test("an unknown choice stops before anything is signed", () => {
  resign({ identities: [row(1, DEV, NAME)], env: { AERORIC_RESIGN_IDENTITY: "nobody" } }, ({ code, signed }) => {
    assert.equal(code, 1);
    assert.equal(signed.length, 0);
  });
});

test("a failed signature is tried once more, then the script fails without signing the app", () => {
  resign({ identities: [row(1, DEV, NAME)], sign: "exit 1" }, ({ code, out, signed }) => {
    assert.equal(code, 1);
    assert.deepEqual(signed.map((s) => s.target), Array(2).fill("Aeroric.app/Contents/MacOS/aeroric-cli"));
    assert.match(out, /始终允许/);
  });
});

test("a key prompt nobody answers does not hang the build", () => {
  const started = Date.now();
  resign({ identities: [row(1, DEV, NAME)], env: { AERORIC_RESIGN_WAIT: "1" }, sign: "exec sleep 30" }, ({ code }) => {
    assert.equal(code, 1);
  });
  assert.ok(Date.now() - started < 15_000);
});
