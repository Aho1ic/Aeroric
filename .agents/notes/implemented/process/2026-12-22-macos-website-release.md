# Agent Note: macOS 官网版的发布脚本：先能演练，缺证书、bundle id、版本号时拒绝

Status: implemented

## Problem

[Apple-only 分发](2026-10-12-apple-only-distribution.md)定了 macOS 版用 Developer ID 签名、公证后放官网下载，但一直只有日常用的 Debug 包：没有 Release 构建，没有 hardened runtime 和权限文件，没有公证，DMG 脚本还在找旧桌面端的程序名。

2026-12-22 查下来，还有几处不能带给用户：

- 数据目录很深时，宿主的 socket 放在 `/tmp/aeroric-<哈希>.sock`。文件名算得出来，同一台 Mac 上的别的用户可以先占住，等客户端把 token 送上门；客户端不核对对面是谁。
- `HostSupervisor` 每次启动都往 `/tmp/aeroric-slot-trace` 写调试记录，Release 包也写。
- 从网上下载的包带隔离标记。宿主把 helper 装到数据目录时用 `ditto` 原样带过去，后台启动时系统会弹窗。
- 二进制里有构建账号的主目录路径（`aeroric-cli` 里近三千处）。
- 包里没有第三方许可文本，`LICENSE` 却说有。
- `Info.plist` 没有一条用途说明。

正式发布还缺用户才能定的东西（见“首个公开版之前”）。流水线不等它们：能先做、先验证的先做完，缺的让脚本自己说出来。

## Decision

**一个脚本，三种跑法。** `scripts/native/release.mjs`（`pnpm native:release`）：

- `--preflight` 把正式发布缺的一次列全；
- `--rehearse` 走同样的构建、签名、校验、DMG，签名用 ad-hoc 加 hardened runtime，不联系 Apple；
- 不带参数是正式发布，前面列的缺一条就拒绝（退出码 3），**绝不退回 ad-hoc 或别的证书**。

步骤是一份数据（`releasePlan`），`--plan` 打印的就是实际执行的，所以签名顺序、参数在 Linux 上就能测。

**代码修复。**

- 长路径的 socket 改放每用户缓存目录（`/var/folders/…/C/`，0700，系统不自动清理）。Rust 的 `uds::default_socket_path` 和 Swift 的 `SandboxDataRoot.socketPath` 都直接问 `confstr(_CS_DARWIN_USER_CACHE_DIR)`，必须一起改。绝不用 `/tmp`；也不看 `TMPDIR`：App 启动宿主时不传它，两端会算出不同的路径。问不到就原样返回长路径，由宿主拒绝并说明。
- `bind_listener` 正好 104 字节也拒绝：`sun_path` 里要留结尾的 NUL。
- `install_helper` 拷完用 `xattr -dr` 去掉隔离标记。`ditto --noqtn` 名字对，但去不干净：实测文件上的标记照样过去，新写的测试抓到的。
- 删掉 `/tmp/aeroric-slot-trace`。

**工程。**

- 新增 `Release` 配置，由 `Config/Release.xcconfig` 给出，只构建 arm64，另存 dSYM。
- App 的 bundle id 改成由每个配置的 `AERORIC_APP_BUNDLE_ID` 决定。Debug 和 ReleaseLocal 写的还是 `com.aeroric.native.dev`，数据目录和授权不变。
- helper 的版本号跟 App 走。`Info.plist` 加五条用途说明（自动化、局域网、桌面、文稿、下载）。

**签名和权限。** 由内到外：`cua-driver`、helper、`aeroric-cli`、外层 App，全部 hardened runtime，不用 `--deep`。两个没有 Info.plist 的工具用固定标识，因为钥匙串的授权从首个版本起就认它。只有外层 App 有一项权限：Apple Events，用于导入 Apple 备忘录和 Agent 跑的脚本，系统把它们都算到启动它们的 App 头上。

这是**起步的一份，不是验证过的全集**。摄像头、麦克风、通讯录这些没有给：Ghostty、Warp、Orca 给了，因为用户会在它们里面跑需要这些权限的命令行程序。要不要跟，等 Developer ID 签的包实际用过再定，加的时候在这里写理由。

**包里不留构建账号的路径。** 校验时扫包里的每个文件，找到这台机器的主目录就停。只找它自己的：SwiftTerm 里有它作者的路径，不归我们管。为此要三样，少一样都过不了（OpenSSL 的编译参数和 dbx 的目录是演练里查出来的）：

- Rust、C、Swift 的编译器把主目录换成 `/build`。C 的那条用 `CCC_OVERRIDE_OPTIONS` 加在 clang 里面，不走 `CFLAGS`：OpenSSL 会把编译它的参数写进库里，改名的参数自己就带着主目录。
- 编译目录放在每用户缓存目录下：OpenSSL 还会把安装路径原样写进库里。这个路径在别人的 Mac 上不存在，普通用户也建不出来。
- 源码经同一处的一个链接去编：`dbx-core` 把编译时自己所在的目录当文字留着，编译器参数改不了它。

