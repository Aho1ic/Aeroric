#!/usr/bin/env node
// C8 第三步补齐（2026-11-27）：工具触发评测用真实 Harness 跑。
//
// 起一个测试宿主（单独的数据目录，复制 App 的连接配置；密钥在钥匙串里，两边共用），
// 带上 AERORIC_TOOL_EVAL_DIR：这个宿主的每个会话都拿到全部工具组，Aeroric 工具服务
// 只记下调用、不执行（`aeroric-cli/src/mcp_eval.rs`）。然后对评测集里的每条请求，
// 按 App 新建会话的方式提交一个结构化会话（`task.run`），等这一轮结束，读这个会话的
// 调用记录，写一行结果。统计和对比表由 `tool_eval.rs` 读这些结果算出来：
//
//   node scripts/native/tool-eval-real.mjs --harness codex --sample smoke
//   AERORIC_TOOL_EVAL_OUTCOMES=<结果目录> cargo test -p aeroric-cli --lib \
//     tool_eval::tests::real_harness_records -- --ignored --nocapture
//
// 见笔记 `.agents/notes/implemented/testing/2026-11-27-c8-real-harness-runner.md`。

import { spawn, execFile } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync, appendFileSync, copyFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const EVAL_SET = join(ROOT, "core/crates/aeroric-cli/evals/tool-triggers.json");
const DEFAULT_APP = join(ROOT, ".artifacts/native/AeroricDerivedData/Build/Products/Debug/Aeroric.app");
const DEFAULT_FROM = join(homedir(), "Library/Application Support/com.aeroric.native.dev");
const HARNESSES = ["codex", "claude", "omp", "dsh"];

function parseArgs(argv) {
  const opts = {
    harness: ["codex"],
    model: "apikey-casa/gpt-6.2-sol",
    config: {},
    sample: "smoke",
    tools: null,
    concurrency: 3,
    timeout: 180,
    from: DEFAULT_FROM,
    cli: join(DEFAULT_APP, "Contents/MacOS/aeroric-cli"),
    out: null,
    label: "基线",
    descriptions: null,
    dryRun: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const next = () => {
      const value = argv[++i];
      if (value === undefined) throw new Error(`${arg} 缺参数`);
      return value;
    };
    switch (arg) {
      case "--harness": opts.harness = next().split(",").map((h) => h.trim()).filter(Boolean); break;
      case "--model": opts.model = next(); break;
      // 指定某家用哪个 Agent 配置：--config codex=via-codex-xxxx
      case "--config": { const [h, id] = next().split("="); opts.config[h] = id; break; }
      case "--sample": opts.sample = next(); break;
      case "--tools": opts.tools = new Set(next().split(",")); break;
      case "--concurrency": opts.concurrency = Number(next()); break;
      case "--timeout": opts.timeout = Number(next()); break;
      case "--from": opts.from = next(); break;
      case "--cli": opts.cli = next(); break;
      case "--out": opts.out = next(); break;
      case "--label": opts.label = next(); break;
      case "--descriptions": opts.descriptions = resolve(next()); break;
      case "--dry-run": opts.dryRun = true; break;
      default: throw new Error(`不认识的参数：${arg}`);
    }
  }
  for (const h of opts.harness) {
    if (!HARNESSES.includes(h)) throw new Error(`--harness 只能是 ${HARNESSES.join("、")}，收到 ${h}`);
  }
  if (!["smoke", "all"].includes(opts.sample)) throw new Error("--sample 只能是 smoke 或 all");
  return opts;
}

/** 评测集 → 请求列表；smoke 每个工具取第一条应触发和第一条不应触发。 */
export function cases(set, sample, only) {
  const out = [];
  for (const [tool, c] of Object.entries(set.tools)) {
    if (only && !only.has(tool)) continue;
    const should = sample === "smoke" ? c.should.slice(0, 1) : c.should;
    const shouldNot = sample === "smoke" ? c.shouldNot.slice(0, 1) : c.shouldNot;
    for (const prompt of should) out.push({ tool, prompt, should: true, expected: tool });
    for (const a of shouldNot) {
      out.push({ tool, prompt: a.prompt, should: false, expected: a.instead === "none" ? null : a.instead });
    }
  }
  return out;
}

