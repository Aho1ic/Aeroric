# Agent Note: 宿主的推送登记写进 push-bindings.json，重启后不再忘掉手机

Status: implemented

## Problem

2026-12-21 打完新包、重启 Aeroric 后，宿主的 `remote.pushStatus` 里登记的设备从 1 台变成 0 台。发送端那边的 `bindings.json` 还留着这台手机的推送令牌。

`PushBindings` 的注释写着“落盘 `push-bindings.json`(0600),与 `remote-devices.json` 并列”，实际代码从 AP6 起就只有内存：
- `aeroric-cli serve` 启动时用 `PushBindings::new()` 新建一份空表交给推送派发器；
- 登记（`push.register` / `remote.pushRegister`）、撤销、发送端报失效，都只改内存；
- 数据目录里从来没有 `push-bindings.json`。

后果：Mac 或 Aeroric 每重启一次，在用户打开手机上的配套 App 之前，宿主都不知道该推给谁，所有推送都记成“没有设备”跳过（`skippedNoDevices`）。
- 配套 App 只在前台、连上 Mac 时才重新登记，进后台就断开连接；
- 推送本来就是为了在用户没看手机时提醒他，所以重启后这段时间正是最需要推送的时候。

## Decision

`PushBindings` 记住自己的文件路径，改了就写盘，启动时读回。

- **读：** `PushBindings::load_from(data_dir)` 读 `<data_dir>/push-bindings.json`（`bindings_path`）。
  - 文件不存在就是空表；
  - 读不出或解析不了也从空表开始，并在 stderr 写一行原因，不让宿主起不来：坏掉的登记表最多让手机重新登记一次。
- **写：** `register`、`unregister`、`mark_invalidated`、`clear` 改了表之后，在同一把锁里用 `settings::atomic_write_private` 原子写整张表（0600）。
  - 写失败只在 stderr 记一行，内存里的登记照常生效：这一轮运行里推送不受影响，只是下次重启会丢。
  - 文件内容就是 `PushBinding` 的列表：设备 id、平台、登记时间、是否被判失效。和原来一样不含 APNs 令牌，令牌只在发送端。
- **`PushBindings::new()` 仍然只在内存**，给测试和没有数据目录的场合用。
- `aeroric-cli serve` 装配推送派发器时改用 `load_from(data_dir)`。

`RemoteState::push_bindings` 这份表没有改：宿主的推送路径用的是派发器自己的那份（`dispatcher.bindings()`），`RemoteState` 里的这份目前没有生产代码读写。`remote_headless` 里说“两者落在同一份 `RemoteState::push_bindings`”的注释与实际不符，这次一并改正。

## Alternatives considered

- **宿主启动时去发送端拉一遍登记过的设备：** 最强的理由是发送端本来就有完整的 `bindings.json`，宿主不用再存一份。没选：
  - 发送端是可选的、可能还没启动（这台 Mac 上就是手动启动的）；
  - 宿主要能解释“这台设备为什么收不到推送”（失效标记），这份状态本来就在宿主；
  - 而且要给发送端加一个按用户列设备的接口。
- **只在宿主正常退出时写一次：** 写得少。没选：崩溃或强杀就丢；登记很少变，每次变都写的代价可以忽略。
- **手机在后台也定期重新登记：** 要靠后台刷新，系统不保证什么时候跑，而且宿主重启后的那段时间仍然推不出去。

## Consequences

- 宿主重启后，登记过的手机马上又能收到推送，不用先打开配套 App。
- 数据目录多一个 `push-bindings.json`（0600），和 `remote-devices.json` 并列；备份和迁移按数据目录整体处理。
- 撤销设备（`remote.revokeDevice` → `device_revoked`）照旧会删掉它的登记，现在会同时写盘。
- 每次登记变化写一次小文件，频率很低。

## Verification

- `remote::push::tests::bindings_are_kept_on_disk_across_a_restart`：登记两台、标一台失效、撤销一台后，从同一个目录重新读出来的表和内存里的一致；文件权限是 0600。
- `remote::push::tests::an_unreadable_bindings_file_starts_empty_and_is_rewritten`：文件内容坏掉时从空表开始，下一次登记把它重写成正确的内容。
- 原有的 `bindings_track_registration_invalidation_and_revocation` 用 `new()`，行为不变。
- Mac mini 全量验证（2026-12-21）全部通过：Rust 4224 过 0 失败（含宿主 `ap6_push_plane` 的 6 个），fmt、contracts、Swift、打包、笔记和文档校验都过。
- 实机（2026-12-22，`5c45a2e8` 的包）：
  - 手机连上后，`push-bindings.json` 里有这 1 台，权限 0600；
  - 重启 Aeroric 后，手机还没重连，`remote.pushStatus` 仍是这 1 台，`registeredAtMs` 不变；
  - 这时发 `remote.pushTest`，APNs 收下 1 条，没有记成“没有设备”，手机收到了。
