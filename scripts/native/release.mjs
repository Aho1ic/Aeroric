#!/usr/bin/env node
// `pnpm native:release` — the macOS app people download: built in the Release
// configuration, signed with Developer ID and hardened runtime, notarized,
// stapled and put in a disk image. It never tags, pushes or uploads.
//
//   release.mjs --preflight   check what a real release needs and list every problem
//   release.mjs --rehearse    the same build and checks with an ad-hoc signature and no
//                             notarization; the result cannot be given to anyone
//   release.mjs               the real release; refuses until --preflight is clean
//
//   --plan                    print the steps as JSON (of a rehearsal with --rehearse);
//                             runs nothing, works on any system
//   --app <Aeroric.app>       skip the build and sign this unsigned bundle instead
//                             (a build leaves one in <output>/unsigned)
//   --resume                  go on after signing, when notarization was cut off
//   --write-facts <file>      write what git knows to a small file and stop
//   --facts <file>            take that from the file: the build machine has a copy of
//                             dbx without its git (scripts/native/remote.sh release)
//
// Environment, never committed:
//   AERORIC_RELEASE_IDENTITY  certificate name or SHA-1, when there are several
//   AERORIC_RELEASE_KEYCHAIN  keychain file with the certificate, if not the login one
//   AERORIC_RELEASE_TEAM_ID   refuse any other team
//   AERORIC_NOTARY_PROFILE    name given to `xcrun notarytool store-credentials`
//   AERORIC_NOTARY_KEYCHAIN   keychain file with that profile, if not the login one
// No password or key is ever an argument, and no certificate name or team id
// is printed: logs end up in public notes.
//
// Exit: 0 done, 1 a step failed, 2 usage, 3 refused before anything was built.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, cpSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import { APP_EXECUTABLE, CODE, DRIVER, filesUnder, HELPER, HELPER_EXECUTABLE, HELPER_NAME, HOST, inventoryProblems, placeDriver, placeHelper, placeHost } from "./bundle.mjs";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

export const MINIMUM_SYSTEM = "14.0";
export const XCODEGEN = "2.46.0";
/// What the home folder is called in the binaries instead of its real path.
const NEUTRAL_HOME = "/build";
const ENTITLEMENTS = "macos/AeroricApp/AeroricNative.entitlements";

/// What gets signed, innermost first (the order of CODE), and under which
/// name. The two bare tools have no Info.plist, so their names are fixed here:
/// the keychain ties "always allow" to them from the first release on. Only the
/// app has an exception to the hardened runtime: macOS charges what the host
/// and the agents do to the app that started them. It is a starting set; what
/// a signed release turns out to need is added with its reason.
export const SIGNED = [
  { path: DRIVER, code: DRIVER, identifier: "com.aeroric.computeruse.driver" },
  { path: HELPER, code: HELPER_EXECUTABLE, identifier: "com.aeroric.computeruse", bundle: true },
  { path: HOST, code: HOST, identifier: "com.aeroric.cli" },
  { path: ".", code: APP_EXECUTABLE, bundle: true, entitlements: ["com.apple.security.automation.apple-events"] },
];

/// The questions macOS asks the user on the app's behalf; without its text a
/// request is refused or the app is stopped.
export const USAGE_TEXTS = [
  "NSAppleEventsUsageDescription", "NSLocalNetworkUsageDescription",
  "NSDesktopFolderUsageDescription", "NSDocumentsFolderUsageDescription", "NSDownloadsFolderUsageDescription",
];

// ---------------------------------------------------------------- arguments

export class Usage extends Error {}

export function parseArgs(argv) {
  const options = { mode: "release" };
  const values = { "--app": "app", "--facts": "facts", "--write-facts": "writeFacts" };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (["--preflight", "--rehearse"].includes(arg)) {
      if (options.mode !== "release") throw new Usage("--preflight 和 --rehearse 只能选一个");
      options.mode = arg.slice(2);
    } else if (arg === "--resume" || arg === "--plan") {
      options[arg.slice(2)] = true;
    } else if (values[arg]) {
      if (!argv[i + 1] || argv[i + 1].startsWith("--")) throw new Usage(`${arg} 后面要跟路径`);
      options[values[arg]] = path.resolve(argv[(i += 1)]);
    } else {
      throw new Usage(`不认识的参数：${arg}`);
    }
  }
  if (options.resume && (options.mode !== "release" || options.app)) throw new Usage("--resume 只用于正式发布，也不和 --app 一起用");
  return options;
}

// ------------------------------------------------------- the committed files

export function readProject(repo) {
  const version = readFileSync(path.join(repo, "macos/project.yml"), "utf8").match(/^\s*MARKETING_VERSION:\s*"([^"]+)"/m)?.[1];
  const settings = readFileSync(path.join(repo, "macos/Config/Release.xcconfig"), "utf8");
  const bundleId = settings.match(/^AERORIC_APP_BUNDLE_ID\s*=\s*(\S+)/m)?.[1];
  if (!version || !bundleId) throw new Error("project.yml 里没有 MARKETING_VERSION，或 Release.xcconfig 里没有 AERORIC_APP_BUNDLE_ID");
  return { version, bundleId };
}

function versionNumbers(text) {
  const match = text.match(/^v?(\d+)\.(\d+)\.(\d+)/);
  return match ? match.slice(1, 4).map(Number) : null;
}

