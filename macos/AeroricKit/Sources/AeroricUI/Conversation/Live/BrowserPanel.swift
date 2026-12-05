import AppKit
import AeroricProtocol
import SwiftUI

/// 浏览器操作 v1（2026-12-04）：面板向宿主要的东西。`SessionsClient` 实现。
public protocol BrowserActions: Sendable {
    func browserView(taskId: String) async throws -> LiveBrowserView
    func browserFrame(taskId: String, afterSeq: UInt64) async throws -> LiveBrowserFrame?
    func browserTakeOver(taskId: String) async throws
    func browserHandBack(taskId: String) async throws
    func browserStop(taskId: String) async throws
    func browserInput(taskId: String, generation: UInt64, event: LiveBrowserInput) async throws
    func browserReceiptFrame(taskId: String, receiptId: String, after: Bool) async throws -> Data?
    func browserDeleteFrames(taskId: String) async throws
    func browserSettings(projectId: String) async throws -> LiveProjectBrowser
    func browserSetSettings(projectId: String, enabled: Bool?, blockedHosts: [String]?) async throws -> LiveProjectBrowser
    func browserRevokeGrant(projectId: String, host: String, kind: String) async throws
}

public enum BrowserText {
    public static func layer(_ layer: String) -> String {
        switch layer {
        case "confirmed": "已确认"
        case "unknown": "状态不明"
        case "refused": "没有执行"
        default: "已发出"
        }
    }

    public static func action(_ action: String) -> String {
        switch action {
        case "open": "打开"
        case "click": "点击"
        case "type": "输入"
        case "select": "选择"
        case "scroll": "滚动"
        case "press": "按键"
        case "commit": "对外动作"
        case "takeOver": "你接管"
        case "handBack": "交还 Agent"
        default: action
        }
    }

    public static func commitClass(_ c: String?) -> String? {
        switch c {
        case "submit": "提交"
        case "send": "发送"
        case "pay": "付款"
        case "delete": "删除"
        case "settings": "改设置"
        case "login": "登录"
        default: nil
        }
    }

    public static func grant(_ g: LiveProjectBrowser.Grant) -> String {
        let kind = switch g.kind {
        case "download": "下载"
        case "upload": "上传"
        case "script": "执行脚本"
        default: "访问"
        }
        return "\(g.scope == "deny" ? "拒绝" : "总是允许")\(kind)"
    }

    /// 面板里的一点 → 页面 CSS 像素（画面按比例缩放、居中）。
    public static func pagePoint(_ point: CGPoint, in size: CGSize, frame: CGSize) -> CGPoint? {
        guard size.width > 0, size.height > 0, frame.width > 0, frame.height > 0 else { return nil }
        let scale = min(size.width / frame.width, size.height / frame.height)
        let shown = CGSize(width: frame.width * scale, height: frame.height * scale)
        let origin = CGPoint(x: (size.width - shown.width) / 2, y: (size.height - shown.height) / 2)
        let x = (point.x - origin.x) / scale
        let y = (point.y - origin.y) / scale
        guard x >= 0, y >= 0, x <= frame.width, y <= frame.height else { return nil }
        return CGPoint(x: x, y: y)
    }
}

/// 一个任务的浏览器面板状态。
@MainActor @Observable
public final class BrowserPanelStore {
    public let taskID: String
    public let projectID: String
    @ObservationIgnored private let actions: BrowserActions
    public private(set) var view = LiveBrowserView()
    public private(set) var settings: LiveProjectBrowser?
    public private(set) var image: NSImage?
    public private(set) var frameSize = CGSize(width: 1280, height: 800)
    public var errorText: String?
    @ObservationIgnored private var seq: UInt64 = 0
    @ObservationIgnored private var pump: Task<Void, Never>?

    public init(taskID: String, projectID: String, actions: BrowserActions) {
        self.taskID = taskID
        self.projectID = projectID
        self.actions = actions
    }

    public var workspace: LiveBrowserWorkspace? { view.workspace }

    public func load() async {
        settings = try? await actions.browserSettings(projectId: projectID)
        do {
            view = try await actions.browserView(taskId: taskID)
            errorText = nil
        } catch {
            errorText = "读不到浏览器状态：\(error.localizedDescription)"
        }
    }

    /// 刷新工作区（标题、地址、控制者、回执）的间隔。
    static let refreshEvery: Duration = .seconds(1)

