import SwiftUI
import AeroricProtocol

/// Thinking, folded by default as "思考 · n 字" (Q13); Codex shows its summary.
struct LiveThoughtRow: View {
    let id: String
    let text: String
    let summary: Bool
    @State private var expanded = false

    var body: some View {
        FlatDisclosureRow(symbol: "brain", glyph: .thought, title: "思考 · \(text.count) 字",
                          summary: summary ? "推理摘要" : "", expanded: $expanded,
                          identifier: "session.live.thought.\(id)") {
            Text(text)
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(AeroricColor.textSecondary)
                .textSelection(.enabled)
        }
    }
}

/// Live rows with consecutive tool calls folded into one group (2026-10-27:
/// "已执行 n 个指令", collapsed by default; expand for the list, expand a
/// line for its output).
///
/// 1123: a long Claude turn alternated "思考 · n 字" and "已执行 2 个指令"
/// for dozens of rows. A run of thinking and tool calls with no reply text
/// between them is now one work row: while it moves it shows only the latest
/// step on one line, replaced in place; when it stops it reads "思考 n 次 ·
/// 执行 m 个指令". Reply text still ends a run, so what the agent says stays
/// in the page.
enum LiveRowGrouping {
    enum Row: Identifiable, Equatable {
        case item(LiveItem)
        case tools(id: String, [LiveTool])
        /// Thinking and tool calls, in order (at least one thought and two parts).
        case work(id: String, [LiveItem])

        var id: String {
            switch self {
            case let .item(item): item.id
            case let .tools(id, _): "tools:\(id)"
            case let .work(id, _): "work:\(id)"
            }
        }
    }

    static func rows(_ items: [LiveItem]) -> [Row] {
        var rows: [Row] = []
        var run: [LiveItem] = []
        func flush() {
            defer { run = [] }
            let tools = run.compactMap { item -> LiveTool? in if case let .tool(tool) = item { return tool }; return nil }
            if tools.count == run.count {
                if tools.count == 1 { rows.append(.item(.tool(tools[0]))) }
                else if !tools.isEmpty { rows.append(.tools(id: tools[0].id, tools)) }
            } else if run.count == 1 {
                rows.append(.item(run[0]))
            } else if let first = run.first {
                rows.append(.work(id: first.id, run))
            }
        }
        for item in items {
            switch item {
            case .tool, .thought: run.append(item)
            default: flush(); rows.append(.item(item))
            }
        }
        flush()
        return rows
    }

    /// "思考 3 次 · 执行 5 个指令" (or "调用 5 个工具"); a part with none is left out.
    static func workTitle(_ items: [LiveItem]) -> String {
        var thoughts = 0
        var tools: [LiveTool] = []
        for item in items {
            switch item {
            case .thought: thoughts += 1
            case let .tool(tool): tools.append(tool)
            default: break
            }
        }
        var parts: [String] = []
        if thoughts > 0 { parts.append("思考 \(thoughts) 次") }
        if !tools.isEmpty {
            let commands = tools.allSatisfy { $0.kind == .command }
            parts.append(commands ? "执行 \(tools.count) 个指令" : "调用 \(tools.count) 个工具")
        }
        return parts.joined(separator: " · ")
    }

    /// The step a moving run is on, as one line: a running call's title, or
    /// the last line of the thinking that is streaming in.
    static func latestStep(_ items: [LiveItem]) -> String {
        if let running = items.last(where: {
            if case let .tool(tool) = $0 { return tool.status == .running }; return false
        }), case let .tool(tool) = running {
            return "正在执行：\(tool.title.isEmpty ? "工具" : tool.title)"
        }
        switch items.last {
        case let .thought(_, text, _)?:
            let line = text.split(whereSeparator: \.isNewline).last { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
            return line.map { "思考：\($0.trimmingCharacters(in: .whitespaces))" } ?? "正在思考…"
        case let .tool(tool)?:
            return "\(tool.status == .failed ? "失败" : "已执行")：\(tool.title.isEmpty ? "工具" : tool.title)"
        default:
            return "正在思考…"
        }
    }

    /// "已执行 3 个指令" when every call is a command, else "已调用 3 个工具";
    /// while one still runs, "正在执行第 2 / 3 个".
    static func title(_ tools: [LiveTool]) -> String {
        let commands = tools.allSatisfy { $0.kind == .command }
        if let running = tools.firstIndex(where: { $0.status == .running }) {
            return "正在执行第 \(running + 1) / \(tools.count) 个\(commands ? "指令" : "工具")"
        }
        return commands ? "已执行 \(tools.count) 个指令" : "已调用 \(tools.count) 个工具"
    }
}

extension LiveTool {
    var activity: ActivityState {
        switch status {
        case .running: .running
        case .completed: .done
        case .failed: .failed
        case .declined: .idle
        }
    }

