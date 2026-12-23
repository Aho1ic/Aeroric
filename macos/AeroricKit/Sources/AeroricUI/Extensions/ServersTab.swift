import AeroricProtocol
import SwiftUI

/// 扩展 → MCP 服务器: every server of every pack, one row each — what it is
/// for, which Agents and projects get it, and a test that says how far it gets.
struct ServersTab: View {
    let book: PackBook
    let projects: [PackProject]
    @Binding var sheet: ServerSheet?
    /// 插件, where a pack's own servers are managed.
    let openPlugins: () -> Void
    @State var open: Set<ServerRef> = []
    @State var toolsOpen: Set<ServerRef> = []
    @State private var confirming: LivePack?
    @State private var removing: LivePack?

    struct Entry: Identifiable {
        let view: LivePackView
        let server: LivePackServer
        var id: ServerRef { ServerRef(pack: view.id, server: server.name) }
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
            if !book.loaded {
                ExtensionWaiting(errorText: book.errorText) { Task { await book.refresh() } }
            } else {
                VStack(spacing: 0) {
                    if let error = book.errorText {
                        CapsuleErrorLine(error, identifier: "extensions.servers.error") { book.errorText = nil }
                            .frame(maxWidth: NativePanelGeometry.mainShell.readingColumnWidth)
                            .padding(.horizontal, AeroricSpace.xxxl)
                            .padding(.top, AeroricSpace.m)
                    }
                    if Self.isEmpty(book.overview) {
                        PaneEmptyState(systemImage: ExtensionsTab.servers.systemImage, title: "还没有 MCP 服务器",
                                       hint: "点右上角“添加”填一条命令或一个网址，或把 Claude、Codex、项目里配好的带进来。")
                    } else {
                        list(Self.entries(book.overview))
                    }
                }
            }
        }
        .task(id: book.generation) { await book.refresh() }
        .packDialogs(book: book, confirming: $confirming, removing: $removing)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.servers")
    }

    private func list(_ entries: [Entry]) -> some View {
        ExtensionColumn {
            ExtensionNote("会话启动时运行或连接它们，把工具交给 Agent；用工具照常要批准。改动在会话下次启动时生效。")
                .padding(.bottom, AeroricSpace.m)
            ForEach(entries) { entry in
                row(entry)
                if entry.id != entries.last?.id { HairlineDivider() }
            }
            BrokenPacks(broken: book.overview.broken, identifier: "extensions.servers.broken")
        }
    }

    private func row(_ entry: Entry) -> some View {
        let pack = entry.view.pack
        let marks = AgentMark.blocked(ServerText.marks(entry.view, server: entry.server.name),
                                      ScopeText.nobody(pack.projects, projects))
        let server = entry.server
        let off = !pack.enabled || !server.enabled
        let scope = ScopeText.short(pack.projects, projects)
        let names = ScopeText.names(pack.projects, projects)
        return VStack(alignment: .leading, spacing: 0) {
            ExtensionRow(label: server.name, identifier: "extensions.server.\(pack.id).\(server.name)",
                         open: Binding(get: { open.contains(entry.id) },
                                       set: { if $0 { open.insert(entry.id) } else { open.remove(entry.id) } })) {
                ExtensionTitle(name: server.name, badge: entry.view.trusted ? nil : "待确认来源",
                               line: ServerText.purpose(server),
                               tail: [ServerText.origin(pack), scope].compactMap { $0 }.joined(separator: " · "), dimmed: off,
                               help: [ServerText.short(server), names.map { "项目：\($0)" }].compactMap { $0 }.joined(separator: "\n"))
            } trailing: {
                // Each Agent by name while there is room, else a few words.
                ViewThatFits(in: .horizontal) {
                    AgentMarks(marks: marks)
                    Text(ServerText.summary(marks))
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .lineLimit(1)
                        .fixedSize()
                        .help(marks.map(\.help).joined(separator: "\n"))
                }
                HStack(spacing: AeroricSpace.l) {
                    action(entry).frame(width: 72, alignment: .trailing)
                    enabledSwitch(pack).frame(width: 30)
                    Menu { menu(entry) } label: {
                        Image(systemName: "ellipsis").frame(width: 20, height: 24).contentShape(Rectangle())
                    }
                    .labelledMenuStyle()
                    .foregroundStyle(AeroricColor.textSecondary)
                    .fixedSize()
                    .accessibilityLabel("\(server.name) 的更多操作")
                    .accessibilityIdentifier("extensions.server.menu.\(pack.id).\(server.name)")
                }
            } detail: {
                ExtensionFacts {
                    ExtensionFact(label: server.url == nil ? "命令" : "网址", value: ServerText.target(server), monospaced: true)
                    if !server.env.isEmpty {
                        ExtensionFact(label: "环境变量", value: ServerText.env(server.env), monospaced: true)
                    }
                    if !server.headers.isEmpty {
                        ExtensionFact(label: "请求头", value: ServerText.headerNames(server.headers), monospaced: true)
                    }
                    ExtensionFact(label: "来源", value: PackText.source(pack))
                    if let scope { ExtensionFact(label: "项目", value: names ?? scope) }
                    ExtensionReasons(marks: marks)
                }
            }
            if let state = book.tests[entry.id] {
                ServerTestLine(state: state, byURL: server.url != nil, toolsOpen: Binding(get: { toolsOpen.contains(entry.id) },
                                                                set: { if $0 { toolsOpen.insert(entry.id) } else { toolsOpen.remove(entry.id) } }),
                               identifier: "extensions.server.test.\(pack.id).\(server.name)") {
                    toolsOpen.remove(entry.id)
                    book.clearTest(entry.id)
                }
                .padding(.leading, 20)
                .padding(.bottom, AeroricSpace.l)
            }
        }
    }

    /// 测试, 取消 while it runs, or 确认来源 before it may run at all.
    @ViewBuilder private func action(_ entry: Entry) -> some View {
        if !entry.view.trusted {
            Button("确认来源") { confirming = entry.view.pack }
                .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                .fixedSize()
                .help("先看它会运行什么、连接哪里，再确认")
                .accessibilityIdentifier("extensions.server.confirm.\(entry.view.id)")
        } else if case let .running(_, _, cancelling)? = book.tests[entry.id] {
            Button("取消") { Task { await book.cancelTest(entry.id) } }
                .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                .fixedSize()
                .disabled(cancelling)
                .accessibilityLabel("取消测试 \(entry.server.name)")
                .accessibilityIdentifier("extensions.server.cancel.\(entry.view.id).\(entry.server.name)")
        } else {
            Button("测试") { Task { await book.test(entry.id) } }
                .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                .fixedSize()
                .help(ServerText.testing(entry.server))
                .accessibilityLabel("测试 \(entry.server.name)")
                .accessibilityIdentifier("extensions.server.run-test.\(entry.view.id).\(entry.server.name)")
        }
    }

    /// Only a server of its own is switched here; a pack's goes with its pack.
    @ViewBuilder private func enabledSwitch(_ pack: LivePack) -> some View {
        if pack.isSingleServer { PackSwitch(book: book, pack: pack) } else { Color.clear.frame(height: 1) }
    }

    @ViewBuilder private func menu(_ entry: Entry) -> some View {
        let pack = entry.view.pack
        if pack.isOwnServer {
            Button("编辑…") {
                sheet = .form(PackServerDraft(entry.server, projects: pack.projects,
                                              lost: PackText.lostValues(entry.view, server: entry.server.name)))
            }
        }
        if pack.isSingleServer {
            Button("在哪些项目里用…") { sheet = .scope(pack) }
            if entry.view.trusted && !pack.isOwnServer {
                Button("撤销确认") { Task { await book.setConfirmed(pack.id, false) } }
            }
            Button("删除…", role: .destructive) { removing = pack }
        } else {
            Button("在“插件”里管理它所在的能力包") { openPlugins() }
        }
    }
}

