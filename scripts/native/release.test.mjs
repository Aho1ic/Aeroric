// The release script without a Mac, a certificate or a build: what it plans,
// what it refuses, and how it reads the answers of Apple's tools. Every check
// of the finished app has a positive control and is then broken one property
// at a time.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { CODE, DRIVER, HELPER, HOST } from "./bundle.mjs";
import {
  bundleIdProblem, changedPaths, chooseIdentity, codeProblems, copyProblem, factProblems, gatekeeperProblem, homePaths, originProblem,
  notarize, packageProblems, parseArgs, parseEntitlements, parseIdentities, parseLibraries, parseLoadCommands, parseNotary, parseSignature,
  plistProblems, readProject, releasePlan, SIGNED, Usage, USAGE_TEXTS, versionProblem,
} from "./release.mjs";

const SCRIPT = path.join(path.dirname(fileURLToPath(import.meta.url)), "release.mjs");
const REPO = path.resolve(path.dirname(SCRIPT), "../..");
const read = (file) => readFileSync(path.join(REPO, file), "utf8");

const PERSON = "Jane Example (TEAM123456)";
const DEVELOPER_ID = `Developer ID Application: ${PERSON}`;
const listing = (...names) => names.map((name, i) => `  ${i + 1}) ${String.fromCharCode(65 + i).repeat(40)} "${name}"`).join("\n");

const plan = (extra = {}) => releasePlan({
  mode: "release", repo: "/repo", out: "/out", work: "/work", home: "/Users/builder", driver: "/tools/driver-dist",
  version: "2.0.0", build: 7, bundleId: "com.example.app", identity: "SHA", notary: { profile: "p" }, ...extra,
});
const rehearsal = (extra = {}) => plan({ mode: "rehearse", identity: "-", ...extra });
const signing = (steps) => steps.map((step) => step.argv).filter((argv) => argv?.[0] === "codesign" && argv.includes("--sign"));

test("arguments", () => {
  assert.deepEqual(parseArgs([]), { mode: "release" });
  assert.deepEqual(parseArgs(["--plan", "--rehearse"]), { mode: "rehearse", plan: true });
  assert.equal(parseArgs(["--app", "/x.app", "--rehearse"]).app, "/x.app");
  for (const wrong of [["--rehearse", "--preflight"], ["--app"], ["--facts", "--rehearse"], ["--sign"], ["--resume", "--rehearse"], ["--resume", "--app", "/x"]]) {
    assert.throws(() => parseArgs(wrong), Usage, wrong.join(" "));
  }
});

test("--plan prints the run and starts nothing", () => {
  // With an empty PATH every command the script tried would fail.
  const result = spawnSync(process.execPath, [SCRIPT, "--plan"], { encoding: "utf8", env: { PATH: "/nonexistent", HOME: "/Users/builder" } });
  assert.equal(result.status, 0, result.stderr);
  const steps = JSON.parse(result.stdout);
  assert.ok(steps.length > 20);
  assert.ok(steps.every((step) => step.step && (step.argv || step.task)));
});

test("code is signed from the inside out, each time with hardened runtime", () => {
  assert.deepEqual(SIGNED.map((one) => one.code), CODE);
  for (const [steps, stamp] of [[plan(), "--timestamp"], [rehearsal(), "--timestamp=none"]]) {
    const calls = signing(steps).filter((argv) => !argv.at(-1).endsWith(".dmg"));
    assert.deepEqual(calls.map((argv) => path.relative("/out/Aeroric.app", argv.at(-1))), [DRIVER, HELPER, HOST, ""]);
    for (const argv of calls) {
      // codesign ignores --options given before --sign, without a word.
      assert.ok(argv.indexOf("--options") > argv.indexOf("--sign"));
      assert.equal(argv[argv.indexOf("--options") + 1], "runtime");
      assert.ok(argv.includes(stamp) && !argv.includes("--deep"));
    }
    assert.deepEqual(calls.map((argv) => argv.includes("--entitlements")), [false, false, false, true]);
  }
});

