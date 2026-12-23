// The third-party notices of the released app, on made-up packages.
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { choose, crateNotices, gitCheckout, licenceTexts, linkedPackages, render } from "./notices.mjs";

function withPackages(check) {
  const root = mkdtempSync(path.join(tmpdir(), "notices-"));
  try {
    const add = (name, license, files = {}, extra = {}) => {
      mkdirSync(path.join(root, name), { recursive: true });
      for (const [file, text] of Object.entries(files)) {
        mkdirSync(path.dirname(path.join(root, name, file)), { recursive: true });
        writeFileSync(path.join(root, name, file), text);
      }
      return {
        name, version: "1.0.0", license, source: "registry", authors: ["Someone"],
        manifest_path: path.join(root, name, "Cargo.toml"), ...extra,
      };
    };
    check({ root, add });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

const notices = (packages, extra) => crateNotices(packages, { own: () => false, apache: "APACHE", ...extra });

test("a choice of licences is met by any allowed one, a sum only by all", () => {
  assert.deepEqual(choose("MIT OR Apache-2.0"), ["MIT"]);
  assert.deepEqual(choose("GPL-3.0-only OR MIT"), ["MIT"]);
  assert.deepEqual(choose("Unlicense/MIT"), ["Unlicense"]);
  assert.deepEqual(choose("(MIT OR Apache-2.0) AND Unicode-3.0"), ["MIT", "Unicode-3.0"]);
  assert.deepEqual(choose("Apache-2.0 WITH LLVM-exception OR MIT"), ["Apache-2.0 WITH LLVM-exception"]);
  for (const refused of ["GPL-3.0-or-later", "AGPL-3.0-only", "LGPL-2.1", "MIT AND GPL-2.0-only", "SSPL-1.0"]) {
    assert.equal(choose(refused), null, refused);
  }
  for (const broken of ["", "MIT OR", "(MIT", "MIT Apache-2.0"]) assert.throws(() => choose(broken), undefined, broken);
});

test("GPL, unknown and undeclared licences stop the build, all in one go", () => {
  withPackages(({ add }) => {
    const { components, problems } = notices([
      add("fine", "MIT", { LICENSE: "fine text" }),
      add("copyleft", "AGPL-3.0-only", { LICENSE: "x" }),
      add("silent", null, { LICENSE: "x" }),
      add("textless", "ISC"),
    ]);
    assert.deepEqual(components.map((one) => one.name), ["fine 1.0.0"]);
    assert.equal(problems.length, 3);
    for (const name of ["copyleft", "silent", "textless"]) assert.ok(problems.some((line) => line.startsWith(name)), name);
  });
});

test("our own crates are not third-party, whatever they declare", () => {
  withPackages(({ add }) => {
    const ours = add("remote-protocol", null, {}, { source: null });
    assert.deepEqual(notices([ours], { own: (pkg) => pkg.source === null }), { components: [], problems: [] });
    assert.equal(notices([ours]).problems.length, 1);
  });
});

test("a package without a text gets the one above it, else the standard one with its authors", () => {
  withPackages(({ root, add }) => {
    writeFileSync(path.join(root, "LICENSE"), "of the whole repository");
    const { components } = notices([
      add("member", "MIT"), add("mit", "MIT"), add("bsd", "BSD-3-Clause"), add("apache", "Apache-2.0"),
    ], { above: (pkg) => (pkg.name === "member" ? root : null) });
    const text = Object.fromEntries(components.map((one) => [one.name.split(" ")[0], one.texts.join("\n")]));
    assert.equal(text.member, "of the whole repository");
    assert.match(text.mit, /^MIT License\n\nCopyright \(c\) Someone\n[\s\S]*Permission is hereby granted/);
    assert.match(text.bsd, /Copyright \(c\) Someone[\s\S]*Redistribution and use/);
    assert.equal(text.apache, "APACHE");
  });
});

test("a package without a text may offer several licences; one we have the text of is taken", () => {
  withPackages(({ add }) => {
    const { components, problems } = notices([add("objc2-x", "Zlib OR Apache-2.0 OR MIT")]);
    assert.deepEqual(problems, []);
    assert.deepEqual(components[0].texts, ["APACHE"]);
  });
});

test("an MPL crate says where its source is, and has to be the published one", () => {
  withPackages(({ add }) => {
    const published = add("uniffi", "MPL-2.0", {}, { source: "registry+https://github.com/rust-lang/crates.io-index", repository: "https://r" });
    const { components, problems } = notices([published, add("forked", "MPL-2.0", { LICENSE: "MPL" }, { source: "git+https://github.com/x/y" })]);
    assert.match(components[0].url, /unmodified: https:\/\/static\.crates\.io\/crates\/uniffi\/uniffi-1\.0\.0\.crate$/);
    assert.match(components[0].texts[0], /mozilla\.org\/MPL\/2\.0/);
    assert.equal(problems.length, 1);
    assert.match(problems[0], /^forked .*公开源码/);
  });
});

test("texts of the C code inside a crate count; test data and code do not", () => {
  withPackages(({ root, add }) => {
    add("zstd-sys", "MIT", {
      LICENSE: "crate", "zstd/LICENSE": "BSD", "zstd/COPYING": "  GNU GENERAL PUBLIC LICENSE\n Version 2",
      "node_modules/x/LICENSE": "npm", "tests/LICENSE": "test", "src/copying.rs": "code",
    });
    assert.deepEqual(licenceTexts(path.join(root, "zstd-sys")), ["BSD", "crate"]);
  });
});

test("only what ends up in the binary is listed", () => {
  const pkg = (name) => ({ id: name, name, source: name === "root" ? null : "registry" });
  const dep = (name, kind) => ({ pkg: name, dep_kinds: [{ kind }] });
  const metadata = {
    packages: ["root", "used", "deeper", "test-only", "cc", "openssl-src"].map(pkg),
    resolve: { nodes: [
      { id: "root", deps: [dep("used", null), dep("test-only", "dev")] },
      { id: "used", deps: [dep("deeper", null), dep("cc", "build"), dep("openssl-src", "build")] },
      ...["deeper", "test-only", "cc", "openssl-src"].map((id) => ({ id, deps: [] })),
    ] },
  };
  assert.deepEqual(linkedPackages(metadata, "root").map((one) => one.name), ["deeper", "openssl-src", "root", "used"]);
  assert.throws(() => linkedPackages(metadata, "used"));
});

test("each text appears once, with everyone it is for", () => {
  const page = render([
    { name: "beta 1", licence: "MIT", url: "https://b", texts: ["SAME"] },
    { name: "Alpha 1", licence: "MIT", url: "", texts: ["SAME", "OTHER"] },
  ]);
  assert.equal(page.split("SAME").length, 2);
  assert.match(page, /- Alpha 1 \(MIT\)\n- beta 1 \(MIT\) https:\/\/b\n/);
  assert.match(page, /\nAlpha 1, beta 1\n=+\n\nSAME\n/);
});

test("a git checkout is known by its path", () => {
  assert.equal(gitCheckout("/h/.cargo/git/checkouts/repo-1a/abc/crates/x/Cargo.toml"), "/h/.cargo/git/checkouts/repo-1a/abc");
  assert.equal(gitCheckout("/h/.cargo/registry/src/x-1/Cargo.toml"), null);
});