/// How a test is going, or how it went.
struct ServerTestLine: View {
    let state: ServerTestState
    /// It is connected to, not started.
    var byURL = false
    @Binding var toolsOpen: Bool
    let identifier: String
    let onClose: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            switch state {
            case let .running(_, since, cancelling):
                HStack(spacing: AeroricSpace.s) {
                    ProgressView().controlSize(.mini).frame(width: 14)
                    TimelineView(.periodic(from: since, by: 1)) { context in
                        Text((cancelling ? "正在取消" : "正在测试") + " · \(max(0, Int(context.date.timeIntervalSince(since)))) 秒")
                            .monospacedDigit()
                    }
                }
                .foregroundStyle(AeroricColor.textSecondary)
            case let .done(test):
                HStack(spacing: AeroricSpace.s) {
                    Image(systemName: test.ok ? "checkmark.circle.fill" : test.cancelled ? "xmark.circle" : "exclamationmark.triangle.fill")
                        .foregroundStyle(test.ok ? AeroricColor.success : test.cancelled ? AeroricColor.textTertiary : AeroricColor.warning)
                        .frame(width: 14)
                    Text(ServerText.result(test, byURL: byURL))
                        .foregroundStyle(test.cancelled ? AeroricColor.textSecondary : AeroricColor.text)
                        .monospacedDigit()
                    if test.ok && !test.tools.isEmpty {
                        Button(toolsOpen ? "收起工具" : "看工具") { toolsOpen.toggle() }
                            .buttonStyle(.plain)
                            .foregroundStyle(AeroricColor.accent)
                            .accessibilityIdentifier("\(identifier).tools")
                    }
                    close
                }
                if !test.ok && !test.cancelled { failure(test) }
                if test.ok && toolsOpen { tools(test) }
            case let .failed(why):
                HStack(spacing: AeroricSpace.s) {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(AeroricColor.warning).frame(width: 14)
                    Text("没有测成：\(why)").foregroundStyle(AeroricColor.text)
                    close
                }
            }
        }
        .font(.system(size: AeroricType.caption))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }

    private var close: some View {
        Button(action: onClose) { Image(systemName: "xmark").font(.system(size: 9, weight: .semibold)) }
            .buttonStyle(.plain)
            .foregroundStyle(AeroricColor.textTertiary)
            .accessibilityLabel("收起测试结果")
    }

    @ViewBuilder private func failure(_ test: LiveServerTest) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            if let error = test.error, !error.isEmpty {
                Text(error)
                    .foregroundStyle(AeroricColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
            if let stderr = test.stderr?.trimmingCharacters(in: .whitespacesAndNewlines), !stderr.isEmpty {
                Text(stderr)
                    .font(AeroricType.mono(AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .padding(.horizontal, AeroricSpace.l)
                    .padding(.vertical, AeroricSpace.m)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(AeroricColor.layer1, in: AeroricRadius.shape(AeroricRadius.m))
                    .accessibilityLabel("它最后的报错：\(stderr)")
            }
        }
        .padding(.leading, 20)
    }

    private func tools(_ test: LiveServerTest) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            if let name = test.serverName {
                Text([name, test.serverVersion].compactMap { $0 }.joined(separator: " "))
                    .foregroundStyle(AeroricColor.textTertiary)
            }
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: AeroricSpace.l, verticalSpacing: AeroricSpace.xs) {
                ForEach(Array(test.tools.enumerated()), id: \.offset) { _, tool in
                    GridRow {
                        Text(tool.name)
                            .font(AeroricType.mono(AeroricType.caption))
                            .foregroundStyle(AeroricColor.text)
                            .lineLimit(1)
                            .fixedSize()
                        Text(tool.description)
                            .foregroundStyle(AeroricColor.textSecondary)
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .help(tool.description)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
        .padding(.leading, 20)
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
        .confirmationDialog(removing.wrappedValue?.isSingleServer == true ? "删除这个 MCP 服务器？" : "删除这个能力包？",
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
                Text("确认“\(pack.name)”的来源")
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
                    VStack(alignment: .leading, spacing: AeroricSpace.m) {
                        ForEach(Array(reaches.enumerated()), id: \.offset) { _, entry in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(entry.what)
                                    .font(.system(size: AeroricType.caption))
                                    .foregroundStyle(AeroricColor.textTertiary)
                                Text(entry.target)
                                    .font(AeroricType.mono(AeroricType.secondary))
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                                ForEach(entry.with, id: \.self) { line in
                                    Text(line)
                                        .font(AeroricType.mono(AeroricType.caption))
                                        .foregroundStyle(AeroricColor.textSecondary)
                                        .textSelection(.enabled)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                        }
                    }
                    .padding(AeroricSpace.l)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                // What does not fit has to be noticed.
                .scrollIndicatorsFlash(onAppear: true)
                .frame(maxHeight: 360)
                .fixedSize(horizontal: false, vertical: true)
                .background(AeroricColor.layer1, in: AeroricRadius.shape(AeroricRadius.m))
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