test("a rehearsal is ad-hoc and never talks to Apple; a release is never ad-hoc", () => {
  const words = (steps) => steps.flatMap((step) => [...(step.argv ?? []), step.task]);
  assert.ok(signing(rehearsal()).every((argv) => argv[argv.indexOf("--sign") + 1] === "-"));
  for (const word of ["notarize", "stapler", "gatekeeper", "notarytool"]) {
    assert.ok(!words(rehearsal()).includes(word), word);
  }
  assert.ok(signing(plan()).every((argv) => argv[argv.indexOf("--sign") + 1] === "SHA"));
  assert.ok(["notarize", "stapler", "gatekeeper"].every((word) => words(plan()).includes(word)));
  assert.ok(rehearsal().some((step) => step.image === "/out/Aeroric_2.0.0_aarch64-rehearsal.dmg"));
});

test("the finished app is only asked for its version", () => {
  for (const steps of [plan(), rehearsal()]) {
    const run = steps.map((step) => step.argv).filter((argv) => argv?.[0].startsWith("/out"));
    assert.deepEqual(run, [["/out/Aeroric.app/Contents/MacOS/aeroric-cli", "--version"]]);
    assert.ok(!steps.some((step) => ["open", "serve"].some((word) => step.argv?.includes(word))));
  }
});

test("the app has its own ticket before it goes into the image", () => {
  const steps = plan();
  const at = (find) => steps.findIndex(find);
  const image = "/out/Aeroric_2.0.0_aarch64.dmg";
  const order = [
    at((s) => s.task === "verify"), at((s) => s.key === "app"), at((s) => s.argv?.includes("staple") && s.argv.includes("/out/Aeroric.app")),
    at((s) => s.argv?.[1]?.endsWith("create-macos-dmg.sh")), at((s) => s.argv?.includes("--sign") && s.argv.includes(image)),
    at((s) => s.key === "image"), at((s) => s.argv?.includes("staple") && s.argv.includes(image)), at((s) => s.task === "gatekeeper"), at((s) => s.task === "sums"),
  ];
  assert.ok(order[0] > 0);
  assert.deepEqual(order, [...order].sort((a, b) => a - b));
});

test("an unsigned app skips the build, a resumed run also skips the signing", () => {
  assert.ok(!rehearsal({ app: "/stage/Aeroric.app" }).some((step) => ["xcodebuild", "rm"].includes(step.argv?.[0]) || step.task === "assemble"));
  assert.equal(rehearsal({ app: "/stage/Aeroric.app" }).find((step) => step.task === "copy").from, "/stage/Aeroric.app");
  const resumed = plan({ resume: true });
  assert.equal(resumed[0].argv[1], "--verify");
  assert.equal(signing(resumed).length, 1);
  assert.equal(signing(plan({ resume: true, imageSubmitted: true })).length, 0);
});

test("every build starts from nothing, and leaves nothing behind", () => {
  // Leftovers of another checkout can look newer to cargo than the sources.
  const steps = plan();
  const wipes = steps.flatMap((step, at) => (step.argv?.join(" ") === "rm -rf /work" ? [at] : []));
  assert.equal(wipes.length, 2);
  assert.equal(wipes[0], 0);
  assert.ok(wipes[1] > steps.findLastIndex((step) => JSON.stringify(step).includes("/work/")));
});

test("the build account's home is renamed in Rust, C and Swift", () => {
  const [host, driver] = plan().filter((step) => step.env);
  for (const { env } of [host, driver]) {
    assert.equal(env.CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS, "--remap-path-prefix=/Users/builder=/build");
    assert.equal(env.CCC_OVERRIDE_OPTIONS, "# +-ffile-prefix-map=/Users/builder=/build");
    // OpenSSL would write these into the library, account name and all.
    assert.equal(env.CFLAGS, undefined);
    assert.equal(env.MACOSX_DEPLOYMENT_TARGET, "14.0");
    assert.ok(env.CARGO_TARGET_DIR.startsWith("/work/"));
  }
  assert.ok(host.argv.includes("/work/src/repo/core/Cargo.toml"));
  const xcode = plan().find((step) => step.argv?.[0] === "xcodebuild").argv;
  assert.ok(xcode.includes("OTHER_SWIFT_FLAGS=$(inherited) -file-prefix-map /Users/builder=/build"));
  assert.ok(xcode.includes("ARCHS=arm64") && xcode.includes("Release"));
});

