#!/usr/bin/env node
// Third-party notices for the released app: every component that is compiled
// into it or shipped inside it, its licence, and the licence text it asks to be
// passed on. release.mjs puts the result in Contents/Resources.
//
//   notices.mjs --out <file> --swift <SourcePackages/checkouts> --driver <dir>
//
// <dir> is what `build-cua-driver.sh --dist` leaves beside the driver: its
// licence, its own notices and its dependency graph.
//
// Stops, with every problem listed, when a component declares no licence, when
// its licence is not on the list below, or when no text can be found for it.
// Aeroric's own crates are ours to ship and are left out.
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

/// Licences that let us ship a closed app as long as the text goes along.
/// Anything else, GPL and its relatives first of all, needs a person to decide.
/// MPL-2.0 covers only its own files: an unmodified crate may be compiled in
/// when we say where its source is; a changed one would have to be published.
export const ALLOWED = new Set([
  "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib",
  "Unicode-3.0", "CC0-1.0", "0BSD", "Unlicense", "BSL-1.0", "CDLA-Permissive-2.0", "MPL-2.0",
]);

/// The licences to follow for an SPDX expression, or null when it cannot be
/// met with the allowed ones. "OR" is our choice, so the first side that works
/// is taken; "AND" needs all sides. Old crates write "/" for "OR".
export function choose(expression, allowed = ALLOWED) {
  const tokens = expression.replace(/\//g, " OR ").match(/[()]|[^\s()]+/g) ?? [];
  let at = 0;
  const atom = () => {
    if (tokens[at] === "(") {
      at += 1;
      const inner = either();
      if (tokens[at] !== ")") throw new Error(`unbalanced: ${expression}`);
      at += 1;
      return inner;
    }
    let id = tokens[at];
    at += 1;
    if (!id || id === ")" || id === "OR" || id === "AND") throw new Error(`cannot read: ${expression}`);
    if (tokens[at] === "WITH") {
      id = `${id} WITH ${tokens[at + 1]}`;
      at += 2;
    }
    return allowed.has(id) ? [id] : null;
  };
  const both = () => {
    let left = atom();
    while (tokens[at] === "AND") {
      at += 1;
      const right = atom();
      left = left && right ? [...new Set([...left, ...right])] : null;
    }
    return left;
  };
  const either = () => {
    let left = both();
    while (tokens[at] === "OR") {
      at += 1;
      const right = both();
      left ??= right;
    }
    return left;
  };
  const chosen = either();
  if (at !== tokens.length) throw new Error(`cannot read: ${expression}`);
  return chosen;
}

/// The packages compiled into `root`: its normal dependencies, all the way
/// down. A build dependency stays on the build machine, except the "-src" ones:
/// they carry the C sources that end up in the binary (OpenSSL).
export function linkedPackages(metadata, root) {
  const packages = new Map(metadata.packages.map((p) => [p.id, p]));
  const nodes = new Map(metadata.resolve.nodes.map((n) => [n.id, n]));
  const start = metadata.packages.find((p) => p.name === root && p.source === null);
  if (!start) throw new Error(`no package named ${root}`);
  const seen = new Set();
  const queue = [start.id];
  while (queue.length) {
    const id = queue.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const dep of nodes.get(id).deps) {
      const kinds = dep.dep_kinds.map((k) => k.kind);
      const carriesSource = kinds.includes("build") && packages.get(dep.pkg).name.endsWith("-src");
      if (kinds.includes(null) || carriesSource) queue.push(dep.pkg);
    }
  }
  return [...seen].map((id) => packages.get(id)).sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
}

const LICENCE_FILE = /^(licen[cs]e|copying|notice|unlicense|copyright)([-._].*)?$/i;
const NOT_TEXT = /\.(rs|py|js|ts|json|toml|c|h|html?)$/i;
const SKIPPED = new Set(["node_modules", "tests", "test", "benches", "examples", "fuzz", "target", ".git"]);
const GPL_TEXT = /^\s*GNU (AFFERO |LESSER )?GENERAL PUBLIC LICENSE/;