/// Not "is it a new tag" but "is it above all of them": the tags of the
/// earlier desktop app go up to v1.4.9, and an update has to be a step up.
export function versionProblem(version, tags) {
  const mine = versionNumbers(version);
  if (!mine || !/^\d+\.\d+\.\d+$/.test(version)) return `版本号 ${version} 不是 x.y.z 的形式`;
  const above = (a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
  const highest = tags.filter((tag) => /^v\d/.test(tag) && versionNumbers(tag))
    .sort((a, b) => above(versionNumbers(b), versionNumbers(a)))[0];
  if (highest && above(mine, versionNumbers(highest)) <= 0) {
    return `版本号 ${version} 不高于已有的标签 ${highest}，先在 macos/project.yml 里改 MARKETING_VERSION`;
  }
  return null;
}

export function bundleIdProblem(bundleId) {
  return bundleId.endsWith(".dev")
    ? `正式版的 bundle id 还没定：Release.xcconfig 里还是开发版的 ${bundleId}`
    : null;
}

// ------------------------------------------------------------ what git knows

function git(cwd, args, input) {
  const result = spawnSync("git", ["-c", "core.quotepath=off", ...args], { cwd, encoding: "utf8", input, maxBuffer: 1 << 28 });
  return result.status === 0 ? result.stdout : null;
}

/// Paths in `git status --porcelain`, without the build output: only part of
/// .artifacts/ is ignored by git, the rest is always listed there.
export function changedPaths(porcelain) {
  return porcelain.split("\n").filter(Boolean).map((line) => line.slice(3).replace(/^"|"$/g, ""))
    .filter((file) => !file.startsWith(".artifacts/"));
}

/// The state of the sources. Gathered where the repositories have their git,
/// read where the build runs.
export function gatherFacts(repo) {
  const status = git(repo, ["status", "--porcelain"]);
  if (status === null) throw new Error("这里不是 git 仓库；在有 git 的机器上用 --write-facts 写一份，再用 --facts 带过来");
  const dbx = path.resolve(repo, "../dbx");
  // What aeroric-cli is built from. vendor/wry is the window layer of dbx's own
  // desktop app and is not in it, so local edits there do not matter.
  const linked = ["--", "Cargo.toml", "crates", "vendor", ":!vendor/wry"];
  const patch = readFileSync(path.join(repo, "patches/dbx-security.patch"), "utf8");
  const patched = [...patch.matchAll(/^diff --git a\/(\S+) /gm)].map((match) => match[1]);
  const dbxStatus = git(dbx, ["status", "--porcelain", ...linked]);
  const id = (diff) => git(repo, ["patch-id", "--stable"], diff)?.split(" ")[0];
  return {
    commit: git(repo, ["rev-parse", "HEAD"]).trim(),
    branch: git(repo, ["branch", "--show-current"]).trim(),
    build: Number(git(repo, ["rev-list", "--count", "HEAD"])),
    shallow: git(repo, ["rev-parse", "--is-shallow-repository"]).trim() === "true",
    changed: changedPaths(status).length,
    tags: git(repo, ["tag", "--list", "v*"]).split("\n").filter(Boolean),
    dbx: {
      ref: readFileSync(path.join(repo, "scripts/dbx-ref.txt"), "utf8").trim(),
      head: git(dbx, ["rev-parse", "HEAD"])?.trim() ?? null,
      patched: dbxStatus !== null && id(git(dbx, ["diff", "HEAD", "--", ...patched])) === id(patch),
      changed: dbxStatus === null ? 0 : changedPaths(dbxStatus).filter((file) => !patched.includes(file)).length,
    },
  };
}

export function factProblems(facts) {
  const problems = [];
  if (facts.branch !== "main") problems.push(`不在 main 分支${facts.branch ? `（现在是 ${facts.branch}）` : ""}`);
  if (facts.changed) problems.push(`工作区有 ${facts.changed} 处没提交的改动`);
  if (facts.shallow) problems.push("仓库是浅克隆，数不出构建号");
  if (!facts.dbx.head) problems.push("../dbx 没有 git，核对不了版本；在有 git 的机器上用 --write-facts 写一份带过来");
  else if (facts.dbx.head !== facts.dbx.ref) problems.push("../dbx 不在 scripts/dbx-ref.txt 钉的提交上");
  else if (!facts.dbx.patched) problems.push("../dbx 没打好安全补丁，先跑 scripts/prepare-dbx.sh");
  else if (facts.dbx.changed) problems.push(`../dbx 除了安全补丁还有 ${facts.dbx.changed} 处改动`);
  return problems;
}

/// The facts were written on another machine: the copy being built has to be
/// that commit. Copies without git cannot tell.
export function copyProblem(facts, head, porcelain) {
  if (head === null) return "这份代码没有 git，证明不了它就是要发布的提交";
  if (head !== facts.commit) return "这份代码的提交和 --facts 里记的不一样，重新同步";
  return changedPaths(porcelain).length ? "这份代码和要发布的提交不一样（有改动），重新同步" : null;
}

// ------------------------------------------------- certificate and notarizing

/// Rows of `security find-identity -v -p codesigning`.
export function parseIdentities(text) {
  return [...text.matchAll(/^\s*\d+\) ([0-9A-F]{40}) "(.*)"/gm)].map(([, sha, name]) => ({
    sha, name, type: name.split(":")[0], team: name.match(/\(([^()]+)\)$/)?.[1] ?? "",
  }));
}