test("only a Developer ID Application certificate will do, and nobody's name is printed", () => {
  const without = parseIdentities(listing(`Apple Development: ${PERSON}`, `3rd Party Mac Developer Application: ${PERSON}`, `Apple Distribution: ${PERSON}`));
  assert.equal(without.length, 3);
  const { identity, problem } = chooseIdentity(without);
  assert.equal(identity, undefined);
  assert.match(problem, /没有 Developer ID Application 证书（只有 Apple Development、3rd Party Mac Developer Application、Apple Distribution/);
  assert.match(chooseIdentity([]).problem, /^没有 Developer ID Application 证书$/);

  const one = parseIdentities(listing(`Apple Development: ${PERSON}`, DEVELOPER_ID));
  assert.equal(chooseIdentity(one).identity.sha, "B".repeat(40));
  assert.equal(chooseIdentity(one, { team: "TEAM123456" }).identity.name, DEVELOPER_ID);
  const two = parseIdentities(listing(DEVELOPER_ID, "Developer ID Application: Other (OTHER12345)"));
  const refusals = [
    chooseIdentity(one, { team: "OTHER12345" }), chooseIdentity(one, { wanted: "A".repeat(40) }), chooseIdentity(two),
  ].map((choice) => choice.problem);
  assert.match(refusals[2], /AERORIC_RELEASE_IDENTITY/);
  assert.equal(chooseIdentity(two, { wanted: "b".repeat(40) }).identity.team, "OTHER12345");
  // The same name twice is a renewed certificate.
  assert.equal(chooseIdentity(parseIdentities(listing(DEVELOPER_ID, DEVELOPER_ID))).identity.sha, "A".repeat(40));
  for (const line of [problem, ...refusals]) assert.doesNotMatch(line, /Jane|TEAM123456|OTHER12345/);
});

test("the version has to be above every tag, the bundle id not the development one", () => {
  const tags = ["v0.4.1", "v1.4.9", "v1.4.10", "v1.4.0-rc.7", "notes"];
  assert.match(versionProblem("0.1.0", tags), /v1\.4\.10/);
  assert.match(versionProblem("1.4.10", tags), /不高于/);
  assert.match(versionProblem("2.0", tags), /x\.y\.z/);
  assert.equal(versionProblem("1.4.11", tags), null);
  assert.equal(versionProblem("2.0.0", []), null);
  assert.match(bundleIdProblem("com.aeroric.native.dev"), /bundle id 还没定/);
  assert.equal(bundleIdProblem("com.aeroric.native"), null);
});

const FACTS = {
  commit: "c1", branch: "main", build: 7, shallow: false, changed: 0, tags: [],
  dbx: { ref: "d1", head: "d1", patched: true, changed: 0 },
};

test("sources: clean facts pass, each flaw is named, all at once", () => {
  assert.deepEqual(factProblems(FACTS), []);
  for (const flaw of [{ branch: "x" }, { changed: 2 }, { shallow: true }, ...[{ head: null }, { head: "d2" }, { patched: false }, { changed: 1 }].map((dbx) => ({ dbx: { ...FACTS.dbx, ...dbx } }))]) {
    assert.equal(factProblems({ ...FACTS, ...flaw }).length, 1, JSON.stringify(flaw));
  }
  assert.equal(factProblems({ ...FACTS, branch: "", changed: 1, shallow: true, dbx: { ...FACTS.dbx, head: null } }).length, 4);
});

test("build output does not count as a change", () => {
  assert.deepEqual(changedPaths("?? .artifacts/\n"), []);
  assert.deepEqual(changedPaths(' M core/a.rs\n?? .artifacts/\n?? "a b"\n'), ["core/a.rs", "a b"]);
});

test("the copy that is built has to be the commit in the facts", () => {
  assert.equal(copyProblem(FACTS, "c1", "?? .artifacts/\n"), null);
  assert.match(copyProblem(FACTS, "c2", ""), /不一样/);
  assert.match(copyProblem(FACTS, "c1", " M core/a.rs\n"), /不一样/);
  assert.match(copyProblem(FACTS, null, ""), /没有 git/);
});

/// Answers of notarytool, in order; every call is kept.
function apple(...answers) {
  const calls = [];
  const saved = [];
  const run = (state, hash = "h1") => notarize({
    key: "app", file: "/x.zip", hash, state, save: (next) => saved.push(structuredClone(next)),
    notarytool: (args) => {
      calls.push(args[0]);
      const answer = answers.shift();
      return typeof answer === "string" ? answer : JSON.stringify(answer);
    },
  });
  return { calls, saved, run };
}

