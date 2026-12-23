import AeroricProtocol
import SwiftUI

/// Where a plugin is from, everything it would run or connect to, and what of
/// it cannot be brought in — then the one button that installs it.
struct PluginInstallSheet: View {
    @Bindable var work: PluginInstall
    var projects: [PackProject] = []
    var room = CGFloat.infinity
    let onClose: () -> Void
    @State private var contentHeight: CGFloat = 0
    @State private var shownHeight: CGFloat = 0

    private enum Part { case scope }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(title)
                .font(.system(size: AeroricType.headline, weight: .semibold))
                .lineLimit(1)
                .truncationMode(.middle)
                .padding([.horizontal, .top], AeroricSpace.xl)
                .padding(.bottom, AeroricSpace.l)
            ScrollViewReader { proxy in
                ScrollView {
                    content
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, AeroricSpace.xl)
                        .padding(.bottom, AeroricSpace.l)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                }
                .scrollIndicators(.hidden)
                .scrollBounceBehavior(.basedOnSize)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { shownHeight = $0 }
                // There is more: what is agreed to can be below the edge.
                .overlay(alignment: .bottom) { if overflows { HairlineDivider() } }
                .onChange(of: work.scope.limited) { proxy.scrollTo(Part.scope, anchor: .bottom) }
            }
            if let error = work.errorText {
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.danger)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .padding(.horizontal, AeroricSpace.xl)
                    .padding(.top, AeroricSpace.m)
                    .accessibilityIdentifier("extensions.install.error")
            }
            buttons
        }
        .frame(width: 540)
        .frame(maxHeight: room)
        .fixedSize(horizontal: false, vertical: true)
        .task { if work.given != nil { await work.read() } }
        .onChange(of: work.step) { if work.step == .done { onClose() } }
        .onDisappear { work.leave() }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.install")
    }

    private var overflows: Bool { contentHeight > shownHeight + 1 }

    private var title: String {
        switch work.step {
        case let .looking(found) where !found.name.isEmpty && !found.upToDate, let .installing(found) where !found.name.isEmpty:
            (work.updating ? "更新 " : "安装 ") + Written.line(found.name)
        case .choosing: "选一个插件来安装"
        default: work.updating ? "检查更新" : "安装插件"
        }
    }

    @ViewBuilder private var content: some View {
        switch work.step {
        case .address: address
        case let .reading(since): reading(since)
        case let .choosing(found): choices(found)
        case let .looking(found), let .installing(found): preview(found)
        case .done: EmptyView()
        }
    }

    // MARK: Where from

    @ViewBuilder private var address: some View {
        if work.given == nil {
            VStack(alignment: .leading, spacing: AeroricSpace.l) {
                FormField(title: "Git 地址") {
                    CapsuleField(placeholder: "owner/repo，或 https:// 开头的地址", text: $work.address)
                        .onSubmit { Task { await work.read() } }
                        .accessibilityLabel("Git 地址")
                        .accessibilityIdentifier("extensions.install.address")
                }
                FormField(title: "分支或标签（可选）", note: "不填就用默认分支") {
                    CapsuleField(placeholder: "如 main、v1.2.0", text: $work.reference)
                        .onSubmit { Task { await work.read() } }
                        .accessibilityLabel("分支或标签")
                }
                PanelText("支持 Claude Code 格式的插件。先看它带了什么、会运行什么，再决定装不装。", quiet: true)
            }
        }
    }

    private func reading(_ since: Date) -> some View {
        HStack(spacing: AeroricSpace.m) {
            ProgressView().controlSize(.small)
            TimelineView(.periodic(from: since, by: 1)) { context in
                Text("正在读取 · \(max(0, Int(context.date.timeIntervalSince(since)))) 秒").monospacedDigit()
            }
            .font(.system(size: AeroricType.secondary))
            .foregroundStyle(AeroricColor.textSecondary)
        }
        .frame(maxWidth: .infinity, minHeight: 96)
    }

    private func choices(_ found: LivePluginPreview) -> some View {
        VStack(spacing: AeroricSpace.m) {
            ForEach(found.choices, id: \.subdir) { choice in
                ExtensionCapsule(label: choice.name, identifier: "extensions.install.choice.\(choice.name)", selected: false,
                                 onOpen: { Task { await work.choose(choice) } }) {
                    HStack(spacing: AeroricSpace.l) {
                        ExtensionTile(art: .of(choice.name, fallback: "shippingbox"), size: 38, round: true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(Written.line(choice.name))
                                .font(.system(size: AeroricType.body, weight: .semibold))
                                .foregroundStyle(AeroricColor.text)
                            if !choice.description.isEmpty {
                                Text(Written.line(choice.description))
                                    .font(.system(size: AeroricType.caption))
                                    .foregroundStyle(AeroricColor.textSecondary)
                            }
                        }
                        .lineLimit(1)
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .accessibilityHidden(true)
                    }
                }
            }
        }
        .padding(1)
    }

    // MARK: What it is

    @ViewBuilder private func preview(_ found: LivePluginPreview) -> some View {
        if found.upToDate {
            Label("已经是最新的\(found.revision.map { "（\($0.prefix(7))）" } ?? "")", systemImage: "checkmark.circle.fill")
                .font(.system(size: AeroricType.body))
                .foregroundStyle(AeroricColor.text)
                .symbolRenderingMode(.multicolor)
                .frame(maxWidth: .infinity, minHeight: 72)
        } else {
            VStack(alignment: .leading, spacing: AeroricSpace.xxl) {
                VStack(alignment: .leading, spacing: AeroricSpace.s) {
                    if !found.description.isEmpty {
                        // Its author's words: never so many that what it runs is pushed out.
                        PanelText(Written.line(found.description, most: 2000))
                            .lineLimit(3)
                            .help(Written.line(found.description, most: 2000))
                    }
                    PanelText(PluginText.origin(found), quiet: true)
                    if let problem = found.problem {
                        Label(problem, systemImage: "exclamationmark.triangle.fill")
                            .font(.system(size: AeroricType.secondary))
                            .foregroundStyle(AeroricColor.warning)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                if let changes = found.changes { changed(changes) }
                runs(found)
                let brings = [("skill", found.skills), ("command", found.commands), ("role", found.roles)].filter { !$0.1.isEmpty }
                if !brings.isEmpty {
                    PanelBlock(title: "带来") {
                        ForEach(brings, id: \.0) { kind, names in
                            HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.m) {
                                Image(systemName: ExtensionCount.symbol(kind))
                                    .font(.system(size: AeroricType.caption, weight: .medium))
                                    .foregroundStyle(AeroricColor.textSecondary)
                                    .frame(width: 16)
                                PanelText("\(names.count) 个\(PackText.kind(kind))：\(names.map { Written.line($0) }.joined(separator: "、"))")
                            }
                        }
                    }
                }
                if !found.leftOut.isEmpty { LeftOutBlock(items: found.leftOut) }
                if !work.updating && found.problem == nil {
                    PanelBlock(title: "在哪些项目里用") {
                        ProjectScopeField(scope: $work.scope, projects: projects, identifier: "extensions.install.projects")
                    }
                    .id(Part.scope)
                }
            }
        }
    }

    /// Every command and address as it is written.
    @ViewBuilder private func runs(_ found: LivePluginPreview) -> some View {
        let commands = found.servers.filter { $0.url == nil }.map {
            Reach(what: "MCP 服务器 \($0.name)", target: ServerText.target($0), with: ServerText.envLines($0.env))
        } + found.hooks.map {
            Reach(what: HookText.heading($0), target: HookText.plain($0.command), settings: HookText.settings($0.claude))
        }
        let connects = found.servers.filter { $0.url != nil }.map {
            Reach(what: "MCP 服务器 \($0.name)", target: ServerText.target($0),
                  with: $0.headers.isEmpty ? [] : ["请求头 \(ServerText.headerNames($0.headers))"])
        }
        if commands.isEmpty && connects.isEmpty {
            PanelText("它不运行命令，也不连接网址。", quiet: true)
        }
        if !commands.isEmpty {
            VStack(alignment: .leading, spacing: AeroricSpace.l) {
                Label("会在这台 Mac 上运行，用你的全部权限", systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: AeroricType.body, weight: .semibold))
                    .foregroundStyle(AeroricColor.text)
                    .symbolRenderingMode(.multicolor)
                    .accessibilityAddTraits(.isHeader)
                ForEach(Array(commands.enumerated()), id: \.offset) { _, item in item }
                if found.hooks.contains(where: { HookText.plain($0.command) != $0.command }) {
                    PanelText(HookText.variables, quiet: true)
                }
            }
        }
        if !connects.isEmpty {
            PanelBlock(title: "会连接") { ForEach(Array(connects.enumerated()), id: \.offset) { _, item in item } }
        }
    }

    private func changed(_ changes: LivePluginPreview.Changes) -> some View {
        PanelBlock(title: "和现在装的相比") {
            let lines = changes.added.map { ("plus", $0) } + changes.removed.map { ("minus", $0) } + changes.changed.map { ("pencil", $0) }
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.m) {
                    Image(systemName: line.0)
                        .font(.system(size: AeroricType.caption, weight: .semibold))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .frame(width: 16)
                    PanelText(Written.code(line.1))
                }
            }
            if lines.isEmpty { PanelText("\(changes.files) 个文件的内容变了。") }
            PanelText(changes.needsConfirm ? "里面有会运行、或可能被运行的内容，更新就是同意它这样运行。" : "要运行的命令和脚本没变。",
                      quiet: !changes.needsConfirm)
        }
    }

    // MARK: The buttons

    private var buttons: some View {
        HStack(spacing: AeroricSpace.m) {
            if work.canGoBack {
                Button("返回") { work.back() }
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                    .accessibilityIdentifier("extensions.install.back")
            }
            if case let .looking(found) = work.step, !work.updating, found.problem == nil, let problem = work.scope.problem {
                Text(problem).font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.warning)
            }
            Spacer(minLength: 0)
            if case .reading = work.step {
                Button("取消") {
                    work.stop()
                    if work.given != nil { onClose() }
                }
                .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                .keyboardShortcut(.cancelAction)
            } else {
                Button(upToDate ? "好" : "取消", action: onClose)
                    .buttonStyle(AeroricCapsuleButtonStyle(upToDate ? .primary : .tinted))
                    .keyboardShortcut(.cancelAction)
                    .disabled(installing)
                next
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, AeroricSpace.xl)
        .padding(.top, AeroricSpace.m)
        .padding(.bottom, AeroricSpace.xl)
    }

    private var installing: Bool { if case .installing = work.step { true } else { false } }
    private var upToDate: Bool { if case let .looking(found) = work.step { found.upToDate } else { false } }

    @ViewBuilder private var next: some View {
        switch work.step {
        case .address:
            Button(work.given == nil ? "查看" : "重试") { Task { await work.read() } }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .disabled(work.source == nil)
                .accessibilityIdentifier("extensions.install.read")
        case .looking where work.stale:
            Button("重新查看") { Task { await work.lookAgain() } }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .accessibilityIdentifier("extensions.install.again")
        case let .looking(found) where !found.upToDate, let .installing(found):
            Button(work.updating ? (installing ? "正在更新…" : "更新") : installing ? "正在安装…" : "确认并安装") { Task { await work.install() } }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .disabled(installing || found.problem != nil || work.scope.problem != nil)
                .accessibilityIdentifier("extensions.install.confirm")
        default:
            EmptyView()
        }
    }
}