/// Licence texts in a component's folder, the C code it carries included. A
/// GPL text beside another licence is the option we do not take (zstd).
export function licenceTexts(dir) {
  const texts = [];
  const walk = (folder, depth) => {
    const here = [];
    for (const entry of readdirSync(folder, { withFileTypes: true })) {
      const child = path.join(folder, entry.name);
      if (entry.isDirectory()) {
        if (depth < 4 && !SKIPPED.has(entry.name)) walk(child, depth + 1);
      } else if (LICENCE_FILE.test(entry.name) && !NOT_TEXT.test(entry.name) && existsSync(child)) {
        here.push(readFileSync(child, "utf8").replace(/\r\n/g, "\n").trim());
      }
    }
    const free = here.filter((text) => !GPL_TEXT.test(text));
    texts.push(...(free.length ? free : here));
  };
  walk(dir, 0);
  return [...new Set(texts.filter(Boolean))];
}

const MIT = `Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`;

const BSD3 = `Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors
   may be used to endorse or promote products derived from this software
   without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;

/// Text for a package published without one (a few dozen crates): the standard
/// text of a licence it offers. Apache-2.0 names nobody in its text; the others
/// need a copyright line, made from what the package says about itself.
function standardText(pkg, apache) {
  const chosen = choose(pkg.license, new Set(["MIT", "Apache-2.0", "BSD-3-Clause", "MPL-2.0"]));
  const holder = `Copyright (c) ${pkg.authors?.length ? pkg.authors.join(", ") : `the ${pkg.name} authors`}`;
  const text = {
    MIT: `MIT License\n\n${holder}\n\n${MIT}`,
    "BSD-3-Clause": `BSD 3-Clause License\n\n${holder}\n\n${BSD3}`,
    "Apache-2.0": apache,
    "MPL-2.0": "Mozilla Public License 2.0: https://mozilla.org/MPL/2.0/",
  };
  return chosen?.map((id) => text[id]) ?? [];
}

const REGISTRY = "registry+https://github.com/rust-lang/crates.io-index";

/// One entry per package. `own(pkg)` tells our crates from third-party ones;
/// `above(pkg)` names a folder higher up whose licence covers the package too
/// (the root of a git checkout, dbx, cua-driver).
export function crateNotices(packages, { own, above = () => null, apache }) {
  const components = [];
  const problems = [];
  for (const pkg of packages) {
    if (own(pkg)) continue;
    const name = `${pkg.name} ${pkg.version}`;
    if (!pkg.license) {
      problems.push(`${name}：没有写明许可证`);
      continue;
    }
    const chosen = choose(pkg.license);
    if (!chosen) {
      problems.push(`${name}：许可证 ${pkg.license} 没有审过，不能随包分发`);
      continue;
    }
    const mpl = chosen.includes("MPL-2.0");
    if (mpl && pkg.source !== REGISTRY) {
      problems.push(`${name}：MPL-2.0 的代码不是 crates.io 上的原版，改动要公开源码`);
      continue;
    }
    let texts = licenceTexts(path.dirname(pkg.manifest_path));
    if (!texts.length && above(pkg)) {
      const folder = above(pkg);
      texts = readdirSync(folder)
        .filter((file) => LICENCE_FILE.test(file) && !NOT_TEXT.test(file))
        .map((file) => readFileSync(path.join(folder, file), "utf8").trim());
    }
    if (!texts.length) texts = standardText(pkg, apache);
    if (!texts.length) {
      problems.push(`${name}：包里没有许可文本，${pkg.license} 也没有现成的标准文本`);
      continue;
    }
    const source = `source code of this version, unmodified: https://static.crates.io/crates/${pkg.name}/${pkg.name}-${pkg.version}.crate`;
    components.push({ name, licence: pkg.license, url: mpl ? source : pkg.repository ?? pkg.homepage ?? "", texts });
  }
  return { components, problems };
}

/// The page itself: what is inside, then each text once with who it is for.
export function render(components) {
  const sorted = [...components].sort((a, b) => (a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1));
  const users = new Map();
  for (const { name, texts } of sorted) {
    for (const text of texts) {
      if (!users.has(text)) users.set(text, new Set());
      users.get(text).add(name);
    }
  }
  const lines = [
    "Aeroric includes the third-party components below. Each stays under its own licence.",
    "",
    ...sorted.map(({ name, licence, url }) => `- ${name} (${licence})${url ? ` ${url}` : ""}`),
  ];
  for (const [text, names] of users) {
    lines.push("", "=".repeat(78), [...names].join(", "), "=".repeat(78), "", text);
  }
  return `${lines.join("\n")}\n`;
}