    /// 面板可见时拉画面（宿主那边没有新帧时最多等 1 秒），每秒刷新一次工作区。
    /// 目检 1205a：原来按“每 8 轮”刷新，浏览器没开时一轮就睡 1 秒，Agent 打开浏览器后面板要等最多 8 秒；
    /// 画面静止时标题和地址也跟着滞后。改成按时间算。
    public func start() {
        guard pump == nil else { return }
        pump = Task { [weak self] in
            let clock = ContinuousClock()
            var lastLoad: ContinuousClock.Instant?
            while !Task.isCancelled {
                guard let self else { return }
                if lastLoad.map({ clock.now - $0 >= Self.refreshEvery }) ?? true {
                    await self.load()
                    lastLoad = clock.now
                }
                guard self.workspace?.running == true else {
                    try? await Task.sleep(for: Self.refreshEvery)
                    continue
                }
                if let frame = try? await self.actions.browserFrame(taskId: self.taskID, afterSeq: self.seq) {
                    if let jpeg = frame.jpeg, let image = NSImage(data: jpeg) {
                        self.image = image
                        self.frameSize = CGSize(width: frame.width, height: frame.height)
                    }
                    self.seq = frame.seq
                } else {
                    try? await Task.sleep(for: .milliseconds(500))
                }
                // 最多 10 帧每秒。
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    public func stop() {
        pump?.cancel()
        pump = nil
    }

    public func takeOver() async { await run { try await $0.browserTakeOver(taskId: self.taskID) } }
    public func handBack() async { await run { try await $0.browserHandBack(taskId: self.taskID) } }
    public func stopBrowser() async { await run { try await $0.browserStop(taskId: self.taskID) } }
    public func deleteFrames() async { await run { try await $0.browserDeleteFrames(taskId: self.taskID) } }

    public func setEnabled(_ enabled: Bool) async {
        do {
            settings = try await actions.browserSetSettings(projectId: projectID, enabled: enabled, blockedHosts: nil)
        } catch {
            errorText = error.localizedDescription
        }
    }

    public func setBlocked(_ text: String) async {
        let hosts = text.split(whereSeparator: { $0 == "," || $0 == "，" || $0 == "\n" || $0 == " " })
            .map(String.init).filter { !$0.isEmpty }
        do {
            settings = try await actions.browserSetSettings(projectId: projectID, enabled: nil, blockedHosts: hosts)
        } catch {
            errorText = error.localizedDescription
        }
    }

    public func revoke(_ grant: LiveProjectBrowser.Grant) async {
        await run { try await $0.browserRevokeGrant(projectId: self.projectID, host: grant.host, kind: grant.kind) }
    }

    public func send(_ event: LiveBrowserInput) {
        guard let workspace, workspace.userControls else { return }
        let generation = workspace.generation
        Task {
            do {
                try await actions.browserInput(taskId: taskID, generation: generation, event: event)
            } catch {
                errorText = error.localizedDescription
            }
        }
    }

    public func receiptFrame(_ receipt: LiveBrowserReceipt, after: Bool) async -> NSImage? {
        guard let data = try? await actions.browserReceiptFrame(taskId: taskID, receiptId: receipt.id, after: after)
        else { return nil }
        return NSImage(data: data)
    }

    private func run(_ body: (BrowserActions) async throws -> Void) async {
        do {
            try await body(actions)
            await load()
        } catch {
            errorText = error.localizedDescription
        }
    }
}

/// 一个任务的浏览器面板，自己持有 store。调用方用 `.id(taskID)` 区分任务。
///
/// 目检 1205a：原来在父视图的 `body` 里现建 store，父视图每次重算都可能换一个新对象，
/// 结果 `.task` 里开始轮询的和屏幕上显示的不是同一个，面板一直停在“还没有打开浏览器”，
/// 切一次标签才好。`@State` 只在视图第一次出现时取初值，之后都是同一个对象。
public struct BrowserPanelHost: View {
    @State private var store: BrowserPanelStore

    public init(taskID: String, projectID: String, actions: BrowserActions) {
        _store = State(initialValue: BrowserPanelStore(taskID: taskID, projectID: projectID, actions: actions))
    }

    public var body: some View {
        BrowserPanel(store: store)
    }
}

/// 浏览器面板：画面、控制者、接管、回执、项目设置。
public struct BrowserPanel: View {
    @Bindable var store: BrowserPanelStore
    @State private var blockedDraft = ""
    @State private var preview: (LiveBrowserReceipt, NSImage)?

    public init(store: BrowserPanelStore) {
        self.store = store
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: AeroricSpace.l) {
                if let settings = store.settings, !settings.enabled {
                    disabled
                } else if let workspace = store.workspace, workspace.running {
                    header(workspace)
                    screen(workspace)
                    controls(workspace)
                } else {
                    Text("Agent 还没有打开浏览器。它用 browser_open 打开网页后，画面会出现在这里。")
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(AeroricColor.textSecondary)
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
            blockedDraft = store.settings?.blockedHosts.joined(separator: ", ") ?? ""
            store.start()
        }
        .onDisappear { store.stop() }
        .sheet(isPresented: Binding(get: { preview != nil }, set: { if !$0 { preview = nil } })) {
            if let (receipt, image) = preview {
                VStack(alignment: .leading, spacing: AeroricSpace.m) {
                    Text("\(BrowserText.action(receipt.action)) · \(receipt.host)").font(.headline)
                    Image(nsImage: image).resizable().aspectRatio(contentMode: .fit).frame(minWidth: 640, minHeight: 400)
                    HStack { Spacer(); Button("关闭") { preview = nil } }
                }
                .padding(AeroricSpace.l)
            }
        }
        .accessibilityIdentifier("browser.panel")
    }

    private var disabled: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            Text("这个项目没有开启浏览器操作").font(.system(size: AeroricType.body, weight: .semibold))
            Text("开启后，这个项目的新会话会多出浏览器工具：Agent 用 Aeroric 自己的无头浏览器查网页、填表，画面显示在这里，不会动你的鼠标和前台窗口。第一次访问一个站点要你授权；提交、发送、付款、登录每次都要你批准。")
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.textSecondary)
            Button("为这个项目开启浏览器操作") { Task { await store.setEnabled(true) } }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .accessibilityIdentifier("browser.enable")
        }
    }