**每次从头编译，编完删掉编译目录。** cargo 按文件时间判断新旧，从另一份代码同步过来的文件可能比上次编译还早。演练时真的碰到：换了一份代码，`aeroric-protocol` 用的还是上一份编出来的，好在编不过。发布不能靠运气，多花几分钟。`cua-driver` 的源码钉在一个提交上，编好的那份留着。Swift 包的源码也留着，有一次演练就断在从 GitHub 克隆上；工程文件是生成的，Xcode 每次会重新挑间接依赖的版本，所以编完要和测试用的 `Package.resolved` 逐个核对提交。

**构建机上没有 dbx 的 git。** 同步时不带它，也不改这条规则。提交、分支、构建号、标签、dbx 的提交和补丁，在有 git 的机器上查好写成一个小文件（`--write-facts`），构建机读（`--facts`）。`remote.sh release` 把这两步连起来。正式发布还要求构建机上那份代码的提交和文件里的一样、没有改动。

- `.artifacts/` 不算改动：`.gitignore` 只忽略了其中一部分，`git status` 总会列出它。
- `../dbx` 允许的改动只有安全补丁，按补丁的内容比对，不是按文件名。`vendor/wry` 不算，它是 dbx 自己桌面端的窗口层，`aeroric-cli` 里没有。

**公证两次。** 先公证 App、钉票据，再做 DMG、签名、公证、钉票据。做成 DMG 以后里面的 App 钉不了票据，而有自己的票据，拷出来第一次打开不用联网。提交编号在等待之前就存下，断线后 `--resume` 接着等同一个。

**第三方许可。** `notices.mjs` 按实际编进去的依赖收集（正常依赖，加上带 C 源码的 `*-src`）。没写许可证、不在允许清单里、找不到文本，都停下。Aeroric 自己的 crate 除外：`remote-protocol` 没写许可证，不除外第一次跑就停。几十个 crate 发布时没带许可文本，用仓库根目录的那份，再没有就用标准文本加上它自己写的作者。

第一次跑就查出一件事：`cua-driver` 的依赖里有 8 个 `uniffi` 的 crate 是 MPL-2.0，[桌面操作](../feature/2026-12-05-desktop-use-v1.md)定下来时只看了 Cua 自己的 MIT。MPL-2.0 只管它自己的文件，编进闭源的 App 可以，条件是告诉用户源码在哪；所以允许，但只认 crates.io 上没改过的原版，并在声明里写出源码地址。

**演练不能碰日常版。** 演练包和日常版共用 bundle id、数据目录、钥匙串条目和 helper。脚本从不启动 App 和 helper，真正执行的只有 `aeroric-cli --version`；`serve` 会去开钥匙串。包留在构建机上，最后一行写明不能分发、不要打开。

**Release 构建里修掉的。**

- `core/Cargo.toml` 给 release 的构建脚本和过程宏关掉 strip：Xcode 27 的 `strip` 会把过程宏的库弄坏，凡是用 derive 的 crate 都报 “can't find crate”。
- `build-cua-driver.sh` 不再让 `RUSTUP_TOOLCHAIN` 盖过 Cua 自己钉的 Rust 版本。日常构建因为一直用缓存，没有碰到。

## 首个公开版之前

脚本会拦住前四条，其余要人记得：

1. **Developer ID Application 证书**：由用户在开发者账号里建，并决定私钥放哪台机器。
2. **公证凭据**：由用户自己运行 `xcrun notarytool store-credentials`，密码不经过脚本和聊天。
3. **bundle id**：写进 `Config/Release.xcconfig`，以后不能改，它决定数据目录和系统授权。要以 `com.aeroric.` 开头，桌面操作的硬拒清单按这个前缀认自己；helper 没收到参数时用的默认数据目录也要跟着改。
4. **版本号**：旧桌面端的标签到 v1.4.9，要比它高。
5. **公开版自己的钥匙串条目。** 现在所有构建共用 `com.aeroric.native` 的 `secrets` 一条，每个宿主在内存里拿着整份、整份写回，两个版本同时开着会丢对方刚存的凭据。
6. **公开版自己的 helper 标识和 socket。** 两边都是 `com.aeroric.computeruse`，证书不同，系统授权会互相顶掉；socket 路径相同，令牌不同，后开的一边连不上。
7. `aeroric://` 链接两边都登记了，配对链接可能打开另一个版本。
8. DMG 放在哪里下载。

## Alternatives considered

**用 Xcode 的 archive 和 exportArchive。** 最强的理由是 Apple 的标准流程，签名和公证都有现成的。没选：宿主和 `cua-driver` 在 xcodebuild 之后才放进包里，外层签名反正要自己做。