/// A component that is one folder or a few files: Swift packages, fonts, skills.
function plain(name, licence, texts, problems) {
  if (!texts.length) problems.push(`${name}：没有找到许可文本`);
  return { name, licence, url: "", texts };
}

/// The root of the cargo git checkout a crate came from; its licence is often
/// only there (…/git/checkouts/<repo>/<commit>/).
export function gitCheckout(manifest) {
  return manifest.match(/^(.*\/git\/checkouts\/[^/]+\/[^/]+)\//)?.[1] ?? null;
}

export function collect({ repo, metadata, swift, driver }) {
  const dbx = path.resolve(repo, "../dbx");
  const apache = readFileSync(path.join(dbx, "LICENSE"), "utf8").trim();
  const under = (pkg, folder) => pkg.manifest_path.startsWith(`${folder}/`);
  const host = crateNotices(linkedPackages(metadata, "aeroric-cli"), {
    own: (pkg) => pkg.source === null && (under(pkg, path.join(repo, "core/crates")) || under(pkg, path.join(repo, "remote-protocol"))),
    above: (pkg) => (under(pkg, dbx) ? dbx : gitCheckout(pkg.manifest_path)),
    apache,
  });

  const read = (file) => readFileSync(path.join(driver, file), "utf8").trim();
  const inner = JSON.parse(read("metadata.json"));
  const crates = crateNotices(linkedPackages(inner, "cua-driver"), {
    // Cua's own crates share one licence, listed once as cua-driver.
    own: (pkg) => pkg.source === null,
    above: (pkg) => gitCheckout(pkg.manifest_path),
    apache,
  });

  const problems = [...host.problems, ...crates.problems.map((line) => `cua-driver 里的 ${line}`)];
  const others = [plain("cua-driver", "MIT", [read("LICENSE.md"), read("THIRD_PARTY_NOTICES.md")], problems)];
  const checkouts = readdirSync(swift).filter((name) => !name.startsWith("."));
  if (!checkouts.length) problems.push("没有找到 Swift 包的源码");
  for (const name of checkouts) others.push(plain(name, "Swift package", licenceTexts(path.join(swift, name)), problems));
  const fonts = path.join(repo, "macos/AeroricApp/Resources/Fonts");
  for (const file of readdirSync(fonts).filter((name) => name.endsWith("-OFL.txt"))) {
    others.push(plain(`${file.replace("-OFL.txt", "")} (font)`, "OFL-1.1", [readFileSync(path.join(fonts, file), "utf8").trim()], problems));
  }
  const skills = path.join(repo, "core/skills/builtin");
  for (const group of ["develop", "science"]) {
    others.push(plain(`Built-in skills: ${group}`, "MIT", licenceTexts(path.join(skills, group)), problems));
  }

  // The same crate can be in the host and in the driver.
  const byName = new Map();
  for (const item of [...host.components, ...crates.components, ...others]) {
    const known = byName.get(item.name);
    byName.set(item.name, known ? { ...known, texts: [...new Set([...known.texts, ...item.texts])] } : item);
  }
  return { components: [...byName.values()], problems };
}

function main(argv) {
  const option = (name) => (argv.includes(name) ? argv[argv.indexOf(name) + 1] : undefined);
  const [out, swift, driver] = [option("--out"), option("--swift"), option("--driver")];
  if (!out || !swift || !driver) {
    console.error("用法：notices.mjs --out <文件> --swift <SourcePackages/checkouts> --driver <cua-driver 缓存目录>");
    return 2;
  }
  const answer = spawnSync(
    "cargo",
    ["metadata", "--manifest-path", path.join(repoRoot, "core/Cargo.toml"), "--locked", "--format-version", "1", "--filter-platform", "aarch64-apple-darwin"],
    { encoding: "utf8", maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] },
  );
  if (answer.status !== 0) {
    console.error("notices: cargo metadata 没跑成");
    return 1;
  }
  const { components, problems } = collect({ repo: repoRoot, metadata: JSON.parse(answer.stdout), swift, driver });
  if (problems.length) {
    for (const line of problems) console.error(`notices: ${line}`);
    return 1;
  }
  writeFileSync(out, render(components));
  console.log(`notices: ${components.length} 个第三方组件`);
  return 0;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) process.exit(main(process.argv.slice(2)));
