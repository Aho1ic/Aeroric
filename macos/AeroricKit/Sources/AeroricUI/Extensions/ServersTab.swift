import AeroricProtocol
import SwiftUI

/// 扩展 → MCP 服务器: every server of every pack, one capsule each — what it is
/// for, whether it answers and which Agents get it. The rest is in the panel.
struct ServersTab: View {
    let book: PackBook
    var projects: [PackProject] = []
    @Binding var sheet: ServerSheet?
    /// 插件, where a pack's own servers are managed.
    let openPlugins: () -> Void
    /// Opens the sheet that reads a source.
    var bringIn: (ServerBringIn.Kind) -> Void = { _ in }
    @State var picked: ServerRef?
    @State private var confirming: LivePack?
    @State private var removing: LivePack?

    struct Entry: Identifiable {
        let view: LivePackView
        let server: LivePackServer
        var id: ServerRef { ServerRef(pack: view.id, server: server.name) }
        var off: Bool { !view.pack.enabled || !server.enabled }
    }

    /// The user's own first, then those packs bring.
    static func entries(_ overview: LivePackOverview) -> [Entry] {
        let single = overview.packs.filter(\.pack.isSingleServer)
        let packed = overview.packs.filter { !$0.pack.isSingleServer }
        return (single + packed).flatMap { view in view.pack.servers.map { Entry(view: view, server: $0) } }
    }

    /// Nothing at all; a folder that cannot be read is something.
    static func isEmpty(_ overview: LivePackOverview) -> Bool { entries(overview).isEmpty && overview.broken.isEmpty }

    var body: some View {
        Group {
            if book.loaded {
                board(Self.entries(book.overview))
            } else {
                ExtensionWaiting(errorText: book.errorText) { Task { await book.refresh() } }
            }
        }
        .task(id: book.generation) { await book.refresh() }
        .packDialogs(book: book, confirming: $confirming, removing: $removing)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.servers")
    }

    private func board(_ entries: [Entry]) -> some View {
        let shown = Binding(get: { picked.flatMap { id in entries.contains { $0.id == id } ? id : nil } }, set: { picked = $0 })
        return ExtensionBoard(picked: shown,
                              error: book.errorText.map { .init(text: $0, identifier: "extensions.servers.error") { book.errorText = nil } },
                              identifier: "extensions.servers.board") {
            if Self.isEmpty(book.overview) {
                start
            } else {
                ExtensionSection(title: "已添加", count: entries.isEmpty ? nil : entries.count, info: ServerText.rules,
                                 identifier: "extensions.servers.added") {
                    VStack(spacing: AeroricSpace.m) { ForEach(entries) { row($0) } }
                    BrokenPacks(broken: book.overview.broken, identifier: "extensions.servers.broken")
                }
            }
            let ideas = ServerIdea.all.filter { idea in !entries.contains { idea.isThere($0.server) } }
            if !ideas.isEmpty {
                ExtensionSection(title: "常用", info: ["点一下填好表单，看过再保存。它们由各自的作者维护，不随 Aeroric 提供。"],
                                 identifier: "extensions.servers.ideas") {
                    ExtensionGrid { ForEach(ideas) { ideaCard($0) } }
                }
            }
        } panel: { id in
            if let entry = entries.first(where: { $0.id == id }) { panel(entry).id(id) }
        }
    }

    // MARK: Nothing yet

    private var start: some View {
        ExtensionStart(symbol: ExtensionsTab.servers.systemImage, title: "给 Agent 接上新工具",
                       line: "加一次，Claude、Codex、OMP、DSH 的新会话都能用。") {
            FlowLayout(spacing: AeroricSpace.m, centered: true) {
                Button("填写…") { sheet = .form(PackServerDraft()) }
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                Button("粘贴 JSON…") { bringIn(.text) }
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                Button("从 Claude 带进来…") { bringIn(.claude) }
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                Button("从 Codex 带进来…") { bringIn(.codex) }
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
            }
        }
    }