test("only Accepted goes on; the number is saved before the wait", () => {
  const good = apple({ id: "n1" }, { id: "n1", status: "Accepted" });
  good.run({});
  assert.deepEqual(good.calls, ["submit", "wait"]);
  assert.deepEqual(good.saved[0], { app: { hash: "h1", id: "n1" } });

  for (const status of ["Invalid", "Rejected"]) {
    const bad = apple({ id: "n1" }, { id: "n1", status }, { issues: [{ severity: "error", path: "a/b", message: "not signed" }] });
    assert.throws(() => bad.run({}), new RegExp(`${status}[\\s\\S]*a/b：not signed`));
    assert.deepEqual(bad.saved.at(-1), {}, "a refused one is not waited for again");
  }
  assert.throws(() => apple({ id: "n1" }, { id: "n1", status: "In Progress" }).run({}), /--resume/);
  assert.throws(() => apple("not json").run({}), /看不懂/);
  assert.throws(() => parseNotary('{"status":"Accepted"}'), /提交编号/);
});

test("a cut-off run waits for the same submission, unless the app has changed", () => {
  const again = apple({ id: "n1", status: "Accepted" });
  again.run({ app: { hash: "h1", id: "n1" } });
  assert.deepEqual(again.calls, ["wait"]);
  const rebuilt = apple({ id: "n2" }, { id: "n2", status: "Accepted" });
  rebuilt.run({ app: { hash: "h0", id: "n1" } });
  assert.deepEqual(rebuilt.calls, ["submit", "wait"]);
});

test("Gatekeeper has to say notarized", () => {
  assert.equal(gatekeeperProblem("/x.app: accepted\nsource=Notarized Developer ID\norigin=x\n"), null);
  assert.match(gatekeeperProblem("/x.app: accepted\nsource=Developer ID\n"), /（Developer ID）/);
  assert.match(gatekeeperProblem("/x.app: rejected\nsource=Unnotarized Developer ID\n"), /Unnotarized/);
  assert.match(gatekeeperProblem("/x.app: rejected\n"), /rejected/);
  assert.match(gatekeeperProblem(""), /没有回答/);
});

const SIGNATURE = `Executable=/x/aeroric-cli
Identifier=com.aeroric.cli
Format=Mach-O thin (arm64)
CodeDirectory v=20500 size=579543 flags=0x10000(runtime) hashes=18105+2 location=embedded
CDHash=c8a2
Authority=${DEVELOPER_ID}
Authority=Developer ID Certification Authority
Timestamp=Oct 28, 2026 at 00:10:28
TeamIdentifier=TEAM123456
`;
const LOADS = `Load command 9
      cmd LC_BUILD_VERSION
  cmdsize 32
 platform 1
    minos 14.0
      sdk 27.2
Load command 63
          cmd LC_RPATH
      cmdsize 32
         path /usr/lib/swift (offset 12)
Load command 65
          cmd LC_RPATH
      cmdsize 48
         path @executable_path/../Frameworks (offset 12)
`;
const LIBRARIES = `/x/aeroric-cli:
\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)
\t/System/Library/Frameworks/Foundation.framework/Versions/C/Foundation (compatibility version 300.0.0, current version 5027.1.8)
`;
const report = (change = {}) => ({
  ...parseSignature(change.signature ?? SIGNATURE), ...parseLoadCommands(change.loads ?? LOADS),
  libraries: parseLibraries(change.libraries ?? LIBRARIES), entitlements: change.entitlements ?? [], architectures: change.architectures ?? ["arm64"],
});
const EXPECTED = { identifier: "com.aeroric.cli", real: true };