    var statusText: String {
        switch status {
        case .running: "运行中"
        case .completed: "完成"
        case .failed: "失败"
        case .declined: "已拒绝"
        }
    }

    var glyph: AeroricGlyph {
        switch kind {
        case .command: .command
        case .fileChange: .edit
        case .mcp: title.contains("browser_") ? .web : title.contains("computer_") ? .desktop : .plug
        case .webSearch: .web
        case .subagent: .crew
        case .other: .tool
        }
    }

    /// The working line's words for a call that is running.
    var doing: String {
        switch glyph {
        case .command: "正在运行命令"
        case .edit: "正在改文件"
        case .web: "正在看网页"
        case .desktop: "正在操作 App"
        case .crew: "正在等帮手"
        default: "正在用工具"
        }
    }
}

/// One tool call as a quiet grey line (no border), collapsed by default;
/// expanded it shows the output, streaming in while it runs (Q25).
struct LiveToolLine: View {
    let tool: LiveTool
    @State private var expanded = false
    @State private var showAll = false
    @State private var hovered = false

    static let collapsedLines = 12

    private var lines: [Substring] { tool.output.split(separator: "\n", omittingEmptySubsequences: false) }

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.xs) {
            Button { expanded.toggle() } label: {
                HStack(spacing: AeroricSpace.m) {
                    StatusDot(tool.activity, label: tool.statusText)
                    GlyphIcon(tool.glyph, size: 16)
                    Text(tool.title.isEmpty ? "工具" : tool.title)
                        .font(AeroricType.mono(AeroricType.secondary))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: AeroricSpace.s)
                    if tool.status != .completed {
                        Text(tool.statusText)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(tool.status == .failed ? AeroricColor.danger : AeroricColor.textTertiary)
                    }
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                }
                .padding(.horizontal, AeroricSpace.m)
                .frame(height: 26)
                .background(Capsule(style: .continuous).fill(hovered ? AeroricColor.hover : .clear))
                .contentShape(Capsule(style: .continuous))
            }
            .buttonStyle(.plain)
            .onHover { hovered = $0 }
            if expanded {
                VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                    Text(tool.title)
                        .font(AeroricType.mono(AeroricType.caption))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .textSelection(.enabled)
                    if !tool.output.isEmpty {
                        Text(showAll ? tool.output : lines.suffix(Self.collapsedLines).joined(separator: "\n"))
                            .font(AeroricType.mono(AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if lines.count > Self.collapsedLines {
                            Button(showAll ? "收起" : "显示全部 \(lines.count) 行") { showAll.toggle() }
                                .buttonStyle(.link)
                                .font(.system(size: AeroricType.caption))
                        }
                    } else if tool.status == .running {
                        Text("等待输出…").font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
                    }
                }
                .padding(.leading, AeroricSpace.xxxl + AeroricSpace.s)
                .padding(.trailing, AeroricSpace.m)
                .padding(.bottom, AeroricSpace.xs)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("session.live.tool.\(tool.id)")
    }
}

/// Consecutive calls folded into one grey line until expanded.
struct LiveToolGroup: View {
    let id: String
    let tools: [LiveTool]
    @State private var expanded = false
    @State private var hovered = false

