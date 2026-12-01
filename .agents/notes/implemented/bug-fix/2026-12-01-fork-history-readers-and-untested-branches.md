# Agent Note: 导出、找回会话和按改动算成本也接上分叉前的历史；补上换来源和网关的两处测试；文件监视测试不再偶尔失败

Status: implemented

## Problem

1128a 让 `transcript_file::read_to_string` 读 Codex 分叉时，把 `history_base` 指向的原线程接回来。不走这个函数的读取方，仍然只看到分叉之后的部分：
- **导出**（`sessions/export.rs`）：逐行打开文件。换过来源的会话，导出的 Markdown 从换来源那一轮开始；
- **找回会话**（`sessions/resume.rs` 的 `first_user_message`）：逐行读前 2000 行，找第一条用户消息。分叉里换来源前的消息都不在，找到的是分叉后的第一条，或者一条也没有。`recover_session` 拿它和任务的提示比，就比不上；
- **按改动算成本**（宿主 `services.rs` 的 `stats_of_tail`，`session.changeCost` 调它）：读会话文件的尾部。换来源前的那些轮次不计入成本。

另外三处一直没有测试，或者测试不稳：
- 1128a 写了“再换一次来源时，把分叉接着的线程一起拷过去”（宿主 `copy_transcript`），一直没有测试。1129a 的目检也没走到这条路径；
- 1129c 写了“客户端收齐回答再断开，记成功”（`ProxyBodyState::drop` 的成功分支），也没有测试；
- `tests/files.rs` 的 `watcher_spawns_and_cancels` 偶尔失败。它只写一次文件，等 5 秒。FSEvents 的流在 `spawn` 返回之后才真正开始，紧跟着的那次写入可能落在开始之前；先到的一批也可能只有目录本身。

## Decision

- `transcript_file` 加两个读取函数：
  - `open_with_history`：读第一行；不是分叉，就把这一行接回去，照常逐行读；是分叉，就整份读进来，按 `read_to_string` 的方式接上原线程；
  - `tail_with_history`：不是分叉，照旧取尾部；是分叉，从接好的全文里取最后那段。
- 导出和 `first_user_message` 改用 `open_with_history`。`stats_of_tail` 加一个参数 `with_history`：
  - 算成本时传 `true`，Codex 走 `tail_with_history`；
  - 判断重试的那一处传 `false`，照旧只读分叉自己的尾部。重试只看最新一轮；而进行中的会话每长一点，缓存就失效一次，不值得每次都把原线程整份读一遍。
- 补两条测试：
  - 宿主 `move_tests::a_second_move_takes_the_thread_a_fork_continues`：第一次换来源留在新家里的原线程已经被 Codex 压缩成 `.zst`，分叉挨着它。第二次换来源后，两份都到了新的家，原线程的名字是解压后的 `.jsonl`；从拷过去的分叉读出来，历史是完整的；
  - 网关 `stress_tests::a_client_leaving_after_the_last_event_is_a_success`：上游发完 `message_stop` 后不关连接，继续发保活注释；客户端读到 `message_stop` 就挂断。三次请求都记成功，状态码 200，没有错误，输出 token 照记。
- 宿主的测试要造 `.zst` 文件，所以 `aeroric-host` 加了 dev 依赖 `zstd = "0.13"`，和 `aeroric-core` 是同一个 crate 同一个版本；`Cargo.lock` 只多了这一行依赖。
- 文件监视测试改成每 500 毫秒写一次，不相关的批次跳过，10 秒内必须等到含这个文件的一批。

## Alternatives considered

**所有逐行读取都改成 `read_to_string`。** 没选：会话文件可能很大，大部分读取方只要前几行（`session_meta`、会话 id、cwd）或者只要尾部。只有在第一行就能看出是分叉时才整份读，普通会话照旧流式读。

**`resume.rs` 里只读头几行的探测（会话 id、开始时间、cwd、能不能原生恢复）也接上原线程。** 没改：它们读的都是分叉自己的 `session_meta`，分叉有自己的 id 和 cwd。开始时间取的是分叉的时间，这是这条线程的开始。

**文件监视测试换成轮询式的 watcher。** 没选：测试要验证的就是 FSEvents 这条实现，只需要让它不赌第一次写入的时机。

## Consequences

- 换过来源的会话：导出有完整历史；找回会话按第一条真正的用户消息来比；成本统计也算上换来源前的轮次。
- 一份分叉被导出或计成本时，原线程会多读一遍。只有分叉才这样，成本统计的结果有缓存（文件长度和修改时间不变就不重算）。
- 每次启动 Codex 都报“failed to install system skills … Permission denied (os error 13)”，这次查清了，和 Aeroric 无关：`~/.codex/skills/.system` 归 root 所有，6 月 2 日建的，Codex 以用户身份删不掉。从 11 月 5 日起 host.log 里记了 372 次，要用户自己处理权限。

## Verification

- Rust：
  - `sessions::transcript_file::tests::a_fork_reads_with_the_history_it_was_forked_from` 加了断言：`open_with_history` 读出来和 `read_to_string` 一样；`tail_with_history` 取全文和取最后 16 字节都对；普通文件照旧；
  - 新增 `move_tests::a_second_move_takes_the_thread_a_fork_continues` 和 `stress_tests::a_client_leaving_after_the_last_event_is_a_success`；
  - `tests/files.rs::watcher_spawns_and_cancels` 改了写法。
- 2026-12-01 16:41，Mac mini 上全量验证全部通过：4113 个测试过、0 个失败，比上一次多的 2 个就是新加的这两条测试；Swift、协议契约、笔记、文档检查也都通过。
- 这次同步时发现 `remote.sh` 的一个问题，顺带修了：
  - 同步时排除哪些路径，是按本机现有的、被 git 忽略的文件列出来的。本机当天清理掉了 `core/target`，清单里就没有它，`rsync --delete` 便去删远端那份；
  - 远端的 `core/target` 被删掉一部分，从 28G 降到 24G，Rust 测试从 177 秒变成 518 秒；
  - 现在 `core/target`、`.artifacts`、`.build`、`node_modules` 固定排除，`--delete` 不再碰它们；
  - 接着跑了一次 `remote.sh build`：没有删除警告，远端 `core/target` 保持 24G，新包已拷回本机并启动。