    private func ideaCard(_ idea: ServerIdea) -> some View {
        ExtensionCard(label: "添加 \(idea.title)", identifier: "extensions.servers.idea.\(idea.id)", selected: false,
                      onOpen: { sheet = .form(idea.draft) }) {
            HStack(spacing: AeroricSpace.l) {
                ExtensionTile(art: .of(idea.id))
                VStack(alignment: .leading, spacing: 2) {
                    Text(idea.title)
                        .font(.system(size: AeroricType.body, weight: .semibold))
                        .foregroundStyle(AeroricColor.text)
                    Text(idea.line)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textSecondary)
                }
                .lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "plus")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .frame(width: 24, height: 24)
                    .background(AeroricColor.textSecondary.opacity(0.1), in: Circle())
                    .accessibilityHidden(true)
            }
        }
    }

    // MARK: One server

    /// The host's marks, but none is ready when every chosen project is gone.
    private func marks(_ entry: Entry) -> [AgentMark] {
        AgentMark.blocked(ServerText.marks(entry.view, server: entry.server.name),
                          ScopeText.nobody(entry.view.pack.projects, projects))
    }

    private func row(_ entry: Entry) -> some View {
        let pack = entry.view.pack
        let server = entry.server
        let scope = ScopeText.short(pack.projects, projects)
        return ExtensionCapsule(label: server.name, identifier: "extensions.server.\(pack.id).\(server.name)",
                                selected: picked == entry.id, onOpen: { picked = picked == entry.id ? nil : entry.id }) {
            HStack(spacing: AeroricSpace.l) {
                ExtensionTile(art: ServerText.art(server), size: 38, round: true, dimmed: entry.off)
                VStack(alignment: .leading, spacing: 2) {
                    Text(server.name)
                        .font(.system(size: AeroricType.body, weight: .semibold))
                        .foregroundStyle(entry.off ? AeroricColor.textTertiary : AeroricColor.text)
                    // The limit first: it is what a narrow window must not cut.
                    Text([scope, ServerText.purpose(server), pack.isOwnServer ? nil : ServerText.origin(pack)]
                        .compactMap { $0 }.joined(separator: " · "))
                    .truncationMode(.tail)
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(entry.off ? AeroricColor.textTertiary : AeroricColor.textSecondary)
                }
                .lineLimit(1)
                .help(ServerText.short(server))
                Spacer(minLength: AeroricSpace.m)
                state(entry)
                // In a narrow window the names have the room; the panel says it too.
                ViewThatFits(in: .horizontal) {
                    AgentLogos(marks: marks(entry))
                    EmptyView()
                }
                .layoutPriority(-1)
                // A pack's servers go with their pack.
                Color.clear.frame(width: 30, height: 1)
                    .overlay { if pack.isSingleServer { PackSwitch(book: book, pack: pack) } }
            }
        }
        .contextMenu { menu(entry) }
        .id(entry.id)
    }

    /// One place says how it is and does what comes next: 确认来源, 测试, how
    /// far a test is, and how the last one went.
    @ViewBuilder private func state(_ entry: Entry) -> some View {
        let id = "\(entry.view.id).\(entry.server.name)"
        if !entry.view.trusted {
            Button("确认来源…") { confirming = entry.view.pack }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary, compact: true))
                .fixedSize()
                .help("先看它会运行什么、连接哪里，再确认")
                .accessibilityIdentifier("extensions.server.confirm.\(entry.view.id)")
        } else {
            switch book.tests[entry.id] {
            case let .running(_, since, cancelling)?:
                TimelineView(.periodic(from: since, by: 1)) { context in
                    ExtensionTag(text: (cancelling ? "正在取消" : "测试中") + " \(max(0, Int(context.date.timeIntervalSince(since)))) 秒", tone: .busy)
                }
            case let .done(test)? where test.ok:
                ExtensionTag(text: "\(test.tools.count) 个工具", tone: .good, symbol: "checkmark")
            case let .done(test)? where !test.cancelled:
                ExtensionTag(text: "没连上", tone: .warning, symbol: "exclamationmark.triangle.fill")
            case .failed?:
                ExtensionTag(text: "没有测成", tone: .warning, symbol: "exclamationmark.triangle.fill")
            default:
                Button("测试") { Task { await book.test(entry.id) } }
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                    .fixedSize()
                    .help(ServerText.testing(entry.server))
                    .accessibilityLabel("测试 \(entry.server.name)")
                    .accessibilityIdentifier("extensions.server.run-test.\(id)")
            }
        }
    }

    @ViewBuilder private func menu(_ entry: Entry) -> some View {
        let pack = entry.view.pack
        if pack.isOwnServer { Button("编辑…") { edit(entry) } }
        if pack.isSingleServer {
            Button("在哪些项目里用…") { sheet = .scope(pack) }
            if entry.view.trusted && !pack.isOwnServer {
                Button("撤销确认") { Task { await book.setConfirmed(pack.id, false) } }
            }
            Divider()
            Button("删除…", role: .destructive) { removing = pack }
        } else {
            Button("在“插件”里管理") { openPlugins() }
        }
    }

    private func edit(_ entry: Entry) {
        let lost = PackText.lostValues(entry.view, server: entry.server.name)
        sheet = .form(PackServerDraft(entry.server, projects: entry.view.pack.projects, lost: lost))
    }

    // MARK: The panel

    private func panel(_ entry: Entry) -> some View {
        let pack = entry.view.pack
        let server = entry.server
        return ExtensionPanel(title: server.name, subtitle: server.description, onClose: { picked = nil }) {
            ExtensionTile(art: ServerText.art(server), size: 48, dimmed: entry.off)
        } actions: {
            HStack(spacing: AeroricSpace.m) {
                if !entry.view.trusted {
                    Button("确认来源…") { confirming = pack }
                        .buttonStyle(AeroricCapsuleButtonStyle(.primary, compact: true))
                } else if case let .running(_, _, cancelling)? = book.tests[entry.id] {
                    Button("取消测试") { Task { await book.cancelTest(entry.id) } }
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                        .disabled(cancelling)
                        .accessibilityIdentifier("extensions.server.cancel.\(entry.view.id).\(server.name)")
                } else {
                    Button("测试") { Task { await book.test(entry.id) } }
                        .buttonStyle(AeroricCapsuleButtonStyle(.primary, compact: true))
                        .help(ServerText.testing(server))
                        .accessibilityIdentifier("extensions.server.panel-test")
                }
                if pack.isOwnServer {
                    Button("编辑…") { edit(entry) }
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                        .accessibilityIdentifier("extensions.server.edit")
                }
                Spacer(minLength: 0)
                Menu { menu(entry) } label: {
                    Image(systemName: "ellipsis").frame(width: 28, height: 24).contentShape(Rectangle())
                }
                .labelledMenuStyle()
                .foregroundStyle(AeroricColor.textSecondary)
                .fixedSize()
                .accessibilityLabel("\(server.name) 的更多操作")
                .accessibilityIdentifier("extensions.server.menu.\(pack.id).\(server.name)")
                if pack.isSingleServer { PackSwitch(book: book, pack: pack) }
            }
            .fixedSize(horizontal: false, vertical: true)
        } content: {
            if let state = book.tests[entry.id] {
                ServerTestReport(state: state, byURL: server.url != nil,
                                 identifier: "extensions.server.test.\(pack.id).\(server.name)") { book.clearTest(entry.id) }
            }
            PanelBlock(title: server.url == nil ? "运行" : "连接") {
                PanelCode(text: ServerText.target(server))
                if !server.env.isEmpty { PanelCode(text: ServerText.envLines(server.env).joined(separator: "\n")) }
                if !server.headers.isEmpty {
                    PanelText("请求头 \(ServerText.headerNames(server.headers))，值存在钥匙串里", quiet: true)
                }
            }
            PanelBlock(title: "谁能用") { PanelAgents(marks: marks(entry)) }
            PanelBlock(title: "在哪些项目里用") {
                PanelText(ScopeText.short(pack.projects, projects)
                    .map { ScopeText.names(pack.projects, projects) ?? $0 } ?? "所有项目", quiet: true)
            }
            PanelBlock(title: "来源") { PanelText(PackText.source(pack), quiet: true) }
        }
    }
}