    private var activity: ActivityState {
        if tools.contains(where: { $0.status == .running }) { return .running }
        if tools.contains(where: { $0.status == .failed }) { return .failed }
        return .done
    }

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.xxs) {
            Button { expanded.toggle() } label: {
                HStack(spacing: AeroricSpace.m) {
                    StatusDot(activity, label: LiveRowGrouping.title(tools))
                    GlyphIcon(tools.first?.glyph ?? .tool, size: 16)
                    Text(LiveRowGrouping.title(tools))
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(AeroricColor.textSecondary)
                    let failed = tools.filter { $0.status == .failed }.count
                    if failed > 0 {
                        Text("\(failed) 个失败").font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.danger)
                    }
                    Spacer(minLength: AeroricSpace.s)
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                }
                .padding(.horizontal, AeroricSpace.m)
                .frame(height: 26)
                .background(Capsule(style: .continuous).fill(hovered ? AeroricColor.hover : .clear))
                .contentShape(Capsule(style: .continuous))
            }
            .buttonStyle(.plain)
            .onHover { hovered = $0 }
            .accessibilityIdentifier("session.live.tool-group.\(id)")
            if expanded {
                ForEach(tools, id: \.id) { tool in
                    LiveToolLine(tool: tool).padding(.leading, AeroricSpace.l)
                }
            }
        }
    }
}

/// 2026-12-08: the last line of a running turn: the ribbons at play and, in
/// the agent's colour, what it is doing.
struct WorkingLine: View {
    let kind: SpriteKind
    let items: [LiveItem]
    @Environment(\.colorSchemeContrast) private var contrast

    static func words(_ items: [LiveItem]) -> String {
        let running = items.last { if case let .tool(tool) = $0 { return tool.status == .running }; return false }
        if case let .tool(tool)? = running { return tool.doing }
        if case .message? = items.last { return "正在写" }
        return "正在想"
    }

    var body: some View {
        HStack(spacing: AeroricSpace.l) {
            RibbonLoader(size: 30)
            Text("\(kind.name)\(Self.words(items))")
                .font(.system(size: AeroricType.body, weight: .semibold, design: .rounded))
                .foregroundStyle(contrast.isHigh ? AnyShapeStyle(AeroricColor.text) : AnyShapeStyle(kind.tint.gradient))
                .contentTransition(.opacity)
        }
        .padding(.vertical, AeroricSpace.xs)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("session.live.working")
    }
}

/// 1123: a run of thinking and tool calls as one line. While it moves
/// (`active`) the line is the latest step, replaced in place; expanded it
/// lists every thought and call.
struct LiveWorkRow: View {
    let id: String
    let items: [LiveItem]
    let active: Bool
    /// Whose logo the moving mark is made of.
    var agent: String? = nil
    @State private var expanded = false
    @State private var hovered = false

    private var tools: [LiveTool] {
        items.compactMap { item in if case let .tool(tool) = item { return tool }; return nil }
    }

    private var moving: Bool { active || tools.contains { $0.status == .running } }

    private var activity: ActivityState {
        if moving { return .running }
        if tools.contains(where: { $0.status == .failed }) { return .failed }
        return .done
    }

    var body: some View {
        let title = LiveRowGrouping.workTitle(items)
        VStack(alignment: .leading, spacing: AeroricSpace.xxs) {
            Button { expanded.toggle() } label: {
                HStack(spacing: AeroricSpace.m) {
                    // 2026-12-10 (user): while it moves, the harness's own
                    // running mark; once still, the done or failed dot.
                    if moving {
                        HarnessRunningMark(agent: agent, size: 18)
                    } else {
                        StatusDot(activity, label: title)
                    }
                    GlyphIcon(tools.last?.glyph ?? .thought, size: 16)
                    if moving {
                        Text(LiveRowGrouping.latestStep(items))
                            .font(AeroricType.mono(AeroricType.secondary))
                            .foregroundStyle(AeroricColor.textSecondary)
                            .lineLimit(1).truncationMode(.tail)
                        Spacer(minLength: AeroricSpace.s)
                        Text(title)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .lineLimit(1)
                            .fixedSize()
                    } else {
                        Text(title)
                            .font(.system(size: AeroricType.secondary))
                            .foregroundStyle(AeroricColor.textSecondary)
                        let failed = tools.filter { $0.status == .failed }.count
                        if failed > 0 {
                            Text("\(failed) 个失败").font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.danger)
                        }
                        Spacer(minLength: AeroricSpace.s)
                    }
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                }
                .padding(.horizontal, AeroricSpace.m)
                .frame(height: 26)
                .background(Capsule(style: .continuous).fill(hovered ? AeroricColor.hover : .clear))
                .contentShape(Capsule(style: .continuous))
            }
            .buttonStyle(.plain)
            .onHover { hovered = $0 }
            .accessibilityIdentifier("session.live.work.\(id)")
            if expanded {
                VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                    ForEach(items) { item in
                        switch item {
                        case let .thought(id, text, summary): LiveThoughtRow(id: id, text: text, summary: summary)
                        case let .tool(tool): LiveToolLine(tool: tool)
                        default: EmptyView()
                        }
                    }
                }
                .padding(.leading, AeroricSpace.l)
            }
        }
    }
}