    private func header(_ w: LiveBrowserWorkspace) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(w.title.isEmpty ? "浏览器" : w.title)
                    .font(.system(size: AeroricType.body, weight: .semibold)).lineLimit(1)
                Spacer()
                Text(w.userControls ? "你在操作" : "Agent 在操作")
                    .font(.system(size: AeroricType.caption))
                    .padding(.horizontal, AeroricSpace.m).padding(.vertical, 2)
                    .background(Capsule().fill((w.userControls ? AeroricColor.warning : AeroricColor.accent).opacity(0.16)))
                    .accessibilityIdentifier("browser.controller")
            }
            Text(w.url).font(AeroricType.mono(AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
                .lineLimit(1).textSelection(.enabled)
            if let reason = w.userRequested, !w.userControls {
                Label("Agent 请你接管：\(reason)", systemImage: "hand.raised")
                    .font(.system(size: AeroricType.secondary)).foregroundStyle(AeroricColor.warning)
                    .accessibilityIdentifier("browser.user-requested")
            }
        }
    }

    private func screen(_ w: LiveBrowserWorkspace) -> some View {
        ZStack {
            Rectangle().fill(AeroricColor.layer1)
            if let image = store.image {
                Image(nsImage: image).resizable().aspectRatio(contentMode: .fit)
            } else {
                ProgressView()
            }
            if w.userControls {
                BrowserInputCatcher(frameSize: store.frameSize) { store.send($0) }
            }
        }
        .aspectRatio(store.frameSize.width / max(store.frameSize.height, 1), contentMode: .fit)
        .clipShape(AeroricRadius.shape(AeroricRadius.m))
        .overlay {
            AeroricRadius.shape(AeroricRadius.m)
                .strokeBorder(w.userControls ? AeroricColor.warning : AeroricColor.separator2, lineWidth: w.userControls ? 2 : 1)
        }
        .accessibilityIdentifier("browser.screen")
    }

    private func controls(_ w: LiveBrowserWorkspace) -> some View {
        HStack(spacing: AeroricSpace.m) {
            if w.userControls {
                Button("还给 Agent") { Task { await store.handBack() } }
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                    .accessibilityIdentifier("browser.hand-back")
            } else {
                Button("我来操作") { Task { await store.takeOver() } }
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                    .help("接过浏览器：Agent 在途的动作作废，等你交还")
                    .accessibilityIdentifier("browser.take-over")
            }
            Spacer()
            Button("停止") { Task { await store.stopBrowser() } }
                .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                .help("关掉这个任务的浏览器，在等批准的动作作废")
                .accessibilityIdentifier("browser.stop")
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
                Text([BrowserText.commitClass(r.commitClass) ?? BrowserText.action(r.action), r.host, r.target]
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
                Text("这个项目的浏览器设置").font(.system(size: AeroricType.secondary, weight: .semibold))
                ForEach(settings.grants) { g in
                    HStack {
                        Text(g.host).font(AeroricType.mono(AeroricType.caption))
                        Text(BrowserText.grant(g)).font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textSecondary)
                        Spacer()
                        Button("撤销") { Task { await store.revoke(g) } }.buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                    }
                }
                Text("阻止的站点（逗号分隔，含子域名）").font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
                TextField("bank.example.com, mail.example.com", text: $blockedDraft)
                    .textFieldStyle(.capsule)
                    .onSubmit { Task { await store.setBlocked(blockedDraft) } }
                    .accessibilityIdentifier("browser.blocked")
                Button("关闭这个项目的浏览器操作") { Task { await store.setEnabled(false) } }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
            }
        }
    }
}