extension String {
    var nonEmpty: String? { isEmpty ? nil : self }
}

/// How a test is going, or how it went and what it found.
struct ServerTestReport: View {
    let state: ServerTestState
    /// Reached by URL: it was connected to, not started.
    var byURL = false
    let identifier: String
    let onClose: () -> Void
    @State private var allTools = false

    /// A server can have dozens.
    static let firstTools = 5

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            switch state {
            case let .running(_, since, cancelling):
                HStack(spacing: AeroricSpace.m) {
                    ProgressView().controlSize(.small)
                    TimelineView(.periodic(from: since, by: 1)) { context in
                        Text((cancelling ? "正在取消" : "正在测试") + " · \(max(0, Int(context.date.timeIntervalSince(since)))) 秒")
                            .monospacedDigit()
                    }
                }
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.textSecondary)
            case let .done(test):
                head(ServerText.result(test, byURL: byURL), good: test.ok, quiet: test.cancelled)
                if test.ok { tools(test) } else if !test.cancelled { failure(test) }
            case let .failed(why):
                head("没有测成", good: false, quiet: false)
                PanelText(why, quiet: true)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }

    private func head(_ text: String, good: Bool, quiet: Bool) -> some View {
        HStack(spacing: AeroricSpace.m) {
            Image(systemName: good ? "checkmark.circle.fill" : quiet ? "xmark.circle" : "exclamationmark.triangle.fill")
                .foregroundStyle(good ? AeroricColor.success : quiet ? AeroricColor.textTertiary : AeroricColor.warning)
            Text(text)
                .foregroundStyle(AeroricColor.text)
                .monospacedDigit()
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            Button(action: onClose) { Image(systemName: "xmark").font(.system(size: 9, weight: .semibold)) }
                .buttonStyle(.plain)
                .foregroundStyle(AeroricColor.textTertiary)
                .accessibilityLabel("清掉测试结果")
        }
        .font(.system(size: AeroricType.secondary, weight: .medium))
    }

    @ViewBuilder private func failure(_ test: LiveServerTest) -> some View {
        if let error = test.error, !error.isEmpty { PanelText(error, quiet: true) }
        if let stderr = test.stderr?.trimmingCharacters(in: .whitespacesAndNewlines), !stderr.isEmpty {
            PanelCode(text: stderr).accessibilityLabel("它最后的报错：\(stderr)")
        }
    }

    private func tools(_ test: LiveServerTest) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            if let name = test.serverName {
                Text([name, test.serverVersion].compactMap { $0 }.joined(separator: " "))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
            }
            let shown = allTools || test.tools.count <= Self.firstTools + 1 ? test.tools : Array(test.tools.prefix(Self.firstTools))
            ForEach(Array(shown.enumerated()), id: \.offset) { _, tool in
                VStack(alignment: .leading, spacing: 2) {
                    Text(tool.name)
                        .font(AeroricType.mono(AeroricType.caption))
                        .foregroundStyle(AeroricColor.text)
                    if !tool.description.isEmpty {
                        Text(tool.description)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .lineLimit(allTools ? nil : 2)
                            .help(tool.description)
                    }
                }
            }
            if shown.count < test.tools.count || allTools {
                Button(allTools ? "收起" : "另外 \(test.tools.count - shown.count) 个") { allTools.toggle() }
                    .buttonStyle(.plain)
                    .font(.system(size: AeroricType.caption, weight: .medium))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .accessibilityIdentifier("\(identifier).all-tools")
            }
        }
        .textSelection(.enabled)
    }
}