test("a sound binary passes, and each missing property is caught", () => {
  assert.deepEqual(codeProblems(report(), EXPECTED), []);
  const broken = {
    "another name": { signature: SIGNATURE.replace("com.aeroric.cli", "aeroric-cli") },
    "no hardened runtime": { signature: SIGNATURE.replace("0x10000(runtime)", "0x0(none)") },
    "no timestamp": { signature: SIGNATURE.replace("Timestamp=", "Signed Time=") },
    "no team": { signature: SIGNATURE.replace("TeamIdentifier=TEAM123456", "TeamIdentifier=not set") },
    "a development certificate": { signature: SIGNATURE.replace("Developer ID Application:", "Apple Development:") },
    "debugging allowed": { entitlements: ["com.apple.security.get-task-allow"] },
    "two architectures": { architectures: ["x86_64", "arm64"] },
    "too new a system": { loads: LOADS.replace("14.0", "14.1") },
    "no system version": { loads: "" },
    "a library from Homebrew": { libraries: LIBRARIES.replace("/usr/lib/libSystem", "/opt/homebrew/lib/libSystem") },
    "a search path into the build": { loads: LOADS.replace("/usr/lib/swift", "/private/var/build/PackageFrameworks") },
  };
  for (const [name, change] of Object.entries(broken)) {
    assert.equal(codeProblems(report(change), EXPECTED).length, 1, name);
  }
  assert.equal(codeProblems(report({ loads: LOADS.replace("14.0", "13.0") }), EXPECTED).length, 0, "an older system is fine");
});

test("a rehearsal has to be ad-hoc, and a release cannot be", () => {
  const adhoc = SIGNATURE.replace("0x10000(runtime)", "0x10002(adhoc,runtime)").replace(/^(Authority|Timestamp)=.*\n/gm, "").replace("TEAM123456", "not set");
  assert.deepEqual(codeProblems(report({ signature: adhoc }), { ...EXPECTED, real: false }), []);
  assert.equal(codeProblems(report({ signature: adhoc }), EXPECTED).length, 3);
  assert.equal(codeProblems(report(), { ...EXPECTED, real: false }).length, 1);
});

test("entitlements are exactly the committed ones", () => {
  const app = SIGNED.at(-1);
  assert.deepEqual(app.entitlements, ["com.apple.security.automation.apple-events"]);
  const committed = parseEntitlements(read("macos/AeroricApp/AeroricNative.entitlements"));
  assert.deepEqual(committed, app.entitlements);
  assert.ok(SIGNED.slice(0, -1).every((one) => !one.entitlements));
  const expected = { ...app, identifier: "com.aeroric.cli", real: true };
  assert.deepEqual(codeProblems(report({ entitlements: committed }), expected), []);
  assert.equal(codeProblems(report(), expected).length, 1, "missing");
  assert.equal(codeProblems(report({ entitlements: [...committed, "com.apple.security.cs.allow-jit"] }), expected).length, 1, "one more");
  assert.deepEqual(parseEntitlements("<dict><key>a</key><false/><key>b</key><string>x</string></dict>"), ["a=false", "b=string"]);
  assert.deepEqual(parseEntitlements(""), []);
});

test("Info.plist: version, build, id and every question to the user", () => {
  const committed = read("macos/AeroricApp/Info.plist");
  for (const key of USAGE_TEXTS) assert.match(committed, new RegExp(`<key>${key}</key>\\s*<string>[^<]+</string>`), key);
  const helper = { CFBundleShortVersionString: "2.0.0", CFBundleVersion: "7", LSMinimumSystemVersion: "14.0" };
  const app = { ...helper, CFBundleIdentifier: "com.example.app", ...Object.fromEntries(USAGE_TEXTS.map((key) => [key, "用于"])) };
  const expected = { version: "2.0.0", build: 7, bundleId: "com.example.app" };
  assert.deepEqual(plistProblems(app, helper, expected), []);
  for (const key of Object.keys(app)) assert.equal(plistProblems({ ...app, [key]: " " }, helper, expected).length, 1, key);
  for (const key of Object.keys(helper)) assert.equal(plistProblems(app, { ...helper, [key]: "0.1" }, expected).length, 1, `helper ${key}`);
});

test("Swift packages are the ones the tests run with", () => {
  const resolved = JSON.parse(read("macos/AeroricKit/Package.resolved"));
  const commits = Object.fromEntries(resolved.pins.map((pin) => [pin.identity.toUpperCase(), pin.state.revision]));
  assert.ok(resolved.pins.length >= 4);
  assert.deepEqual(packageProblems(commits, resolved), []);
  const [first, ...rest] = Object.keys(commits);
  assert.equal(packageProblems({ ...commits, [first]: "0".repeat(40) }, resolved).length, 1);
  assert.equal(packageProblems({ ...commits, added: "0".repeat(40) }, resolved).length, 1);
  assert.equal(packageProblems(Object.fromEntries(rest.map((name) => [name, commits[name]])), resolved).length, 1);
});