struct LiveNoticeRow: View {
    let message: String
    let recoverable: Bool

    /// Codex's "Model metadata for `x` not found. Defaulting to fallback
    /// metadata…" fires for every model it does not ship (any third-party
    /// one). Codex's own TUI keeps it as a quiet footer note; here it becomes
    /// one grey line in plain words (2026-10-27).
    static func fallbackModel(in message: String) -> String? {
        let prefix = "Model metadata for `"
        guard message.hasPrefix(prefix), message.contains("Defaulting to fallback metadata"),
              let end = message.dropFirst(prefix.count).firstIndex(of: "`") else { return nil }
        return String(message[message.index(message.startIndex, offsetBy: prefix.count)..<end])
    }

    /// D3 (2026-10-30): an error that means the model cannot be served right
    /// now — spent quota or rate limit, or credentials that need signing in
    /// again; the page then offers 「换个模型」. 1127e: not 「本机登录」 —
    /// the gateway behind the login also routes to other channels, and a
    /// session moved onto the login keeps its earlier rows: a third-party
    /// channel's spent balance read as the login's.
    static func loginTrouble(in message: String) -> String? {
        let text = message.lowercased()
        let spent = ["usage limit", "rate limit", "quota", "429", "额度", "限流"]
        let auth = ["401", "unauthorized", "本机登录已失效", "sign in again", "log in again"]
        if spent.contains(where: text.contains) { return "这个模型的额度已用完或被限流" }
        if auth.contains(where: text.contains) { return "这个模型的登录需要重新登录" }
        return nil
    }

    var body: some View {
        if Self.fallbackModel(in: message) != nil {
            // 2026-10-29: not shown. It fires for every third-party model and
            // says nothing the user can act on; Codex runs on its defaults.
            EmptyView()
        } else {
            Label(message, systemImage: recoverable ? "info.circle" : "exclamationmark.triangle")
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(recoverable ? AeroricColor.textSecondary : AeroricColor.danger)
                .textSelection(.enabled)
                .accessibilityIdentifier("session.live.notice")
        }
    }
}

/// A05: "上一轮改动 +12 −3 · 2 个文件", expandable to the per-file counts.
struct LiveTurnChangesRow: View {
    let changes: LiveTurnChanges
    @State private var expanded = false

    var body: some View {
        DisclosureGroup(isExpanded: $expanded) {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(changes.files, id: \.path) { file in
                    HStack(spacing: AeroricSpace.m) {
                        Text(file.path)
                            .font(.system(size: AeroricType.caption, design: .monospaced))
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                        Spacer(minLength: AeroricSpace.m)
                        if let added = file.additions, let removed = file.deletions {
                            Text("+\(added)").foregroundStyle(AeroricColor.success)
                            Text("−\(removed)").foregroundStyle(AeroricColor.danger)
                        } else {
                            Text("二进制").foregroundStyle(AeroricColor.textTertiary)
                        }
                    }
                    .font(.system(size: AeroricType.caption))
                }
                if changes.truncated {
                    Text("文件过多，只列出前 \(changes.files.count) 个；合计行数包含全部文件。")
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                }
            }
            .padding(.top, AeroricSpace.xs)
        } label: {
            Label("上一轮改动 \(changes.summary)", systemImage: "plusminus")
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.textSecondary)
        }
        .padding(.horizontal, AeroricSpace.l)
        .accessibilityIdentifier("session.live.turn-changes")
    }
}

