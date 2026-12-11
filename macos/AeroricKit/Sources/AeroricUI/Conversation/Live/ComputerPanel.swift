import AppKit
import AeroricProtocol
import SwiftUI

/// 桌面操作 v1（2026-12-05）：面板向宿主要的东西。`SessionsClient` 实现。
public protocol ComputerActions: Sendable {
    func computerView(taskId: String) async throws -> LiveComputerView
    func computerFrame(taskId: String) async throws -> LiveComputerFrame?
    func computerStop(taskId: String) async throws
    func computerReceiptFrame(taskId: String, receiptId: String, after: Bool) async throws -> Data?
    func computerDeleteFrames(taskId: String) async throws
    func computerPermissions() async throws -> LiveComputerPermissions
    func computerSetOverlay(_ enabled: Bool) async throws
    func computerSettings(projectId: String) async throws -> LiveProjectComputer
    func computerSetEnabled(projectId: String, enabled: Bool) async throws -> LiveProjectComputer
    func computerRevokeGrant(projectId: String, bundleId: String) async throws -> LiveProjectComputer
    /// 2026-12-11: 电脑和浏览器完全权限 (off unless turned on).
    func agentFullAccess() async throws -> Bool
    func setAgentFullAccess(_ enabled: Bool) async throws -> Bool
}

public extension ComputerActions {
    func agentFullAccess() async throws -> Bool { false }
    func setAgentFullAccess(_ enabled: Bool) async throws -> Bool { false }
}

public enum ComputerText {
    public static func action(_ action: String) -> String {
        switch action {
        case "open": "打开"
        case "click": "点击"
        case "type": "输入"
        case "pressKey": "按键"
        case "hotkey": "组合键"
        case "scroll": "滚动"
        case "setValue": "设值"
        case "menu": "菜单"
        case "commit": "对外动作"
        case "foreground": "前台执行"
        default: action
        }
    }

    public static func grant(_ g: LiveProjectComputer.Grant) -> String {
        g.scope == "deny" ? "拒绝" : "总是允许"
    }
}

/// 一个任务的“电脑”面板状态。
@MainActor @Observable
public final class ComputerPanelStore {
    public let taskID: String
    public let projectID: String
    @ObservationIgnored private let actions: ComputerActions
    public private(set) var view = LiveComputerView()
    public private(set) var settings: LiveProjectComputer?
    public private(set) var permissions: LiveComputerPermissions?
    public private(set) var image: NSImage?
    public private(set) var frameSize = CGSize(width: 800, height: 600)
    public var errorText: String?
    @ObservationIgnored private var pump: Task<Void, Never>?

    public init(taskID: String, projectID: String, actions: ComputerActions) {
        self.taskID = taskID
        self.projectID = projectID
        self.actions = actions
    }

    public var workspace: LiveComputerWorkspace? { view.workspace }

    public func load() async {
        settings = try? await actions.computerSettings(projectId: projectID)
        do {
            view = try await actions.computerView(taskId: taskID)
            errorText = nil
        } catch {
            errorText = "读不到桌面操作的状态：\(error.localizedDescription)"
        }
    }

    /// 系统授权要问 helper，单独刷新（面板出现时、点“重新检查”时、每 5 秒一次）。
    public func checkPermissions() async {
        permissions = try? await actions.computerPermissions()
    }

    static let refreshEvery: Duration = .seconds(1)
    /// 窗口截图比浏览器的画面贵（要走 helper 和屏幕录制），两秒一帧够看。
    static let frameEvery: Duration = .seconds(2)
    static let permissionsEvery: Duration = .seconds(5)