/// Developer ID Application only, and never a fallback to anything else.
export function chooseIdentity(identities, { wanted = "", team = "" } = {}) {
  const usable = identities.filter((one) => one.type === "Developer ID Application");
  if (!usable.length) {
    const others = [...new Set(identities.map((one) => one.type))];
    return { problem: `没有 Developer ID Application 证书${others.length ? `（只有 ${others.join("、")}，不能用于官网分发）` : ""}` };
  }
  let found = usable;
  if (wanted) found = usable.filter((one) => one.name === wanted || one.sha === wanted.toUpperCase());
  if (!found.length) return { problem: "AERORIC_RELEASE_IDENTITY 指定的不是这里有效的 Developer ID Application 证书" };
  if (new Set(found.map((one) => one.name)).size > 1) return { problem: "有不止一张 Developer ID Application 证书，用 AERORIC_RELEASE_IDENTITY 指定一张" };
  if (team && found[0].team !== team) return { problem: "证书的团队和 AERORIC_RELEASE_TEAM_ID 不一样" };
  return { identity: found[0] };
}

/// notarytool's JSON answer; anything that is not one is an error, not a pass.
export function parseNotary(text) {
  let answer;
  try {
    answer = JSON.parse(text);
  } catch {
    throw new Error("看不懂 notarytool 的回答");
  }
  if (typeof answer?.id !== "string") throw new Error("notarytool 的回答里没有提交编号");
  return { id: answer.id, status: answer.status ?? null };
}

/// Hands `file` to Apple and waits. The number is saved before the wait, so
/// that a dropped connection or a slow queue is picked up with --resume rather
/// than sent again. `hash` is the signature the ticket will be for.
export function notarize({ key, file, hash, state, save, notarytool }) {
  if (state[key]?.hash !== hash) {
    const sent = parseNotary(notarytool(["submit", file, "--output-format", "json"]));
    state[key] = { hash, id: sent.id };
    save(state);
  }
  const { id } = state[key];
  const { status } = parseNotary(notarytool(["wait", id, "--timeout", "60m", "--output-format", "json"]));
  if (status === "Accepted") return;
  if (status === "Invalid" || status === "Rejected") {
    delete state[key];
    save(state);
    let issues = [];
    try {
      issues = JSON.parse(notarytool(["log", id])).issues ?? [];
    } catch { /* the verdict stands without its details */ }
    throw new Error([`公证没通过（${status}）`, ...issues.map((one) => `${one.severity}：${one.path}：${one.message}`)].join("\n  "));
  }
  throw new Error("公证还没有结果；稍后加 --resume 接着等，不用重新构建");
}

/// Only a notarized Developer ID app opens on other people's Macs without a
/// warning; "Developer ID" alone and every other source do not.
export function gatekeeperProblem(text) {
  if (/: accepted$/m.test(text) && /^source=Notarized Developer ID$/m.test(text)) return null;
  return `Gatekeeper 不放行（${text.match(/^source=(.*)$/m)?.[1] ?? text.match(/: (\w+)$/m)?.[1] ?? "没有回答"}）`;
}

// ------------------------------------------------- what the finished app says

/// `codesign -dvvv`.
export function parseSignature(text) {
  const field = (name) => text.match(new RegExp(`^${name}=(.*)$`, "m"))?.[1] ?? null;
  const team = field("TeamIdentifier");
  return {
    identifier: field("Identifier"),
    flags: text.match(/ flags=0x[0-9a-f]+\(([^)]*)\)/)?.[1].split(",") ?? [],
    authority: field("Authority"),
    team: team === "not set" ? null : team,
    timestamp: field("Timestamp") !== null,
    hash: field("CDHash"),
  };
}

/// Names of the entitlements in `codesign -d --entitlements - --xml`. One that
/// is switched off or carries a value is listed with it, so that only a plain
/// "true" matches the expected name.
export function parseEntitlements(xml) {
  return [...xml.matchAll(/<key>([^<]+)<\/key>\s*<([a-z]+)\s*\/?>/g)]
    .map(([, name, value]) => (value === "true" ? name : `${name}=${value}`)).sort();
}

/// `otool -l`: lowest system it runs on, and where it looks for libraries.
export function parseLoadCommands(text) {
  return {
    minimum: text.match(/cmd LC_BUILD_VERSION[\s\S]*?minos ([\d.]+)/)?.[1]
      ?? text.match(/cmd LC_VERSION_MIN_MACOSX[\s\S]*?version ([\d.]+)/)?.[1] ?? null,
    rpaths: [...text.matchAll(/cmd LC_RPATH\s+cmdsize \d+\s+path (.+) \(offset \d+\)/g)].map((match) => match[1]),
  };
}