/// One command or address that is looked at before anything runs, with nothing
/// folded away: this is what is being agreed to.
struct Reach: View {
    let what: String
    let target: String
    var with: [String] = []
    /// `HookText.settings`: under the command, not in with it, where a line of
    /// the command itself could look like one.
    var settings: [String] = []

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.xs) {
            Text(Written.whole(what)).font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textSecondary)
            Text(Written.code(([target] + with).joined(separator: "\n")))
                .font(AeroricType.mono(AeroricType.caption))
                .foregroundStyle(AeroricColor.text)
                .lineSpacing(2)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, AeroricSpace.l)
                .padding(.vertical, AeroricSpace.m)
                .background(AeroricColor.textSecondary.opacity(0.09), in: AeroricRadius.shape(AeroricRadius.m))
            ClaudeSettings(lines: settings).padding(.leading, AeroricSpace.l)
        }
    }
}

/// What of a hook only Claude knows: a line for each setting, none folded away.
struct ClaudeSettings: View {
    /// `HookText.settings`.
    let lines: [String]

    var body: some View {
        if !lines.isEmpty {
            VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                Text(HookText.onlyClaude).font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textSecondary)
                ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                    Text(line)
                        .font(AeroricType.mono(AeroricType.caption))
                        .foregroundStyle(AeroricColor.text)
                        .textSelection(.enabled)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// What of a plugin was not brought in, each with why.
struct LeftOutBlock: View {
    let items: [LiveLeftOut]
    @State private var all = false

    /// A repository can keep thousands of files elsewhere.
    static let first = 12

    var body: some View {
        let shown = all || items.count <= Self.first + 1 ? items : Array(items.prefix(Self.first))
        PanelBlock(title: "没带进来的") {
            LazyVStack(alignment: .leading, spacing: AeroricSpace.m) {
                ForEach(Array(shown.enumerated()), id: \.offset) { _, item in
                    VStack(alignment: .leading, spacing: 1) {
                        Text("\(PackText.kind(item.kind)) \(item.kind == "hook" ? HookText.event(item.name) : Written.line(item.name))")
                            .font(.system(size: AeroricType.secondary, weight: .medium))
                            .foregroundStyle(AeroricColor.text)
                        Text(Written.line(item.reason))
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textSecondary)
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                }
            }
            if shown.count < items.count {
                Button("另外 \(items.count - shown.count) 个") { all = true }
                    .buttonStyle(.plain)
                    .font(.system(size: AeroricType.caption, weight: .medium))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .accessibilityIdentifier("extensions.left-out.all")
            }
        }
    }
}
