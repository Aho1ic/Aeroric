# 签名与分发

分发决策见 [Apple-only 分发](../../.agents/notes/implemented/process/2026-10-12-apple-only-distribution.md)。

| 端 | 渠道 | 签名 |
|---|---|---|
| macOS | 官网下载 | Developer ID + Hardened Runtime + 公证 |
| iOS/iPadOS | App Store | 商店签名 |
| 开发/审阅构建 | 本机 | `scripts/native/sign-local.sh` 本地签名，`scripts/native/verify-bundle.sh` 校验 bundle |

- 开发/测试签名、Developer ID、商店签名彼此分离；发布永不回退到 ad-hoc。
- 钥匙串按签名认 `aeroric-cli`：Apple 签发的证书（开发证书、Developer ID）认团队，“始终允许”跨构建有效；自签和 ad-hoc 认单次构建，每个新包都会再问一次。
- `scripts/native/remote.sh build` 拷回包后，由 `scripts/native/resign-app.sh` 用本机唯一的 Apple Development 证书重签 `aeroric-cli` 和外层 App，`Contents/Helpers` 保留构建机的签名。证书不止一张时用 `AERORIC_RESIGN_IDENTITY` 指定（名字或 SHA-1），`-` 表示不重签；没有证书时保留原签名。
- `native:build` 本身的签名身份：`AERORIC_SIGN_IDENTITY` 指定的证书，其次是构建机的 “Aeroric Local Signing”，再次是 ad-hoc。
- macOS App 包内含宿主：`Contents/MacOS/aeroric-cli`（`cargo build --locked -p aeroric-cli` 产物）。
- commit、push、tag、商店提交与发布都需要用户明确授权。
- iOS 上架还缺生产 `aps-environment` 与真实 APNs AuthKey。

## macOS 发布

`pnpm native:release`（`scripts/native/release.mjs`）从源码做到签名、公证好的 DMG。它不打标签、不推送、不上传。取舍见 [macOS 官网版发布](../../.agents/notes/implemented/process/2026-12-22-macos-website-release.md)。

```bash
pnpm native:release --preflight                  # 列出正式发布还缺什么，什么都不构建
pnpm native:release --rehearse                   # 演练：同样的构建和校验，ad-hoc 签名，不公证
pnpm native:release --plan [--rehearse]          # 把每一步打印成 JSON，不执行
pnpm native:release                              # 正式发布
scripts/native/remote.sh release --rehearse      # 在构建机上跑
```

- 产物在 `.artifacts/native/dist/<版本>-<构建号>/`：`Aeroric_<版本>_aarch64.dmg`、`SHA256SUMS.txt`、`manifest.json`、`symbols/`、每一步的日志、`unsigned/`（没签名的 App，`--app` 可以直接拿它来签）。演练的目录和 DMG 名带 `-rehearsal`。
- 演练包不能分发，也不要打开：它和日常版共用 bundle id、数据目录、钥匙串条目和 helper。演练里真正执行的只有 `aeroric-cli --version`。
- 每次从头编译，编完删掉编译目录（每用户缓存目录下的 `aeroric-release/`，约 5 GB）。留着的只有钉死版本的源码和产物：Swift 包在旁边的 `aeroric-release-packages/`，每次和 `macos/AeroricKit/Package.resolved` 核对；`cua-driver` 按提交缓存在 `~/aeroric-build/tools/`。
- `--resume`：公证等太久或断线后接着做，不重新构建。
- `--app <Aeroric.app>`：跳过构建，签一个没签名的包；构建和签名可以在两台 Mac 上做。包旁边的 `build.json` 记着它从哪个提交打的，正式发布时提交对不上、打的时候有没提交的改动，都拒绝，所以要连 `unsigned/` 整个文件夹一起拷。
- 构建机上的 `../dbx` 没有 git。`remote.sh release` 先在本机把提交、构建号、标签和 dbx 的版本写成一个小文件带过去；手工跑用 `--write-facts <文件>` 和 `--facts <文件>`。本机设的 `AERORIC_RELEASE_*`、`AERORIC_NOTARY_*` 也带过去，它们指的证书和凭据要在构建机上。

### 正式发布的条件

有一条不满足就拒绝，一次列全，退出码 3：

| 条件 | 来源 |
|---|---|
| `main` 分支、没有未提交的改动（`.artifacts/` 不算）、完整历史；`../dbx` 在钉死的提交上，只多安全补丁 | git |
| 版本号高于所有 `v*` 标签 | `macos/project.yml` 的 `MARKETING_VERSION` |
| bundle id 不以 `.dev` 结尾 | `macos/Config/Release.xcconfig` 的 `AERORIC_APP_BUNDLE_ID` |
| 有效的 Developer ID Application 证书 | 钥匙串；有几张时用 `AERORIC_RELEASE_IDENTITY` 指定 |
| 能用的公证凭据 | `xcrun notarytool store-credentials` 存的名字，写进 `AERORIC_NOTARY_PROFILE` |

可选：`AERORIC_RELEASE_KEYCHAIN`、`AERORIC_NOTARY_KEYCHAIN`（专用钥匙串文件）、`AERORIC_RELEASE_TEAM_ID`（核对团队）。密码和密钥不经过脚本，证书名和团队不打印。

### 包里的程序和权限

由内到外签名，全部带 Hardened Runtime。清单在 `scripts/native/bundle.mjs`，包里多一个或少一个程序都会停下。

| 程序 | 签名标识 | 权限 |
|---|---|---|
| `cua-driver` | `com.aeroric.computeruse.driver` | 无 |
| `Aeroric Computer Use.app` | `com.aeroric.computeruse` | 无 |
| `aeroric-cli` | `com.aeroric.cli` | 无 |
| `Aeroric.app` | Release 的 bundle id | Apple Events（`macos/AeroricApp/AeroricNative.entitlements`） |

这张权限表是起步的一份，还没有在 Developer ID 签名的包上验证过；要加权限，同时在笔记里写明理由。

签名后逐个程序核对：标识、Hardened Runtime、权限和上表完全一致、只有 arm64、最低系统不高于 14.0、只链接系统库、没有指向构建目录的搜索路径、整个包里没有构建账号的路径。正式包另外要求 Developer ID、同一个团队、安全时间戳。

### 第三方许可

`scripts/native/notices.mjs` 收集编进包里的 Rust crate、Swift 包、cua-driver 和它的依赖、字体、内置技能的许可文本，写到 `Contents/Resources/THIRD-PARTY-NOTICES.txt`。没写许可证的、许可证不在允许清单里的（GPL 一类）、找不到文本的，都会让构建停下。Aeroric 自己的 crate 不算第三方。

### 测试

```bash
node --test scripts/native/{bundle,notices,release}.test.mjs   # 不需要 Mac 和证书
```