/// `otool -L`.
export function parseLibraries(text) {
  return [...text.matchAll(/^\t(.+) \(compatibility version/gm)].map((match) => match[1]);
}

/// A search path that exists on every Mac or is inside the app. The build adds
/// one to its own output folder.
export function rpathIsFine(rpath) {
  return rpath === "/usr/lib/swift" || /^@(executable|loader)_path(\/|$)/.test(rpath);
}

function newer(a, b) {
  const [x, y] = [a, b].map((text) => text.split(".").map(Number));
  return (x[0] - y[0] || (x[1] ?? 0) - (y[1] ?? 0)) > 0;
}

/// What is wrong with one signed binary. `real` asks for what only a Developer
/// ID signature has; a rehearsal has to be ad-hoc, so that nobody mistakes it.
export function codeProblems(report, { identifier, entitlements = [], real }) {
  const problems = [];
  const expect = (ok, line) => ok || problems.push(line);
  expect(report.identifier === identifier, `标识是 ${report.identifier}，应该是 ${identifier}`);
  expect(report.flags.includes("runtime"), "没有 hardened runtime");
  expect(report.entitlements.join() === [...entitlements].sort().join(), `权限不对：${report.entitlements.join("、") || "没有"}`);
  expect(report.architectures.join() === "arm64", `架构是 ${report.architectures.join("、")}，应该只有 arm64`);
  expect(report.minimum && !newer(report.minimum, MINIMUM_SYSTEM), `最低系统是 ${report.minimum}，高于 ${MINIMUM_SYSTEM}`);
  for (const library of report.libraries) {
    expect(/^\/(usr\/lib|System\/Library)\//.test(library), `链接了系统以外的库：${library}`);
  }
  for (const rpath of report.rpaths) expect(rpathIsFine(rpath), "库的搜索路径指向构建目录");
  if (real) {
    expect(report.authority?.startsWith("Developer ID Application:"), "不是 Developer ID Application 签的");
    expect(report.team, "签名里没有团队");
    expect(report.timestamp, "签名没有安全时间戳");
  } else {
    expect(report.flags.includes("adhoc"), "演练包应该是 ad-hoc 签名");
  }
  return problems;
}

/// What is wrong with the two Info.plists.
export function plistProblems(app, helper, { version, build, bundleId }) {
  const problems = [];
  const expect = (ok, line) => ok || problems.push(line);
  expect(app.CFBundleIdentifier === bundleId, `bundle id 是 ${app.CFBundleIdentifier}，应该是 ${bundleId}`);
  for (const [name, plist] of [["App", app], ["helper", helper]]) {
    expect(plist.CFBundleShortVersionString === version, `${name} 的版本是 ${plist.CFBundleShortVersionString}，应该是 ${version}`);
    expect(plist.CFBundleVersion === String(build), `${name} 的构建号是 ${plist.CFBundleVersion}，应该是 ${build}`);
    expect(plist.LSMinimumSystemVersion === MINIMUM_SYSTEM, `${name} 写的最低系统是 ${plist.LSMinimumSystemVersion}`);
  }
  for (const key of USAGE_TEXTS) expect(app[key]?.trim(), `Info.plist 缺 ${key}`);
  return problems;
}

/// Swift packages that are not the ones the tests run with. The project file is
/// generated, so Xcode picks the versions of indirect packages again each time.
export function packageProblems(commits, resolved) {
  const pins = new Map(resolved.pins.map((pin) => [pin.identity, pin.state.revision]));
  const same = ([name, commit]) => pins.get(name.toLowerCase()) === commit;
  const problems = Object.entries(commits).filter((one) => !same(one))
    .map(([name]) => `Swift 包 ${name} 和测试用的版本不一样（macos/AeroricKit/Package.resolved）`);
  if (Object.keys(commits).length < pins.size) problems.push("Swift 包的源码不全");
  return problems;
}

/// Where a file names the build account's home folder. Other people's paths
/// (SwiftTerm has one of its author's) are not ours to hide.
export function homePaths(bytes, home) {
  const needle = Buffer.from(`${home}/`);
  const found = [];
  for (let at = bytes.indexOf(needle), next; at >= 0; at = next) {
    next = bytes.indexOf(needle, at + 1);
    // Texts sit side by side in a binary: stop at the next path, or in time.
    const limit = Math.min(next < 0 ? bytes.length : next, at + 120);
    let end = at;
    while (end < limit && bytes[end] >= 0x20 && bytes[end] < 0x7f) end += 1;
    found.push(`~/${bytes.toString("latin1", at + needle.length, end)}`);
  }
  return found;
}

/// What an unsigned bundle was built from, beside it in `unsigned/`. The
/// bundle itself only names its version and build number, and a rehearsal with
/// edits in it has the same ones.
export const ORIGIN = "build.json";

export function originProblem(origin, facts) {
  if (!origin) return `--app 给的包旁边没有 ${ORIGIN}，不知道它是从哪份代码打的`;
  if (origin.commit !== facts.commit) return "--app 给的包不是从这个提交打的，重新打一个";
  if (origin.changed || origin.dbx?.head !== origin.dbx?.ref || !origin.dbx?.patched || origin.dbx?.changed) {
    return "--app 给的包打的时候有没提交的改动，或者 ../dbx 不对，重新打一个";
  }
  return null;
}

function readOrigin(app) {
  const file = path.join(path.dirname(app), ORIGIN);
  return existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : null;
}

// ----------------------------------------------------------------- the steps

/// The whole run as data: what `--plan` prints is what the other modes do. A
/// step has either a command (`argv`) or the name of a function in this file
/// (`task`).
export function releasePlan(o) {
  const real = o.mode !== "rehearse";
  const app = path.join(o.out, "Aeroric.app");
  const unsigned = path.join(o.out, "unsigned/Aeroric.app");
  const source = o.app ?? unsigned;
  const image = path.join(o.out, `Aeroric_${o.version}_aarch64${real ? "" : "-rehearsal"}.dmg`);
  const products = path.join(o.work, "xcode/Build/Products/Release");
  // Kept between runs, unlike the rest: sources at fixed commits, checked below,
  // and a build should not fail because GitHub is slow.
  const packages = `${o.work}-packages`;
  const map = `${o.home}=${NEUTRAL_HOME}`;
  // Outside the home folder, and the sources reached through a link there:
  // OpenSSL keeps its install path as text and dbx-core the folder it was
  // compiled in, which no compiler flag changes.
  const sources = path.join(o.work, "src");
  const compile = {
    MACOSX_DEPLOYMENT_TARGET: MINIMUM_SYSTEM,
    CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS: `--remap-path-prefix=${map}`,
    // Added inside clang, not through CFLAGS: OpenSSL also keeps the flags it
    // was compiled with. The "#" stops clang from announcing the change.
    CCC_OVERRIDE_OPTIONS: `# +-ffile-prefix-map=${map}`,
  };
  const script = (name) => path.join(o.repo, "scripts/native", name);
  const keychain = o.keychain ? ["--keychain", o.keychain] : [];
  // --sign first: codesign ignores --options given before it, without a word.
  // Never --deep: it would give the nested code the app's entitlements.
  const sign = (target, extra = []) => ({
    argv: ["codesign", "--force", "--sign", o.identity, ...keychain, ...extra, real ? "--timestamp" : "--timestamp=none", target],
    check: ["codesign", "--verify", "--strict", target],
    limit: 180,
  });

  // From nothing each time: cargo tells old from new by file times, and a copy
  // synced from another checkout can be older than what was last compiled. A
  // rehearsal on 2026-12-22 took one crate from the tree before.
  const clean = { argv: ["rm", "-rf", o.work] };
  const build = [
    { step: "清空编译目录", ...clean },
    { step: "工程", argv: ["node", script("generate.mjs")] },
    { step: "编译目录", argv: ["mkdir", "-p", o.work] },
    { step: "源码的链接", argv: ["ln", "-sfn", path.dirname(o.repo), sources] },
    {
      step: "宿主",
      argv: ["cargo", "build", "--release", "--locked", "-p", "aeroric-cli", "--manifest-path", path.join(sources, path.basename(o.repo), "core/Cargo.toml")],
      env: { ...compile, CARGO_TARGET_DIR: path.join(o.work, "cargo") },
    },
    { step: "cua-driver", argv: ["bash", script("build-cua-driver.sh"), "--dist"], env: { ...compile, CARGO_TARGET_DIR: path.join(o.work, "cua") } },
    {
      step: "App",
      argv: [
        "xcodebuild", "-quiet", "-project", path.join(o.repo, "macos/AeroricNative.xcodeproj"), "-scheme", "AeroricNative",
        "-configuration", "Release", "-destination", "generic/platform=macOS", "-derivedDataPath", path.join(o.work, "xcode"),
        "-clonedSourcePackagesDirPath", packages,
        // On the command line these reach the Swift packages as well.
        "ARCHS=arm64", `OTHER_SWIFT_FLAGS=$(inherited) -file-prefix-map ${map}`, `OTHER_CFLAGS=$(inherited) -ffile-prefix-map=${map}`,
        "AERORIC_APP_PRODUCT_NAME=Aeroric", `CURRENT_PROJECT_VERSION=${o.build}`, "CODE_SIGNING_ALLOWED=NO", "build",
      ],
    },
    { step: "核对 Swift 包的版本", task: "packages", checkouts: path.join(packages, "checkouts") },
    {
      step: "拼包", task: "assemble", products, app: unsigned, symbols: path.join(o.out, "symbols"),
      host: path.join(o.work, "cargo/release/aeroric-cli"), driver: path.join(o.driver, "cua-driver"),
    },
    { step: "许可声明", argv: ["node", script("notices.mjs"), "--out", path.join(unsigned, "Contents/Resources/THIRD-PARTY-NOTICES.txt"), "--swift", path.join(packages, "checkouts"), "--driver", o.driver] },
    ...CODE.map((file) => ({ step: `去掉调试符号 ${path.basename(file)}`, argv: ["strip", "-S", path.join(unsigned, file)] })),
    { step: "去掉构建目录的搜索路径", task: "rpaths", app: unsigned },
    { step: "清扩展属性", argv: ["xattr", "-cr", unsigned] },
    // Several gigabytes, and nothing in it is used again.
    { step: "删掉编译目录", ...clean },
  ];
  const signing = [
    { step: "核对程序清单", task: "inventory", app: source },
    { step: "复制", task: "copy", from: source, to: app },
    ...SIGNED.map((one) => ({
      step: `签名 ${path.basename(path.join(app, one.path))}`,
      ...sign(path.join(app, one.path), [
        "--options", "runtime",
        ...(one.identifier && !one.bundle ? ["--identifier", one.identifier] : []),
        ...(one.entitlements ? ["--entitlements", path.join(o.repo, ENTITLEMENTS)] : []),
      ]),
    })),
  ];
  const verify = [
    { step: "校验整包签名", argv: ["codesign", "--verify", "--strict", "--deep", app] },
    { step: "校验内容", task: "verify", app },
    // The only thing that is ever run: `serve` would open the user's keychain.
    { step: "试运行 aeroric-cli --version", argv: [path.join(app, HOST), "--version"], limit: 30, output: true },
  ];
  const zip = path.join(o.out, "Aeroric.zip");
  const staple = (file) => [
    { step: `钉上公证票据 ${path.basename(file)}`, argv: ["xcrun", "stapler", "staple", file] },
    { step: `核对公证票据 ${path.basename(file)}`, argv: ["xcrun", "stapler", "validate", file] },
  ];
  // Two submissions: the app inside a finished image cannot be stapled any
  // more, and with its own ticket it opens offline after being copied out.
  const notarizeApp = real ? [
    { step: "压缩", argv: ["ditto", "-c", "-k", "--keepParent", app, zip] },
    { step: "公证 App", task: "notarize", key: "app", file: zip, signed: app },
    ...staple(app),
  ] : [];
  const imageSteps = o.imageSubmitted ? [] : [
    { step: "磁盘映像", argv: ["bash", path.join(o.repo, "scripts/create-macos-dmg.sh"), app, image] },
    ...(real ? [{ step: "签名磁盘映像", ...sign(image) }] : []),
  ];
  const notarizeImage = real ? [
    { step: "公证磁盘映像", task: "notarize", key: "image", file: image, signed: image },
    ...staple(image),
    { step: "Gatekeeper：App", task: "gatekeeper", assess: ["--type", "execute", app] },
    { step: "Gatekeeper：磁盘映像", task: "gatekeeper", assess: ["--type", "open", "--context", "context:primary-signature", image] },
  ] : [];
  return [
    ...(o.app || o.resume ? [] : build),
    ...(o.resume ? [] : signing),
    ...verify,
    ...notarizeApp,
    ...imageSteps,
    ...notarizeImage,
    { step: "打开磁盘映像核对", task: "image", app, image },
    { step: "校验和与清单", task: "sums", image },
  ];
}

// ------------------------------------------------------------------- running

function answer(argv, options = {}) {
  const result = spawnSync(argv[0], argv.slice(1), { cwd: repoRoot, encoding: "utf8", maxBuffer: 1 << 28, ...options });
  return { ok: result.status === 0, out: result.stdout ?? "", all: `${result.stdout ?? ""}${result.stderr ?? ""}` };
}

/// The output of a command that has to succeed.
function ask(argv) {
  const { ok, all } = answer(argv);
  if (!ok) throw new Error(`${path.basename(argv[0])} 没成：${all.trim().split("\n").pop()}`);
  return all;
}

const json = (file) => JSON.parse(ask(["plutil", "-convert", "json", "-o", "-", file]));
const signatureHash = (target) => parseSignature(ask(["codesign", "-dvvv", target])).hash;
const sha256 = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

const tasks = {
  assemble({ products, host, driver, app, symbols }, o) {
    rmSync(path.dirname(app), { recursive: true, force: true });
    mkdirSync(path.dirname(app), { recursive: true });
    const { commit, changed, dbx } = o.facts;
    writeFileSync(path.join(path.dirname(app), ORIGIN), `${JSON.stringify({ commit, changed, dbx, home: o.home }, null, 2)}\n`);
    const run = (_, command, args) => ask([command, ...args]);
    run("app", "ditto", [path.join(products, "Aeroric.app"), app]);
    placeHost(app, host);
    placeHelper(app, path.join(products, HELPER_NAME), run);
    placeDriver(app, driver);
    cpSync(path.join(repoRoot, "LICENSE"), path.join(app, "Contents/Resources/LICENSE.txt"));
    // Kept beside the app, never inside it: they make crash reports readable.
    for (const name of readdirSync(products).filter((one) => one.endsWith(".dSYM"))) {
      run("symbols", "ditto", [path.join(products, name), path.join(symbols, name)]);
    }
  },

  packages({ checkouts }) {
    const commits = Object.fromEntries(readdirSync(checkouts).filter((name) => !name.startsWith("."))
      .map((name) => [name, git(path.join(checkouts, name), ["rev-parse", "HEAD"])?.trim()]));
    refuse(packageProblems(commits, JSON.parse(readFileSync(path.join(repoRoot, "macos/AeroricKit/Package.resolved"), "utf8"))));
  },

  rpaths({ app }) {
    for (const file of CODE.map((one) => path.join(app, one))) {
      for (const rpath of parseLoadCommands(ask(["otool", "-l", file])).rpaths.filter((one) => !rpathIsFine(one))) {
        ask(["install_name_tool", "-delete_rpath", rpath, file]);
      }
    }
  },

  inventory({ app }) {
    refuse(inventoryProblems(app));
  },

  copy({ from, to }) {
    rmSync(to, { recursive: true, force: true });
    ask(["ditto", from, to]);
  },

  verify({ app }, o) {
    const problems = inventoryProblems(app);
    const teams = new Set();
    for (const one of SIGNED) {
      const file = path.join(app, one.code);
      const report = {
        ...parseSignature(ask(["codesign", "-dvvv", file])),
        ...parseLoadCommands(ask(["otool", "-l", file])),
        entitlements: parseEntitlements(answer(["codesign", "-d", "--entitlements", "-", "--xml", file]).out),
        architectures: ask(["lipo", "-archs", file]).trim().split(/\s+/),
        libraries: parseLibraries(ask(["otool", "-L", file])),
      };
      teams.add(report.team);
      const expected = { ...one, identifier: one.identifier ?? o.bundleId, real: o.real };
      problems.push(...codeProblems(report, expected).map((line) => `${path.basename(file)}：${line}`));
    }
    if (teams.size > 1) problems.push("四个程序不是同一个团队签的");
    problems.push(...plistProblems(json(path.join(app, "Contents/Info.plist")), json(path.join(app, HELPER, "Contents/Info.plist")), o));
    for (const name of ["LICENSE.txt", "THIRD-PARTY-NOTICES.txt"]) {
      if (!existsSync(path.join(app, "Contents/Resources", name))) problems.push(`包里没有 ${name}`);
    }
    for (const file of filesUnder(app)) {
      const bytes = readFileSync(path.join(app, file));
      const found = o.homes.flatMap((home) => homePaths(bytes, home));
      if (found.length) problems.push(`${file} 里有 ${found.length} 处构建账号的路径，例如 ${[...new Set(found)].slice(0, 3).join("  ")}`);
    }
    refuse(problems);
  },

  notarize({ key, file, signed }, o) {
    const credentials = ["--keychain-profile", o.notary.profile, ...(o.notary.keychain ? ["--keychain", o.notary.keychain] : [])];
    notarize({
      key, file, hash: signatureHash(signed), state: o.state, save: o.save,
      notarytool: (args) => {
        const { out, all } = answer(["xcrun", "notarytool", ...args, ...credentials]);
        // A refusal is an answer too: the status is in the JSON, not in the exit code.
        if (!out.trim()) throw new Error(`notarytool ${args[0]} 没成：${all.trim().split("\n").pop()}`);
        return out;
      },
    });
  },

  gatekeeper({ assess }) {
    refuse([gatekeeperProblem(answer(["spctl", "--assess", "-vv", ...assess]).all)].filter(Boolean));
  },

  image({ app, image }, o) {
    const mount = mkdtempSync(path.join(os.tmpdir(), "aeroric-image-"));
    ask(["hdiutil", "attach", "-readonly", "-nobrowse", "-noautoopen", "-mountpoint", mount, image]);
    try {
      const inside = path.join(mount, "Aeroric.app");
      ask(["codesign", "--verify", "--strict", "--deep", inside]);
      const problems = [];
      if (signatureHash(inside) !== signatureHash(app)) problems.push("映像里的 App 不是刚签好的那份");
      if (!readdirSync(mount).includes("Applications")) problems.push("映像里没有“应用程序”的链接");
      if (o.real && !answer(["xcrun", "stapler", "validate", inside]).ok) problems.push("映像里的 App 没有公证票据");
      refuse(problems);
    } finally {
      answer(["hdiutil", "detach", "-force", mount]);
      rmSync(mount, { recursive: true, force: true });
    }
  },

  sums({ image }, o) {
    const name = path.basename(image);
    const hash = sha256(image);
    writeFileSync(path.join(o.out, "SHA256SUMS.txt"), `${hash}  ${name}\n`);
    const manifest = {
      name: "Aeroric", version: o.version, build: o.build, bundleId: o.bundleId, rehearsal: !o.real,
      commit: o.facts.commit, uncommittedChanges: o.facts.changed, dbx: o.facts.dbx.ref, cuaDriver: o.cuaRef,
      xcode: answer(["xcodebuild", "-version"]).out.trim().replace("\n", ", "), architecture: "arm64", minimumSystem: MINIMUM_SYSTEM,
      files: [{ name, size: statSync(image).size, sha256: hash }],
    };
    writeFileSync(path.join(o.out, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  },
};

function refuse(problems) {
  if (problems.length) throw new Error(problems.join("\n  "));
}

/// Runs the plan. Long commands write to a log of their own; only a failure
/// shows its last lines.
function runPlan(steps, o, mask) {
  const logs = path.join(o.out, "logs");
  mkdirSync(logs, { recursive: true });
  // Flags from the caller's shell would replace the ones the plan gives.
  const { RUSTFLAGS, CARGO_ENCODED_RUSTFLAGS, ...clean } = process.env;
  steps.forEach((step, index) => {
    const number = String(index + 1).padStart(2, "0");
    const started = Date.now();
    console.log(`release: [${number}/${steps.length}] ${step.step}`);
    const log = path.join(logs, `${number}.log`);
    const run = (argv) => {
      const fd = openSync(log, "a");
      const result = spawnSync(argv[0], argv.slice(1), {
        cwd: o.repo, env: { ...clean, ...step.env }, stdio: ["ignore", fd, fd], timeout: step.limit ? step.limit * 1000 : undefined,
      });
      closeSync(fd);
      return result.status === 0;
    };
    try {
      if (step.task) {
        tasks[step.task](step, o);
      } else {
        // Sign, check, once more: codesign has left a broken signature behind
        // (2026-11-18-native-build-helper-signing).
        const attempts = step.check ? 2 : 1;
        let done = false;
        for (let i = 0; i < attempts && !done; i += 1) done = run(step.argv) && (!step.check || run(step.check));
        const text = readFileSync(log, "utf8").trim();
        if (!done) throw new Error(`${path.basename(step.argv[0])} 没成，日志 ${log}\n${text.split("\n").slice(-40).join("\n")}`);
        if (step.output) console.log(`  ${text.split("\n")[0]}`);
      }
    } catch (error) {
      throw new Error(mask(`${step.step}：${error.message}`));
    }
    const seconds = Math.round((Date.now() - started) / 1000);
    if (seconds >= 10) console.log(`  ${seconds} 秒`);
  });
}

/// What stops this machine from building at all, and what a public release
/// still lacks. A rehearsal needs only the first list to be empty.
function preflight({ options, project, facts, env }) {
  const works = (argv, match = /./) => {
    const { ok, all } = answer(argv);
    return ok && match.test(all);
  };
  const machine = [];
  if (process.platform !== "darwin" || process.arch !== "arm64") {
    machine.push("要在 Apple 芯片的 Mac 上构建");
  } else {
    if (!works(["xcodebuild", "-version"])) machine.push("没有可用的 Xcode");
    if (!options.app && !works(["xcodegen", "--version"], new RegExp(XCODEGEN.replaceAll(".", "\\.")))) machine.push(`没有 XcodeGen ${XCODEGEN}`);
    if (!options.app && !works(["cargo", "--version"])) machine.push("没有 cargo");
  }

  const release = [...factProblems(facts)];
  const head = git(repoRoot, ["rev-parse", "HEAD"])?.trim() ?? null;
  release.push(copyProblem(facts, head, git(repoRoot, ["status", "--porcelain"]) ?? ""));
  if (options.app) release.push(originProblem(readOrigin(options.app), facts));
  release.push(versionProblem(project.version, facts.tags), bundleIdProblem(project.bundleId));
  if (env.AERORIC_SKIP_CUA_DRIVER === "1") release.push("正式版必须带 cua-driver，去掉 AERORIC_SKIP_CUA_DRIVER");
  let identity = null;
  if (!machine.length) {
    for (const tool of ["notarytool", "stapler"]) if (!works(["xcrun", "--find", tool])) release.push(`Xcode 里没有 ${tool}`);
    const keychain = env.AERORIC_RELEASE_KEYCHAIN ? [env.AERORIC_RELEASE_KEYCHAIN] : [];
    const listed = parseIdentities(answer(["security", "find-identity", "-v", "-p", "codesigning", ...keychain]).out);
    const choice = chooseIdentity(listed, { wanted: env.AERORIC_RELEASE_IDENTITY, team: env.AERORIC_RELEASE_TEAM_ID });
    identity = choice.identity ?? null;
    release.push(choice.problem);
  }
  const profile = env.AERORIC_NOTARY_PROFILE;
  if (!profile) {
    release.push("没有公证用的凭据：运行 xcrun notarytool store-credentials 存一份，把名字写进 AERORIC_NOTARY_PROFILE");
  } else if (!machine.length) {
    const keychain = env.AERORIC_NOTARY_KEYCHAIN ? ["--keychain", env.AERORIC_NOTARY_KEYCHAIN] : [];
    // Asked before the long build, not after it.
    if (!works(["xcrun", "notarytool", "history", "--keychain-profile", profile, ...keychain])) release.push("AERORIC_NOTARY_PROFILE 指的公证凭据用不了");
  }
  // Said twice when the sources have changes: once is enough.
  const lines = release.filter(Boolean);
  return { machine, release: facts.changed && head === facts.commit ? lines.filter((line) => !line.startsWith("这份代码")) : lines, identity };
}

function main(argv, env) {
  const options = parseArgs(argv);
  if (options.writeFacts) {
    mkdirSync(path.dirname(options.writeFacts), { recursive: true });
    writeFileSync(options.writeFacts, `${JSON.stringify(gatherFacts(repoRoot), null, 2)}\n`);
    return 0;
  }
  const project = readProject(repoRoot);
  const real = options.mode !== "rehearse";
  const home = os.homedir();
  const cuaRef = readFileSync(path.join(repoRoot, "scripts/cua-driver-ref.txt"), "utf8").trim();
  const known = options.facts ? JSON.parse(readFileSync(options.facts, "utf8")) : null;
  const common = {
    ...project, mode: real ? "release" : "rehearse", real, repo: repoRoot, home, cuaRef, app: options.app, resume: options.resume,
    keychain: real ? env.AERORIC_RELEASE_KEYCHAIN : undefined,
    notary: { profile: env.AERORIC_NOTARY_PROFILE, keychain: env.AERORIC_NOTARY_KEYCHAIN },
    driver: path.join(env.AERORIC_TOOLS_DIR ?? path.join(home, "aeroric-build/tools"), `cua-driver-${cuaRef.slice(0, 12)}-dist`),
  };
  const output = (build) => path.join(repoRoot, ".artifacts/native/dist", `${project.version}-${build}${real ? "" : "-rehearsal"}`);

  if (options.plan) {
    const build = known?.build ?? "BUILD";
    const o = { ...common, build, out: output(build), work: "<每用户缓存目录>/aeroric-release", identity: real ? "<Developer ID Application>" : "-" };
    console.log(JSON.stringify(releasePlan(o), null, 2));
    return 0;
  }

  const facts = known ?? gatherFacts(repoRoot);
  const { machine, release, identity } = preflight({ options, project, facts, env });
  const mask = (text) => (identity ? text.replaceAll(identity.name, "<证书>").replaceAll(identity.team || "\0", "<团队>") : text);
  const blocking = real ? [...machine, ...release] : machine;
  if (blocking.length) {
    for (const line of blocking) console.error(`release: ${line}`);
    return 3;
  }
  if (options.mode === "preflight") {
    console.log("release: 可以发布");
    return 0;
  }
  if (!real && release.length) console.log(["release: 演练照常进行；正式发布还差：", ...release].join("\n  - "));

  const out = output(facts.build);
  const work = path.join(ask(["getconf", "DARWIN_USER_CACHE_DIR"]).trim(), "aeroric-release");
  const statePath = path.join(out, "notarization.json");
  if (options.resume) {
    if (!existsSync(path.join(out, "Aeroric.app"))) throw new Error(`没有可以接着做的包：${out}`);
  } else {
    mkdirSync(out, { recursive: true });
    // The unsigned bundle stays when it is the one to sign.
    for (const name of readdirSync(out)) {
      if (name !== "unsigned" || !options.app) rmSync(path.join(out, name), { recursive: true, force: true });
    }
  }
  const state = existsSync(statePath) ? JSON.parse(readFileSync(statePath, "utf8")) : {};
  const o = {
    ...common, facts, build: facts.build, out, work, identity: real ? identity.sha : "-", state,
    // Built on another Mac: that account's paths count, not only this one's.
    homes: [...new Set([home, options.app && readOrigin(options.app)?.home].filter(Boolean))],
    save: (next) => writeFileSync(statePath, `${JSON.stringify(next, null, 2)}\n`),
  };
  const image = path.join(out, `Aeroric_${project.version}_aarch64.dmg`);
  o.imageSubmitted = Boolean(options.resume && state.image && existsSync(image) && signatureHash(image) === state.image.hash);
  runPlan(releasePlan(o), o, mask);
  console.log(`release: 完成，在 ${out}`);
  console.log(real ? "release: 没有打标签，也没有上传" : "release: 演练包，不能分发，也不要打开");
  return 0;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv.slice(2), process.env);
  } catch (error) {
    console.error(`release: ${error.message}`);
    process.exitCode = error instanceof Usage ? 2 : 1;
  }
}