test("paths of the build account are found, other people's are not", () => {
  const bytes = Buffer.from("\0/Users/builder/.cargo/x.rs\0/Users/author/SwiftTerm\0/build/core\0/Users/builder2/y\0");
  assert.deepEqual(homePaths(bytes, "/Users/builder"), ["~/.cargo/x.rs"]);
  assert.deepEqual(homePaths(bytes, "/Users/nobody"), []);
  assert.deepEqual(homePaths(Buffer.from("/Users/builder/a.rs:1/Users/builder/b.rs\n"), "/Users/builder"), ["~/a.rs:1", "~/b.rs"]);
});

test("the committed project: one public id, and wry stays out of the host", () => {
  const { version, bundleId } = readProject(REPO);
  assert.match(version, /^\d+\.\d+\.\d+$/);
  assert.match(bundleId, /^com\.aeroric\./);
  assert.match(read("macos/Config/Release.xcconfig"), /^ARCHS = arm64$/m);
  for (const file of ["Debug", "ReleaseLocal"]) {
    assert.match(read(`macos/Config/${file}.xcconfig`), /^AERORIC_APP_BUNDLE_ID = com\.aeroric\.native\.dev$/m, "local builds keep their data directory");
  }
  // gatherFacts looks past dbx/vendor/wry for this reason.
  assert.doesNotMatch(read("core/Cargo.lock"), /^name = "wry"$/m);
});

test("a bundle built elsewhere has to say it came from the commit being released", () => {
  const dbx = { ref: "d1", head: "d1", patched: true, changed: 0 };
  const facts = { commit: "c1", changed: 0, dbx };
  assert.equal(originProblem({ ...facts, home: "/Users/builder" }, facts), null);
  assert.match(originProblem(null, facts), /build\.json/);
  assert.match(originProblem({ ...facts, commit: "c0" }, facts), /不是从这个提交打的/);
  // A rehearsal built with edits that were put away afterwards.
  for (const dirty of [{ changed: 2 }, { dbx: { ...dbx, changed: 1 } }, { dbx: { ...dbx, patched: false } }, { dbx: { ...dbx, head: "d0" } }, { dbx: undefined }]) {
    assert.match(originProblem({ ...facts, ...dirty }, facts), /没提交的改动/);
  }
});

test("a release is refused with one line for each thing missing", () => {
  const root = mkdtempSync(path.join(tmpdir(), "release-"));
  try {
    const facts = path.join(root, "facts.json");
    writeFileSync(facts, JSON.stringify({ ...FACTS, commit: "elsewhere", changed: 3, tags: ["v99.0.0"] }));
    // Stand-ins for the tools of a complete Mac that has only the wrong certificates.
    const bin = path.join(root, "bin");
    mkdirSync(bin);
    const tool = (name, body) => writeFileSync(path.join(bin, name), `#!/bin/sh\n${body}\n`, { mode: 0o755 });
    for (const name of ["xcodebuild", "cargo", "xcrun"]) tool(name, "echo ok");
    tool("xcodegen", "echo 2.46.0");
    tool("security", `cat <<'EOF'\n${listing(`Apple Development: ${PERSON}`)}\nEOF`);
    const result = spawnSync(process.execPath, [SCRIPT, "--facts", facts], { encoding: "utf8", env: { HOME: root, PATH: `${bin}:/usr/bin:/bin` } });
    assert.equal(result.status, 3);
    const lines = result.stderr.trim().split("\n");
    assert.ok(lines.every((line) => line.startsWith("release: ")));
    const expected = [/3 处没提交/, /版本号 .*v99\.0\.0/, /公证用的凭据/];
    if (bundleIdProblem(readProject(REPO).bundleId)) expected.push(/bundle id 还没定/);
    if (process.platform === "darwin" && process.arch === "arm64") expected.push(/没有 Developer ID Application 证书（只有 Apple Development/);
    else expected.push(/Apple 芯片/);
    for (const line of expected) assert.equal(lines.filter((one) => line.test(one)).length, 1, `${line}\n${result.stderr}`);
    assert.doesNotMatch(result.stderr + result.stdout, /Jane|TEAM123456/);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