/// A pack's own switch, on either tab.
struct PackSwitch: View {
    let book: PackBook
    let pack: LivePack

    var body: some View {
        Toggle("", isOn: Binding(get: { pack.enabled }, set: { on in Task { await book.setEnabled(pack.id, on) } }))
            .labelsHidden()
            .toggleStyle(.switch)
            .controlSize(.mini)
            .accessibilityLabel("启用 \(pack.name)")
            .accessibilityIdentifier("extensions.pack.enabled.\(pack.id)")
    }
}

extension View {
    /// Confirming a source, which shows what it reaches, and removing a pack.
    func packDialogs(book: PackBook, confirming: Binding<LivePack?>, removing: Binding<LivePack?>) -> some View {
        sheet(item: confirming) { pack in
            SourceConfirmSheet(pack: pack, onCancel: { confirming.wrappedValue = nil }) {
                confirming.wrappedValue = nil
                Task { await book.setConfirmed(pack.id, true) }
            }
        }
        .confirmationDialog(removing.wrappedValue.map(PackText.asked) ?? "",
                            isPresented: Binding(get: { removing.wrappedValue != nil },
                                                 set: { if !$0 { removing.wrappedValue = nil } }),
                            presenting: removing.wrappedValue) { pack in
            Button("移到废纸篓", role: .destructive) { Task { await book.remove(pack.id) } }
            Button("取消", role: .cancel) {}
        } message: { pack in
            Text(PackText.removing(pack))
        }
    }
}

/// Before anything of a pack may run: the commands and URLs themselves, never a count.
struct SourceConfirmSheet: View {
    let pack: LivePack
    let onCancel: () -> Void
    let onConfirm: () -> Void

    var body: some View {
        let reaches = PackText.reaches(pack)
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                Text("确认“\(Written.line(pack.name))”的来源")
                    .font(.system(size: AeroricType.headline, weight: .semibold))
                Text(PackText.source(pack))
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Text(PackText.confirming(pack))
                .font(.system(size: AeroricType.secondary))
            if !reaches.isEmpty {
                ScrollView {
                    VStack(alignment: .leading, spacing: AeroricSpace.l) {
                        ForEach(Array(reaches.enumerated()), id: \.offset) { _, entry in
                            Reach(what: entry.what, target: entry.target, with: entry.with, settings: entry.settings)
                        }
                        if reaches.contains(where: { $0.with.contains { $0.contains("••") } }) {
                            PanelText("打码的变量名字像密钥，它们的值不显示，但会一起交给它。", quiet: true)
                        }
                        if pack.hooks.contains(where: { HookText.plain($0.command, of: pack) != $0.command }) {
                            PanelText(HookText.variables, quiet: true)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                // What does not fit has to be noticed.
                .scrollIndicatorsFlash(onAppear: true)
                .frame(maxHeight: 360)
                .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: AeroricSpace.m) {
                Spacer()
                Button("取消", action: onCancel)
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                    .keyboardShortcut(.cancelAction)
                Button("确认来源", action: onConfirm)
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                    .accessibilityIdentifier("extensions.confirm-source")
            }
        }
        .padding(AeroricSpace.xl)
        .frame(width: 500)
    }
}