/// A05: the project's checks after the last turn; failures expand to the
/// failing cases and the output's tail, and can be handed back to the agent.
struct LiveAutoCheckRow: View {
    let check: LiveAutoCheck
    let stale: Bool
    let onSendFailures: (String) -> Void
    @State private var expanded = false

    private var tint: Color {
        if stale { return AeroricColor.textTertiary }
        switch check.state {
        case "passed": return AeroricColor.success
        case "failed": return AeroricColor.danger
        default: return AeroricColor.textSecondary
        }
    }

    private var icon: String {
        switch check.state {
        case "running": "hourglass"
        case "passed": "checkmark.seal"
        case "failed": "xmark.seal"
        default: "minus.circle"
        }
    }

    var body: some View {
        DisclosureGroup(isExpanded: $expanded) {
            VStack(alignment: .leading, spacing: AeroricSpace.s) {
                ForEach(Array(check.items.enumerated()), id: \.offset) { _, item in
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(item.label)：\(item.summary)")
                            .font(.system(size: AeroricType.caption, weight: .medium))
                            .foregroundStyle(item.state == "passed" ? AeroricColor.textSecondary : AeroricColor.danger)
                        if let facts = LiveAutoCheck.facts(item) {
                            Text(facts)
                                .font(.system(size: AeroricType.caption))
                                .foregroundStyle(AeroricColor.textTertiary)
                                .monospacedDigit()
                        }
                        ForEach(Array(item.failures.enumerated()), id: \.offset) { _, failure in
                            Text(failure)
                                .font(.system(size: AeroricType.caption, design: .monospaced))
                                .lineLimit(3)
                                .textSelection(.enabled)
                        }
                        if item.state != "passed", item.failures.isEmpty, !item.outputTail.isEmpty {
                            ScrollView {
                                Text(item.outputTail)
                                    .font(.system(size: AeroricType.caption, design: .monospaced))
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .textSelection(.enabled)
                            }
                            .scrollIndicators(.hidden)
                            .frame(maxHeight: 160)
                        }
                    }
                }
                if !stale, let report = check.failureReport {
                    Button("把失败发给 Agent") { onSendFailures(report) }
                        .controlSize(.small)
                        .accessibilityIdentifier("session.live.auto-check.send")
                }
            }
            .padding(.top, AeroricSpace.xs)
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Label(stale ? "\(check.title)（之后又有改动，结果已过时）"
                      : check.incomplete ? "\(check.title)（结果可能不完整）" : check.title,
                      systemImage: icon)
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(tint)
                if let note = check.note {
                    Text(note)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .accessibilityIdentifier("session.live.auto-check.note")
                }
            }
        }
        .disabled(check.items.isEmpty)
        .padding(.horizontal, AeroricSpace.l)
        .accessibilityIdentifier("session.live.auto-check")
    }
}

/// A05: per-project switch for the checks, shown beside the turn's changes.
struct LiveAutoCheckMenu: View {
    let selection: LiveAutoCheckSelection
    let onChange: (LiveAutoCheckSelection) -> Void

    var body: some View {
        Menu {
            Toggle("改动后运行测试", isOn: Binding(get: { selection.tests }, set: { value in
                onChange(LiveAutoCheckSelection(tests: value, diagnostics: selection.diagnostics))
            }))
            Toggle("改动后运行诊断（cargo check / tsc / ruff）", isOn: Binding(get: { selection.diagnostics }, set: { value in
                onChange(LiveAutoCheckSelection(tests: selection.tests, diagnostics: value))
            }))
            Text("对这个项目生效；不会自动让 Agent 修复")
        } label: {
            Label(selection.isOn ? "自动检查：开" : "自动检查：关", systemImage: "checklist")
                .font(.system(size: AeroricType.caption))
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .accessibilityIdentifier("session.live.auto-check.menu")
    }
}