**等证书有了再做。** 最强的理由是现在做完也发不出去。没选：此前没有 Release 构建走通的记录，演练当场就碰到两个编译问题和两处带着账号路径的字符串；这些和证书无关，早点修。

**socket 路径由宿主挑好再告诉客户端。** 最强的理由是两种语言不用各算一遍。没选：App 和命令行在宿主启动之前就要知道路径，才能判断有没有宿主在跑。

**长路径直接拒绝。** 最强的理由是最简单。没选：`--data-dir` 给很深的目录现在能用，没必要弄坏。

**同步时带上 dbx 的 git。** 最强的理由是构建机上直接就能查，不用多一个文件。没选：dbx 的历史很大，而日常构建用不到它；检查的是一刻的事实，一个小文件够了。

**演练时 helper 用构建机上的固定证书签。** 最强的理由是装上去也不会顶掉日常版的授权。没选：那样演练的签名就和正式版不是一个做法；这里的办法是不安装、不启动，授权根本不会被碰到。

**留着编译缓存，只清自己的 crate。** 最强的理由是下一次快一半。没选：dbx 和 `core/vendor` 也是本地代码，名单要跟着依赖改，漏一个就又是旧代码；构建机的磁盘也常年剩得不多。

**通用二进制（arm64 加 x86_64）。** 最强的理由是 Intel Mac 也能用。没选：宿主和 `cua-driver` 都要多编一份，构建机和测试只有 Apple 芯片。

**带 Sparkle 自动更新。** 最强的理由是首个版本就带上，以后的用户才更新得到。没选：多一份要签名的嵌套代码，还有一把要长期保管的更新密钥。下载的文件名先按已有更新代码认的格式起。

**把新测试登记进 `checks.json`。** 最强的理由是有地板，不会悄悄变少。没选：跟着 `verify-docs`、`resign-app` 的先例，只在 GitHub 的 Checks 和 `remote.sh verify` 里跑，不占第二处。

## Consequences

- 发布前能反复演练，正式版缺什么由脚本说，不靠记。
- 首个公开版的数据目录是新的、空的；从日常版搬数据要另外做。
- `aeroric-cli` 带 hardened runtime，SQLite 的第三方扩展加载不了，和[本机重签](../bug-fix/2026-12-22-resign-the-copied-app-with-the-apple-certificate.md)之后的日常版一样。
- 升级时如果有宿主还在旧的 `/tmp` 路径上跑，新客户端看不到它；只影响很深的数据目录。
- 一次演练约 10 分钟，编译时临时占 5 GB 左右；第一次还要编 `cua-driver`，再加 4 到 6 分钟。
- 有几样只有正式签名的包才能证明：Gatekeeper 放行、公证通过、钥匙串只问一次、Apple Events 记在谁头上、备忘录导入、终端里的 Agent 用麦克风。

## Verification

- 脚本测试（Linux 和 Mac 都跑过，不需要证书）：`release.test.mjs` 25 条、`notices.test.mjs` 10 条、`bundle.test.mjs` 6 条。包括：每一种不合格的签名、权限、架构、路径各自被拦下；没有 Developer ID 时计划里没有任何退路；输出里没有证书名和团队。
- 演练（2026-12-22，构建机，`remote.sh release --rehearse`）从头到尾走通：Release 构建、四个程序 ad-hoc 加 hardened runtime 签名、逐项校验、`aeroric-cli --version` 能运行、DMG 打开后里面的 App 签名完好。App 约 200 MB，DMG 约 73 MB。
- 反面对照：拿日常的 Debug 包当 `--app` 去演练，被拦下，列出了构建目录的搜索路径、缺用途说明和许可、一万多处构建账号的路径（那个包是改 Info.plist 之前打的）。
- 不带参数在构建机和 MacBook 上各跑一次，都以 3 退出，逐条列出缺什么。
- Debug 和 ReleaseLocal 的全部构建设置和改动前逐行对比，只多了 `AERORIC_APP_BUNDLE_ID` 一行，值是原来的 bundle id。构建机上的 `pnpm native:build` 照常通过，签名和原来一样没有 hardened runtime。
- Rust：`uds` 和 `computer::helper` 的 8 条在构建机上通过，连跑 300 遍没有失败。和整个 crate 的测试一起跑时，“残留的 socket 能重绑”那条失败过一次：别的测试起的子进程短暂继承了监听，读成还活着，已改成等它放手；`aeroric-cli` 的测试和 `aeroric-host` 的 Clippy（1.97）通过。Swift：`SandboxLifecycleTests`、`SupervisorTests` 12 条通过。
- **没有验证**：Developer ID 签名、公证、钉票据、Gatekeeper、`--resume`（没有证书，只有替身测试）；Release 包实际打开后能不能正常用；hardened runtime 下的会话、终端、备忘录导入和桌面操作；macOS 14 上的运行。
