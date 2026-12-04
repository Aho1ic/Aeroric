# Agent Note: 主线 M1：交付物整份打开，委派卡上的文件名能点

Status: implemented

## Problem

主线“跨模型交付走通”（[计划](../../proposed/feature/2026-12-04-mainline-cross-model-delivery.md)）的第一段：做完以后，用户要能从原任务直接打开最终文件。

动手前（`main@81cbb78e`）的情况：
- 宿主的 `artifacts.read` 能分段读完整个版本，文本用 utf8，其他用 base64，带 `nextOffset`；
- Mac 进度页“交付物”一节点“打开”时只读一段：`ArtifactText.readLimit` 是 256 KB，超过的部分只在底部写“只显示了前 …”，没有办法往下读；
- 二进制文件（PDF、图片、表格）只显示“这是二进制文件（…），这里不显示它的内容。”；
- 委派卡脚注里的“交付 summary.md（第 1 版）”是文字，点不开。要看子会话交付了什么，得先打开子会话、再找进度页。

## Decision

**宿主：`artifacts.export {taskId, artifactId, version?}`。**
- 把那个版本从 git 对象库里整份取出，写到数据目录的 `artifact-cache/<artifactId>@<version>/<文件名>`，返回路径和大小；
- 文件名保留原名，Quick Look 和 Finder 按扩展名认类型；
- 内容就是那个 blob，所以已经有同样大小的文件就直接返回，不再写；
- 先写 `.<名字>.partial` 再改名，中途失败不留半截文件；
- 每次导出时清掉 7 天前写的（`EXPORT_KEEP_MS`），再打开会重新写；
- 版本的查找（指定版本，或者现在站着的那一版）从 `read` 里抽成 `locate`，两处共用。

**Mac 进度页：**
- 文本且一段读得完（256 KB 以内）：照旧在弹窗里显示；
- 二进制文件，或者文本超过一段：先导出，再用 Quick Look 在 App 里预览整份文件（SwiftUI 的 `quickLookPreview`）。PDF、图片、表格、长文本 Quick Look 都能看；
- 行的右键菜单多一项“在 Finder 中显示”。

**委派卡：**
- 有子会话时，脚注里不再写“交付 …”，改成一行按钮：“交付 [report.md · 第 2 版] …”，最多 3 个，再多写“等 N 个，见子会话的进度页”；
- 点按钮导出子任务的那个版本，用 Quick Look 打开；
- 没有子会话 id 的旧卡照旧在脚注里写文字。

## Alternatives considered

**PDF 在中栏的 PDF 阅读器里打开（计划里原来这么写）。** 最强的理由是能用中栏的批注，把摘录加到会话。没选：中栏预览按项目里的路径或关联文件夹工作（`ResourcePreviewTarget`、`ResourceMedia.localURL`），导出的版本在数据目录里，不属于任何项目，接进去要给预览加一种新的来源。Quick Look 已经能看 PDF；要批注时，用户可以打开项目里的同一个文件。以后有需要再接。

**用系统默认 App 打开。** 没选：会把别的 App 切到前台。Quick Look 在 App 里预览，要用别的 App 时再“在 Finder 中显示”。

**App 自己分段读完再拼成文件，不加宿主方法。** 没选：大文件要来回很多次，base64 还要在 App 里解码；宿主就在本机，直接写文件最省。手机读交付物（M4）另走分段读取。

**文本超过 256 KB 时在弹窗里接着往下读。** 没选：SwiftUI 的 `Text` 放几 MB 文本会卡；Quick Look 读大文本没有这个问题。

**计划里还写了“审查卡上被审的文件”“回合结束处的交付物”也要能点。** 这一批没做：
- 审查卡列的是审查者读过的项目文件，不是交付物的版本，点开应该是项目文件预览，已经有了；
- 回合结束处的改动卡已经能展开每个文件的改动。
- 真正缺的是委派卡（子会话的交付物在别的任务里）和整份打开。

## Consequences

- 进度页和委派卡上，任何大小、任何格式的交付物都能整份看；
- 数据目录多一个 `artifact-cache/`，只放用户打开过的版本，7 天后清掉；
- 进度页打开大文本和二进制不再弹出 Aeroric 自己的弹窗，而是 Quick Look 面板；
- “比较”两个版本仍只比前 256 KB，二进制照旧不能比。

## Verification

- Rust：`artifacts_tests::a_version_is_exported_whole_once_under_its_own_name`：
  - 比一段还大的二进制版本整份导出，字节一致，文件名是原名；
  - 再导出一次是同一个文件，修改时间不变；
  - 现在的版本单独一个文件；
  - 没有的交付物或版本报错。
- Swift：
  - `ArtifactPanelTests.testTheStoreListsExcludesOpensAndCompares`：二进制和超过一段的文本走导出并给出 Quick Look 的路径，短文本照旧在弹窗里，“在 Finder 中显示”拿到导出路径；
  - `testADelegationCardSaysWhatTheChildDelivered`：没有子会话时脚注写交付，有子会话时改成按钮，按钮文字“report.md · 第 2 版”。
- 全量验证在 Mac mini 上跑；界面效果靠下一轮目检。