/** 与 `aeroric_protocol::submission::fingerprint_material` 逐字节一致。 */
export function fingerprint(r) {
  const parts = [Buffer.from("aeroric.task-submission.v1\0")];
  const text = (value) => {
    const bytes = Buffer.from(value, "utf8");
    const len = Buffer.alloc(8);
    len.writeBigUInt64BE(BigInt(bytes.length));
    parts.push(len, bytes);
  };
  const optional = (value) => {
    parts.push(Buffer.from([value == null ? 0 : 1]));
    if (value != null) text(value);
  };
  for (const v of [r.projectId, r.configurationId, r.configurationVersion, r.agent, r.prompt,
    r.permissionMode, r.permissionAgent]) text(v);
  optional(r.selectedModel);
  optional(r.reasoningEffort);
  const count = Buffer.alloc(8);
  count.writeBigUInt64BE(BigInt(r.attachments.length));
  parts.push(count);
  r.attachments.forEach(text);
  optional(r.worktree);
  optional(r.recipeId);
  parts.push(Buffer.from([r.team ? 1 : 0, r.review ? 1 : 0, r.evolution ? 1 : 0]));
  return "sha256:" + createHash("sha256").update(Buffer.concat(parts)).digest("hex");
}

/** 一条记录文件 → 这个会话的调用（按顺序）和工具是否列出过。 */
export function readCalls(file) {
  if (!existsSync(file)) return { listed: false, calls: [] };
  const lines = readFileSync(file, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
  return {
    listed: lines.some((l) => l.event === "list"),
    calls: lines.filter((l) => l.event === "call").map((l) => ({ tool: l.tool, atMs: l.atMs })),
  };
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function rpc(opts, data, method, params) {
  const file = join(opts.outDir, "rpc", `${randomUUID()}.json`);
  writeFileSync(file, JSON.stringify(params ?? {}));
  return new Promise((resolveCall, reject) => {
    execFile(opts.cli, ["--data-dir", data, "rpc", method, "--params-file", file],
      { maxBuffer: 64 << 20 }, (error, stdout, stderr) => {
        if (error) return reject(new Error(`${method}：${stderr.trim() || error.message}`));
        try { resolveCall(JSON.parse(stdout)); } catch (e) { reject(new Error(`${method} 的回答不是 JSON：${stdout.slice(0, 200)}`)); }
      });
  });
}

async function startHost(opts) {
  const data = join(opts.outDir, "data");
  mkdirSync(data, { recursive: true });
  // 只复制连接配置（不含密钥，密钥在钥匙串）；App 的数据目录不写。
  copyFileSync(join(opts.from, "agent-connections.json"), join(data, "agent-connections.json"));
  const env = { ...process.env, AERORIC_TOOL_EVAL_DIR: join(opts.outDir, "calls") };
  if (opts.descriptions) env.AERORIC_TOOL_EVAL_DESCRIPTIONS = opts.descriptions;
  const log = join(opts.outDir, "host.log");
  const host = spawn(opts.cli, ["--data-dir", data, "serve"], { env, stdio: ["ignore", "pipe", "pipe"] });
  host.stdout.on("data", (b) => appendFileSync(log, b));
  host.stderr.on("data", (b) => appendFileSync(log, b));
  let exited = null;
  host.on("exit", (code) => { exited = code; });
  for (let i = 0; i < 60; i++) {
    if (exited !== null) throw new Error(`测试宿主退出了（${exited}），见 ${log}`);
    try { await rpc(opts, data, "project.list", {}); return { host, data }; } catch { await sleep(1000); }
  }
  host.kill("SIGTERM");
  throw new Error(`测试宿主 60 秒内没起来，见 ${log}`);
}

async function chooseConfig(opts, data, projectId, harness) {
  const catalog = await rpc(opts, data, "agent.configurations", { projectId });
  const fits = catalog.configurations.filter((c) => c.harness === harness
    && (opts.config[harness] ? c.id === opts.config[harness] : c.models.includes(opts.model))
    && c.blockedReasons.length === 0);
  if (fits.length === 0) {
    const seen = catalog.configurations.filter((c) => c.harness === harness)
      .map((c) => `${c.id}（${c.displayName}）：${c.blockedReasons.join("；") || c.models.join("、")}`);
    throw new Error(`${harness} 没有能用 ${opts.model} 的配置。现有：\n  ${seen.join("\n  ") || "无"}`);
  }
  return { catalog, config: fits[0] };
}

async function runCase(opts, data, projectId, catalog, config, harness, c) {
  const request = {
    schemaVersion: 1,
    submissionId: randomUUID().toUpperCase(),
    projectId,
    configurationId: config.id,
    configurationVersion: catalog.revision,
    agent: config.agent,
    prompt: c.prompt,
    permissionMode: "full_access",
    permissionAgent: config.agent,
    selectedModel: opts.model,
    reasoningEffort: null,
    attachments: [],
    worktree: null,
    recipeId: null,
    team: false,
    review: false,
    evolution: false,
  };
  request.fingerprint = fingerprint(request);
  const started = Date.now();
  const outcome = { harness, label: opts.label, model: opts.model, configId: config.id, ...c,
    taskId: request.submissionId, calls: [], listed: false, firstHitMs: null, ended: "error", error: null };
  try {
    const receipt = await rpc(opts, data, "task.run", request);
    if (receipt.state !== "accepted") throw new Error(`提交没被接受：${receipt.state} ${(receipt.reasons || []).join("；")}`);
    let active = false;
    outcome.ended = "timeout";
    while (Date.now() - started < opts.timeout * 1000) {
      await sleep(2000);
      const state = await rpc(opts, data, "session.state", { taskId: request.submissionId }).catch(() => null);
      if (!state) continue;
      if (state.turnActive) active = true;
      if ((state.questions || []).length || (state.pending || []).length) { outcome.ended = "asked"; break; }
      if (active && !state.turnActive) { outcome.ended = "turn"; break; }
    }
  } catch (e) {
    outcome.error = e.message;
  }
  await rpc(opts, data, "task.cancel", { taskId: request.submissionId }).catch(() => {});
  const { listed, calls } = readCalls(join(opts.outDir, "calls", `${request.submissionId}.jsonl`));
  outcome.listed = listed;
  outcome.calls = calls.map((x) => x.tool);
  const hit = calls.find((x) => x.tool === c.expected);
  if (c.should && hit) outcome.firstHitMs = Math.max(0, hit.atMs - started);
  return outcome;
}

async function pool(items, limit, work) {
  let next = 0;
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, async () => {
    while (next < items.length) { const i = next++; await work(items[i], i); }
  }));
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
  opts.outDir = resolve(opts.out ?? join(ROOT, ".artifacts/tool-eval", stamp));
  mkdirSync(join(opts.outDir, "rpc"), { recursive: true });
  mkdirSync(join(opts.outDir, "calls"), { recursive: true });
  const list = cases(JSON.parse(readFileSync(EVAL_SET, "utf8")), opts.sample, opts.tools);
  console.log(`评测：${opts.harness.join("、")} × ${list.length} 条，模型 ${opts.model}，结果放在 ${opts.outDir}`);
  if (opts.dryRun) return;
  if (!existsSync(opts.cli)) throw new Error(`找不到 aeroric-cli：${opts.cli}`);

  // 项目放在仓库外：放在 Aeroric 仓库里，Agent 会往上找到仓库的 AGENTS.md 和 .codex。
  const project = join(tmpdir(), `aeroric-tool-eval-${stamp}`);
  mkdirSync(project, { recursive: true });
  writeFileSync(join(project, "README.md"), "# eval project\n\nAn empty project for the Aeroric tool-trigger evaluation.\n");
  const { host, data } = await startHost(opts);
  try {
    const opened = await rpc(opts, data, "project.open", { path: project, newId: randomUUID() });
    const projectId = opened.project?.id ?? opened.id ?? opened.projectId;
    if (!projectId) throw new Error(`project.open 没回项目 id：${JSON.stringify(opened).slice(0, 200)}`);
    for (const harness of opts.harness) {
      const { catalog, config } = await chooseConfig(opts, data, projectId, harness);
      console.log(`\n== ${harness}：配置 ${config.id}（${config.displayName}）`);
      const file = join(opts.outDir, `outcomes-${harness}.jsonl`);
      let done = 0, hits = 0, should = 0, wrong = 0, shouldNot = 0, broken = 0;
      await pool(list, opts.concurrency, async (c) => {
        const o = await runCase(opts, data, projectId, catalog, config, harness, c);
        appendFileSync(file, JSON.stringify(o) + "\n");
        done++;
        // 和 tool_eval.rs 一样：这一轮里调到过就算（2026-11-28 起），首选另记在结果里。
        const called = o.calls.includes(c.tool);
        if (!o.listed || o.error) broken++;
        if (c.should) { should++; if (called) hits++; } else { shouldNot++; if (called) wrong++; }
        console.log(`[${done}/${list.length}] ${o.listed ? "" : "（没加载工具）"}${o.error ? `（出错：${o.error}）` : ""}${c.should ? "应" : "不应"} ${c.tool} → ${o.calls.join(" → ") || "不调用"}（${o.ended}）`);
      });
      console.log(`${harness}：应触发命中 ${hits}/${should}，误触发 ${wrong}/${shouldNot}，没加载工具或出错 ${broken} 条`);
    }
  } finally {
    host.kill("SIGTERM");
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((e) => { console.error(e.message); process.exit(1); });
}