    /// 面板可见时：每秒刷新工作区和回执，driver 在跑时每两秒取一帧窗口截图。
    public func start() {
        guard pump == nil else { return }
        pump = Task { [weak self] in
            let clock = ContinuousClock()
            var lastFrame: ContinuousClock.Instant?
            var lastPermissions: ContinuousClock.Instant?
            while !Task.isCancelled {
                guard let self else { return }
                await self.load()
                if lastPermissions.map({ clock.now - $0 >= Self.permissionsEvery }) ?? true {
                    await self.checkPermissions()
                    lastPermissions = clock.now
                }
                if self.workspace?.running == true, self.workspace?.bundleId != nil,
                   lastFrame.map({ clock.now - $0 >= Self.frameEvery }) ?? true {
                    lastFrame = clock.now
                    if let frame = try? await self.actions.computerFrame(taskId: self.taskID),
                       let jpeg = frame.jpeg, let image = NSImage(data: jpeg) {
                        self.image = image
                        if frame.width > 0, frame.height > 0 {
                            self.frameSize = CGSize(width: frame.width, height: frame.height)
                        }
                    }
                }
                try? await Task.sleep(for: Self.refreshEvery)
            }
        }
    }

    public func stop() {
        pump?.cancel()
        pump = nil
    }

    public func stopComputer() async { await run { try await $0.computerStop(taskId: self.taskID) } }
    public func deleteFrames() async { await run { try await $0.computerDeleteFrames(taskId: self.taskID) } }

    public func setEnabled(_ enabled: Bool) async {
        do {
            settings = try await actions.computerSetEnabled(projectId: projectID, enabled: enabled)
        } catch {
            errorText = error.localizedDescription
        }
    }

    public func setOverlay(_ enabled: Bool) async {
        do {
            try await actions.computerSetOverlay(enabled)
            await checkPermissions()
        } catch {
            errorText = error.localizedDescription
        }
    }

    public func revoke(_ grant: LiveProjectComputer.Grant) async {
        do {
            settings = try await actions.computerRevokeGrant(projectId: projectID, bundleId: grant.bundleId)
        } catch {
            errorText = error.localizedDescription
        }
    }

    public func receiptFrame(_ receipt: LiveBrowserReceipt, after: Bool) async -> NSImage? {
        guard let data = try? await actions.computerReceiptFrame(taskId: taskID, receiptId: receipt.id, after: after)
        else { return nil }
        return NSImage(data: data)
    }

    private func run(_ body: (ComputerActions) async throws -> Void) async {
        do {
            try await body(actions)
            await load()
        } catch {
            errorText = error.localizedDescription
        }
    }
}

/// 一个任务的“电脑”面板，自己持有 store（同 `BrowserPanelHost`：`@State` 只取一次初值）。
public struct ComputerPanelHost: View {
    @State private var store: ComputerPanelStore

    public init(taskID: String, projectID: String, actions: ComputerActions) {
        _store = State(initialValue: ComputerPanelStore(taskID: taskID, projectID: projectID, actions: actions))
    }

    public var body: some View {
        ComputerPanel(store: store)
    }
}

/// “电脑”面板：系统授权引导、目标窗口画面、回执、项目设置。只看不操作：用户要动手直接用那个 App。
public struct ComputerPanel: View {
    @Bindable var store: ComputerPanelStore
    @State private var preview: (LiveBrowserReceipt, NSImage)?