/// 用户接管时接住面板里的鼠标、滚轮和键盘（含输入法上屏），转成页面坐标的输入。
struct BrowserInputCatcher: NSViewRepresentable {
    let frameSize: CGSize
    let send: (LiveBrowserInput) -> Void

    func makeNSView(context: Context) -> CatcherView {
        let view = CatcherView()
        view.frameSize = frameSize
        view.send = send
        DispatchQueue.main.async { view.window?.makeFirstResponder(view) }
        return view
    }

    func updateNSView(_ view: CatcherView, context: Context) {
        view.frameSize = frameSize
        view.send = send
    }

    final class CatcherView: NSView, @preconcurrency NSTextInputClient {
        var frameSize = CGSize(width: 1280, height: 800)
        var send: (LiveBrowserInput) -> Void = { _ in }
        private var marked = NSAttributedString()

        override var acceptsFirstResponder: Bool { true }
        override var isFlipped: Bool { true }

        private func page(_ event: NSEvent) -> CGPoint? {
            BrowserText.pagePoint(convert(event.locationInWindow, from: nil), in: bounds.size, frame: frameSize)
        }

        override func mouseDown(with event: NSEvent) {
            window?.makeFirstResponder(self)
            guard let p = page(event) else { return }
            send(.mouse(phase: "mousePressed", x: p.x, y: p.y, clickCount: event.clickCount))
        }

        override func mouseUp(with event: NSEvent) {
            guard let p = page(event) else { return }
            send(.mouse(phase: "mouseReleased", x: p.x, y: p.y, clickCount: event.clickCount))
        }

        override func mouseDragged(with event: NSEvent) {
            guard let p = page(event) else { return }
            send(.mouse(phase: "mouseMoved", x: p.x, y: p.y, clickCount: 0))
        }

        override func scrollWheel(with event: NSEvent) {
            guard let p = page(event) else { return }
            send(.wheel(x: p.x, y: p.y, dx: -event.scrollingDeltaX, dy: -event.scrollingDeltaY))
        }

        override func keyDown(with event: NSEvent) {
            if event.modifierFlags.contains(.command) {
                super.keyDown(with: event)
                return
            }
            interpretKeyEvents([event])
        }

        private func key(_ key: String, _ code: Int, text: String? = nil) {
            send(.key(phase: "keyDown", key: key, code: key, text: text, keyCode: code))
            send(.key(phase: "keyUp", key: key, code: key, text: nil, keyCode: code))
        }

        override func doCommand(by selector: Selector) {
            switch selector {
            case #selector(insertNewline(_:)): key("Enter", 13, text: "\r")
            case #selector(deleteBackward(_:)): key("Backspace", 8)
            case #selector(deleteForward(_:)): key("Delete", 46)
            case #selector(insertTab(_:)): key("Tab", 9)
            case #selector(cancelOperation(_:)): key("Escape", 27)
            case #selector(moveUp(_:)): key("ArrowUp", 38)
            case #selector(moveDown(_:)): key("ArrowDown", 40)
            case #selector(moveLeft(_:)): key("ArrowLeft", 37)
            case #selector(moveRight(_:)): key("ArrowRight", 39)
            default: break
            }
        }

        // NSTextInputClient：上屏的文字（含输入法）整段送进页面；组字中的不送。
        func insertText(_ string: Any, replacementRange: NSRange) {
            let text = (string as? NSAttributedString)?.string ?? (string as? String) ?? ""
            marked = NSAttributedString()
            if !text.isEmpty { send(.insertText(text)) }
        }
        func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
            marked = (string as? NSAttributedString) ?? NSAttributedString(string: (string as? String) ?? "")
        }
        func unmarkText() { marked = NSAttributedString() }
        func selectedRange() -> NSRange { NSRange(location: 0, length: 0) }
        func markedRange() -> NSRange { marked.length > 0 ? NSRange(location: 0, length: marked.length) : NSRange(location: NSNotFound, length: 0) }
        func hasMarkedText() -> Bool { marked.length > 0 }
        func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? { nil }
        func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
        func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
            window?.convertToScreen(convert(NSRect(x: bounds.midX, y: bounds.midY, width: 1, height: 20), to: nil)) ?? .zero
        }
        func characterIndex(for point: NSPoint) -> Int { 0 }
    }
}
