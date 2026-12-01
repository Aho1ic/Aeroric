# Agent Note: Aeroric 原生应用命名与分层图标

Status: implemented

## Problem

日常原生构建使用 Preview 名称，Dock 和 Finder 缺少已定稿的 Aeroric 图标。需要让本机构建、开发启动和远端构建交付同一个 `Aeroric.app`，并维持原生应用的开发身份。

## Decision

- `pnpm native:build` 交付 `.artifacts/native/AeroricDerivedData/Build/Products/Debug/Aeroric.app`。独立的 DerivedData 让构建与运行中的 Preview 产物各用自己的目录。
- Xcode 的目标和 scheme 名称沿用 `AeroricNative`。`build.mjs` 按调用入口选择产品名称，直接调用的默认值匹配暂停中的 UI runner。两个产物共用 `AeroricNative` 可执行文件名和 `com.aeroric.native.dev` bundle ID。签名脚本从 bundle 的 Info.plist 读取主可执行文件名。
- `AppIcon.icon` 用三个图层表达蓝色、绿色和无色玻璃，Default 使用暖浅色底，Dark 使用深海军蓝底。系统从同一轮廓渲染 Clear 和 Tinted 外观，Xcode 为 macOS 14 起的旧版系统生成兼容图标。

## Alternatives considered

**统一修改 Xcode target 和可执行文件名。** 从构建到进程的品牌命名会完全一致。保留内部名称可以继续匹配原有的 Xcode scheme 与暂停中的 UI runner 进程契约。

**使用单张渲染图。** 静态图能直接复现某一种外观。分层源让玻璃带透出底色，并让系统为各类外观绘制相同的三条色带。

## Consequences

- 产品包与 Preview 各有自己的 Swift 构建目录，第一次构建产品包时要从头填满这个目录。
- 开发启动照旧用隔离的数据目录。
- 日常使用的 `Aeroric.app` 和原来的 Preview 包用同一个 bundle ID，数据目录、项目、会话和钥匙串里的凭据库都沿用。
- 每次重新构建，ad-hoc 签名都会变，第一次启动时钥匙串可能再问一次。

## Verification

- 2026-12-01：`pnpm native:build` 成功；Rust 宿主、SwiftUI 应用、`AppIcon.icon` 资源编译和本地签名均完成。编译器仍提示既有 Swift 并发与未使用值警告。
- 产物包含 `AppIcon.icns` 与 `Assets.car`，Info.plist 的显示名为 `Aeroric`、图标名为 `AppIcon`、最低系统为 macOS 14.0。`codesign --verify --deep --strict` 退出码为 0。
- Apple Icon Composer 随附的 `Contents/Executables/ictool --export-image` 已导出并目检 Default、Dark、ClearLight、ClearDark、TintedLight、TintedDark 六种外观。源文件用 `appearance: tinted` 表达编辑器的 Mono 外观。
- 测试按约定跳过；实际 Dock 观感及 macOS 14 运行留待人工确认。
- 2026-12-01 13:32 切换运行：
  - 退出 Preview 进程，用 `open -g` 启动 `Aeroric.app`；
  - LaunchServices 里 16 个旧 `AeroricNative.app` 登记已撤销，只撤登记，文件没删；
  - 第一次启动时凭据库那次读取被取消，没有写回凭据库，只从旧的逐项钥匙串里读到两项；
  - 用户允许钥匙串访问后重启，凭据库读取正常。