    public init(store: ComputerPanelStore) {
        self.store = store
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: AeroricSpace.l) {
                if let settings = store.settings, !settings.enabled {
                    disabled
                } else {
                    if let p = store.permissions, !p.ready || p.problem != nil { permissionGuide(p) }
                    if let workspace = store.workspace, workspace.bundleId != nil {
                        header(workspace)
                        screen
                        controls
                    } else {
                        Text("Agent 操作 App 时，窗口画面会出现在这里。")
                            .font(.system(size: AeroricType.secondary))
                            .foregroundStyle(AeroricColor.textSecondary)
                    }
                }
                if let error = store.errorText {
                    Text(error).font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.danger)
                }
                receipts
                if store.settings?.enabled == true { settingsSection }
            }
            .padding(AeroricSpace.l)
        }
        .task {
            await store.load()
            await store.checkPermissions()
            store.start()
        }
        .onDisappear { store.stop() }
        .sheet(isPresented: Binding(get: { preview != nil }, set: { if !$0 { preview = nil } })) {
            if let (receipt, image) = preview {
                VStack(alignment: .leading, spacing: AeroricSpace.m) {
                    Text("\(ComputerText.action(receipt.action)) · \(receipt.host)").font(.headline)
                    Image(nsImage: image).resizable().aspectRatio(contentMode: .fit).frame(minWidth: 640, minHeight: 400)
                    HStack { Spacer(); Button("关闭") { preview = nil } }
                }
                .padding(AeroricSpace.l)
            }
        }
        .accessibilityIdentifier("computer.panel")
    }

    private var disabled: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            Text("这个项目没有开启操作电脑").font(.system(size: AeroricType.body, weight: .semibold))
            Text("开启后，新会话里的 Agent 能在后台操作 Mac App。新 App 和发送、付款、删除仍要你批准；终端、钥匙串、密码管理器和系统设置不能操作。")
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.textSecondary)
            Button("为这个项目开启操作电脑") { Task { await store.setEnabled(true) } }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .accessibilityIdentifier("computer.enable")
        }
    }

    private func permissionGuide(_ p: LiveComputerPermissions) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            Label("桌面操作还不能用", systemImage: "exclamationmark.triangle")
                .font(.system(size: AeroricType.body, weight: .semibold))
                .foregroundStyle(AeroricColor.warning)
            if let problem = p.problem {
                Text(problem).font(.system(size: AeroricType.secondary)).foregroundStyle(AeroricColor.textSecondary)
            }
            if p.helperInstalled {
                Text("在“系统设置 › 隐私与安全性”里给 “Aeroric Computer Use” 打开下面两项（不是给 Aeroric 本身）。")
                    .font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
                permissionRow("辅助功能", granted: p.accessibility, link: LiveComputerSettingsLink.accessibility)
                permissionRow("屏幕与系统录音", granted: p.screenRecording, link: LiveComputerSettingsLink.screenRecording)
                Button("重新检查") { Task { await store.checkPermissions() } }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                    .accessibilityIdentifier("computer.recheck")
            }
        }
        .padding(AeroricSpace.m)
        .background(AeroricRadius.shape(AeroricRadius.m).fill(AeroricColor.warning.opacity(0.08)))
        .accessibilityIdentifier("computer.permissions")
    }

    private func permissionRow(_ name: String, granted: Bool, link: String) -> some View {
        HStack {
            Image(systemName: granted ? "checkmark.circle.fill" : "circle")
                .foregroundStyle(granted ? AeroricColor.success : AeroricColor.textTertiary)
            Text(name).font(.system(size: AeroricType.secondary))
            Spacer()
            if !granted, let url = URL(string: link) {
                Button("打开系统设置") { NSWorkspace.shared.open(url) }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
            }
        }
    }

    private func header(_ w: LiveComputerWorkspace) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(w.appName ?? w.bundleId ?? "App")
                    .font(.system(size: AeroricType.body, weight: .semibold)).lineLimit(1)
                Spacer()
                Text(w.running ? "Agent 在后台操作" : "已停止")
                    .font(.system(size: AeroricType.caption))
                    .padding(.horizontal, AeroricSpace.m).padding(.vertical, 2)
                    .background(Capsule().fill((w.running ? AeroricColor.accent : AeroricColor.textTertiary).opacity(0.16)))
                    .accessibilityIdentifier("computer.state")
            }
            if let title = w.windowTitle, !title.isEmpty {
                Text(title).font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary).lineLimit(1)
            }
            if let paused = w.pausedText {
                Label(paused, systemImage: "pause.circle")
                    .font(.system(size: AeroricType.secondary)).foregroundStyle(AeroricColor.warning)
                    .accessibilityIdentifier("computer.paused")
            }
            if let reason = w.userRequested {
                Label("Agent 请你处理：\(reason)", systemImage: "hand.raised")
                    .font(.system(size: AeroricType.secondary)).foregroundStyle(AeroricColor.warning)
                    .accessibilityIdentifier("computer.user-requested")
            }
        }
    }

    private var screen: some View {
        ZStack {
            Rectangle().fill(AeroricColor.layer1)
            if let image = store.image {
                Image(nsImage: image).resizable().aspectRatio(contentMode: .fit)
            } else if store.workspace?.running == true {
                ProgressView()
            } else {
                Text("driver 没在运行").font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
            }
        }
        .aspectRatio(store.frameSize.width / max(store.frameSize.height, 1), contentMode: .fit)
        .clipShape(AeroricRadius.shape(AeroricRadius.m))
        .overlay { AeroricRadius.shape(AeroricRadius.m).strokeBorder(AeroricColor.separator2, lineWidth: 1) }
        .help("目标窗口的截图，每两秒一帧；要自己动手直接切到那个 App")
        .accessibilityIdentifier("computer.screen")
    }

    private var controls: some View {
        HStack(spacing: AeroricSpace.m) {
            Spacer()
            Button("停止") { Task { await store.stopComputer() } }
                .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                .help("停掉这个任务的 driver，在等批准的动作作废")
                .accessibilityIdentifier("computer.stop")
        }
    }

    @ViewBuilder private var receipts: some View {
        if !store.view.receipts.isEmpty {
            VStack(alignment: .leading, spacing: AeroricSpace.s) {
                HStack {
                    Text("回执").font(.system(size: AeroricType.secondary, weight: .semibold))
                    Spacer()
                    Button("删除关键帧") { Task { await store.deleteFrames() } }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                        .help("删掉这个任务留下的截图；回执本身保留")
                }
                ForEach(store.view.receipts.prefix(30)) { r in
                    receiptRow(r)
                }
            }
        }
    }

    private func receiptRow(_ r: LiveBrowserReceipt) -> some View {
        HStack(alignment: .top, spacing: AeroricSpace.m) {
            Text(BrowserText.layer(r.layer))
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(r.layer == "confirmed" ? AeroricColor.success
                                 : r.layer == "refused" ? AeroricColor.textTertiary : AeroricColor.warning)
                .frame(width: 56, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                Text([BrowserText.commitClass(r.commitClass) ?? ComputerText.action(r.action), r.host, r.target]
                        .compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "))
                    .font(.system(size: AeroricType.caption)).lineLimit(1)
                Text(r.redacted ? "\(r.basis)（输入内容不记录）" : r.basis)
                    .font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary).lineLimit(2)
            }
            Spacer()
            if r.frameBefore || r.frameAfter {
                Button {
                    Task {
                        if let image = await store.receiptFrame(r, after: r.frameAfter) { preview = (r, image) }
                    }
                } label: { Image(systemName: "photo") }
                .buttonStyle(.borderless)
                .help("看这一步的截图")
            }
        }
    }

    @ViewBuilder private var settingsSection: some View {
        if let settings = store.settings {
            VStack(alignment: .leading, spacing: AeroricSpace.s) {
                Text("这个项目的操作电脑设置").font(.system(size: AeroricType.secondary, weight: .semibold))
                ForEach(settings.grants) { g in
                    HStack {
                        Text(g.displayName).font(.system(size: AeroricType.caption))
                        Text(g.bundleId).font(AeroricType.mono(AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
                        Text(ComputerText.grant(g)).font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textSecondary)
                        Spacer()
                        Button("撤销") { Task { await store.revoke(g) } }.buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                    }
                }
                Toggle("Agent 动作时在 App 窗口上显示光标", isOn: Binding(
                    get: { store.permissions?.overlay ?? true },
                    set: { on in Task { await store.setOverlay(on) } }))
                    .font(.system(size: AeroricType.caption))
                    .help("全机一个开关，下次启动 driver 时生效")
                    .accessibilityIdentifier("computer.overlay")
                Button("关闭这个项目的操作电脑") { Task { await store.setEnabled(false) } }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
            }
        }
    }
}
