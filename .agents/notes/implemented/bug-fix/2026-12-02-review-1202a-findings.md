# Agent Note: 目检 1202a：渠道不收这个接口的 403 被当成登录失效；衍生配置的登录横幅不写名字；“N 轮待验收”压住第一条消息

Status: implemented

## Problem

目检 1202a（报告 `~/Documents/computer-use/2026-12-02-1520-aeroric-review-1202a/report.md`）是清理待目检清单的第一轮，只观察、不修。14 项里 7 项已过、2 项没过、5 项没测成。

**已过：**
- 新建的会话排在项目最上面（2026-11-17 目检发现 ①），运行时转圈，结束后变成绿色对勾；
- 委派（B6 第二步、B3、E5、按钮标识）：
  - 委派卡写“交付 summary.md（第 1 版）”，验收行写“通过 · 依据：自动检查 · 第 1 轮”；
  - 子会话第一行是“[Aeroric 委派] 来自：用户（经主会话 …）”；
  - 主会话收到的结果以“[Aeroric 委派结果] 来自：子会话”开头，带“交付物”一段 `review-1202a/summary.md：art-14f1d040f74a@1`；
  - 主会话调 `aeroric_context.artifact_read` 读回 `SUMMARY-1202A`；
  - 卡上每个按钮都有自己的辅助功能标识（`delegation.open`、`delegation.acceptance.pass.a1` 等），不是外层的 `delegation.card`；
  - 终端里改了交付的文件后，验收行变成“需要重新确认”，进度页“验收 0/1”。

**没过 1：Claude 会话报 403，界面写“登录失效”。**
- 新建 Claude › Magpie › `chatflow/gpt-6.2-sol`，第一轮 1.1 秒就“没跑成（登录失效）”；
- 输入框上方还有红色横幅“登录已失效：Claude（本机 · Agent 配置）”，按钮是“去登录”；
- 错误原文：`Failed to authenticate. API Error: 403 Chatflow: This gateway only supports /v1/responses; /v1/chat/completions is disabled (HTTP 403, permission_error, …)`。

查下来：
- 网关记录（`router_requests`）里这一条的出站端点是 `/v1/messages`，Aeroric 的网关没有转换协议：Magpie 这个连接声明了三种协议，Claude 直连；
- 把它转成 `/v1/chat/completions` 的是 Magpie 聚合器自己，它背后的 Chatflow 只收 `/v1/responses`。同一个连接上 Codex 走 `/v1/responses`，5 次都是 200；
- Claude Code 把所有 403 都归成 `authentication_failed`，打出 “Failed to authenticate”；
- Aeroric 有两处都按“登录”认：
  - `turn_outcome::classify` 看到 `authentication`，判成 `Login`；
  - 登录台账 `auth_failure` 看到 `403`，把这个配置记成登录失效，写进 `login-state.json`；
- 重新登录解决不了这个问题。这个渠道要换协议，或者换型号。

**没过 1 附带：横幅里配置名丢了。**
- 新建会话页按连接给出的配置是衍生出来的（`via-claude-<连接 id 的哈希>`），不存进 `configs`；
- 宿主的 `config_label` 只在存下的 `configs` 里找，找不到就退回 Harness 名，于是写成“Claude（本机 · Agent 配置）”，看不出是 Magpie。

**没过 2：子会话顶部的“1 轮待验收”压住第一条消息。** 浮标浮在对话上方：上边距 6、高 24，下沿在 30；对话内容的上边距是 24，滚到顶时第一条消息的上缘被盖住。

**没测成：**
- S3 换模型重跑、S4 审查回环：执行的 Codex 说“受当前会话的测试执行限制”，停在 S2 h；
- S2 i 手动“通过”：同样停在点“通过”之前；
- 悬停说明：Computer Use 没有悬停。

## Decision

- 新加 `turn_outcome::endpoint_unsupported`：错误文字里有 `/v1/`，同时有 “only supports”“is disabled”“not supported”“unsupported” 之一，就是“渠道不收这个接口”；
  - `classify` 最先检查它，判成 `Rejected`（页面写“请求被拒”）；
  - 登录台账的 `auth_failure` 遇到它返回 false，不再记登录失效，也就没有横幅和“去登录”。
- 宿主 `config_label` 改用 `ConnectionsDocument::config(id)`，衍生的 `via-…` 配置也能取到名字（连接的名字，比如 Magpie）。
- 会话页：浮在对话顶上的那组胶囊（Agent 升级、N 轮待验收）量出高度，对话内容的上边距加上这个高度。没有胶囊时高度是 0，和原来一样。

## Alternatives considered

**网关遇到这种 403，自动改用 Responses 再发一次。** 没选：转换发生在 Magpie 里面，Aeroric 的网关不知道 Magpie 把哪个型号送到哪里；靠错误文字猜协议再重发，猜错了会多花一次请求。连接设置里本来就能按型号指定协议（R10：给按协议分流的聚合器用的），把 `chatflow/*` 设成只走 Responses，Claude 的请求就会由 Aeroric 的网关转成 Responses。这要用户在 Agent 配置里改，Aeroric 不替用户改。

**只改 Claude 驱动，不信 Claude 的 `authentication_failed`。** 没选：401、“分组已停用”这些 403 确实是密钥或登录的问题，仍然要提示。只把“接口不对”这一类单独认出来，其余照旧。

**把对话的上边距固定加大。** 没选：没有胶囊的会话顶上会空出一截；升级胶囊和待验收胶囊可能同时出现，高度不固定。

## Consequences

- 这类 403 的一轮写“没跑成（请求被拒）”，原文照样显示，不再出现“登录已失效”和“去登录”；
- 1202a 已经写进 `login-state.json` 的那条（`claude|local|via-claude-8bafc3aaef9e41c0`）不会自己消失：同一个配置下一次有一轮跑完时才清掉，或者用户换成能用的型号跑一轮；
- 判断靠英文错误原文。别的网关换了说法（比如中文“不支持该接口”）就认不出来，仍按原来的规则判；
- 想让 Claude 用上 Magpie 的 chatflow 型号，要在连接里把这些型号的协议设成 Responses。目检里 Claude 先用别的型号。

## Verification

- Rust：`sessions::turn_outcome::tests::real_errors_are_told_apart` 加了 1202a 的原文：判成 `Rejected`，`auth_failure` 为 false；“API Key 所属分组已停用”的 403 仍然是登录问题。
- Swift：会话页没有新的单元测试，靠下一轮目检看“N 轮待验收”和第一条消息不重叠。
- 全量验证在 Mac mini 上跑（`scripts/native/remote.sh verify`）。
