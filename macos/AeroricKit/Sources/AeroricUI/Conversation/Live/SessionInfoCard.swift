import AeroricProtocol
import SwiftUI

public extension Notification.Name {
    /// 2026-12-08: show a session's live browser or desktop picture
    /// (`taskID`, `tool`: `browser` | `computer`).
    static let aeroricShowTool = Notification.Name("aeroric.showTool")
}

/// 会话信息 (2026-12-08): a card floating over the conversation's top right
/// corner, closed until asked for. Who is working, how full its context is,
/// where it works; the rest folds away.
struct SessionInfoCard: View {
    let state: LiveSessionState?
    let model: LiveSessionModel?
    let facts: LiveSessionFacts
    let mood: SpriteMood
    let taskID: String
    let onClose: () -> Void

    static let width: CGFloat = 300
    private static let dateFormat: Date.FormatStyle = .dateTime.month().day().hour().minute()
    private var kind: SpriteKind { SpriteKind(agent: facts.agent) }

    var body: some View {
        let shape = AeroricRadius.shape(AeroricRadius.xl)
        VStack(alignment: .leading, spacing: 0) {
            header
            // As tall as its content; it scrolls only when the window is short.
            ViewThatFits(in: .vertical) {
                sections
                ScrollView { sections }.scrollIndicators(.hidden)
            }
        }
        .frame(width: Self.width)
        .fixedSize(horizontal: true, vertical: false)
        .background(AeroricColor.canvas, in: shape)
        .clipShape(shape)
        .overlay { shape.strokeBorder(AeroricColor.separator2, lineWidth: 1) }
        .aeroricElevation(.floating, in: shape)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("session.info")
    }

    private var sections: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            contextMeter
            environment
            planSection
            subagentSection
            tools
            more
        }
        .padding(AeroricSpace.l)
    }

    private var header: some View {
        HStack(spacing: AeroricSpace.l) {
            Sprite(kind, mood, size: 46, lively: true)
            VStack(alignment: .leading, spacing: 2) {
                Text(AgentGlyph.displayName(for: facts.agent)).font(.system(size: AeroricType.headline, weight: .semibold))
                Text(facts.configurationTitle ?? kind.name)
                    .font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textSecondary).lineLimit(1)
            }
            Spacer(minLength: 0)
            Button(action: onClose) {
                Image(systemName: "xmark").font(.system(size: 10, weight: .bold))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .frame(width: 22, height: 22)
                    .background(AeroricColor.hover, in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("收起会话信息")
            .accessibilityIdentifier("session.info.close")
        }
        .padding(AeroricSpace.l)
        .background(LinearGradient(colors: [kind.tint.color.opacity(0.24), kind.tint.color.opacity(0.04)],
                                   startPoint: .topLeading, endPoint: .bottomTrailing))
    }

    /// Filled share of the model's window; nil until both numbers are known.
    static func contextShare(used: UInt64?, limit: UInt64?) -> Double? {
        guard let used, let limit, limit > 0 else { return nil }
        return min(1, Double(used) / Double(limit))
    }

    @ViewBuilder private var contextMeter: some View {
        let used = model?.usage.contextUsed ?? state?.contextUsed
        let limit = model?.usage.contextLimit ?? state?.contextLimit
        if let share = Self.contextShare(used: used, limit: limit), let used, let limit {
            VStack(alignment: .leading, spacing: AeroricSpace.s) {
                HStack(spacing: AeroricSpace.m) {
                    GlyphIcon(.context, size: 16)
                    Text("上下文").font(.system(size: AeroricType.secondary, weight: .semibold))
                    Spacer()
                    Text("\(Int((share * 100).rounded()))%")
                        .font(.system(size: AeroricType.secondary, weight: .semibold).monospacedDigit())
                        .foregroundStyle(share > 0.85 ? AeroricColor.danger : share > 0.65 ? AeroricHue.amber : AeroricHue.jade)
                }
                GeometryReader { bar in
                    Capsule().fill(AeroricColor.layer2)
                        .overlay(alignment: .leading) {
                            Capsule()
                                .fill(LinearGradient(colors: [AeroricHue.jade, AeroricHue.sky, AeroricHue.iris, AeroricHue.coral],
                                                     startPoint: .leading, endPoint: .trailing))
                                .frame(width: bar.size.width)
                                .mask(alignment: .leading) { Capsule().frame(width: max(6, bar.size.width * share)) }
                        }
                }
                .frame(height: 6)
            }
            .help("\(used.formatted()) / \(limit.formatted()) tokens")
            .accessibilityElement(children: .combine)
        }
    }

    private var environment: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            let config = model?.config
            let effort = config?.effort ?? state?.effort
            fact(.thought, [config?.model ?? state?.model, effort.map(ComposerPickerOptions.effortTitle)]
                .compactMap { $0 }.joined(separator: " · "), help: "模型 · 推理强度")
            if let help = facts.downgradeHelp { fact(.info, help, help: "降级") }
            fact(.tool, (config?.permission ?? state?.permission).map(ComposerPickerOptions.permissionTitle) ?? "", help: "权限")
            fact(.files, facts.workingDirectory.map { ($0 as NSString).lastPathComponent } ?? "",
                 help: facts.workingDirectory ?? "工作目录")
            if let branch = facts.branch { fact(.git, branch, help: "分支") }
            Button {
                NotificationCenter.default.post(name: .aeroricShowChanges, object: nil, userInfo: ["taskID": taskID])
            } label: {
                HStack(spacing: AeroricSpace.l) {
                    GlyphIcon(.changes, size: 16)
                    if let added = facts.additions, let removed = facts.deletions {
                        Text("+\(added)").foregroundStyle(AeroricColor.success)
                        Text("−\(removed)").foregroundStyle(AeroricColor.danger)
                    } else {
                        Text("改动")
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right").font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(AeroricColor.textTertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("看改动")
        }
        .font(.system(size: AeroricType.secondary))
        .padding(.vertical, AeroricSpace.xs)
    }

    @ViewBuilder private func fact(_ glyph: AeroricGlyph, _ value: String, help: String) -> some View {
        if !value.isEmpty {
            HStack(spacing: AeroricSpace.l) {
                GlyphIcon(glyph, size: 16)
                Text(value).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                Spacer(minLength: 0)
            }
            .help(help)
        }
    }

    @ViewBuilder private var planSection: some View {
        let plan = model?.plan ?? state?.plan ?? []
        if !plan.isEmpty {
            let done = plan.filter { $0.status == "completed" }.count
            PanelFold(.progress, "计划", key: "info.plan", badge: "\(done)/\(plan.count)") {
                ForEach(Array(plan.enumerated()), id: \.offset) { _, entry in
                    Label {
                        Text(entry.text).strikethrough(entry.status == "completed")
                            .foregroundStyle(entry.status == "completed" ? AeroricColor.textTertiary : AeroricColor.text)
                    } icon: {
                        Image(systemName: entry.status == "completed" ? "checkmark.circle.fill"
                              : entry.status == "inProgress" ? "circle.dotted" : "circle")
                            .foregroundStyle(entry.status == "completed" ? AeroricColor.success
                                             : entry.status == "inProgress" ? AeroricHue.sky : AeroricColor.textTertiary)
                    }
                    .font(.system(size: AeroricType.caption))
                }
            }
        }
    }

    /// 2026-11-07: background commands are listed apart from subagents.
    @ViewBuilder private var subagentSection: some View {
        let all = model?.subagents ?? []
        let commands = all.filter(\.isBackgroundCommand)
        let agents = all.filter { !$0.isBackgroundCommand }
        if !commands.isEmpty {
            PanelFold(.command, "后台命令", key: "info.commands", badge: "\(commands.count)") { taskRows(commands) }
        }
        if !agents.isEmpty {
            PanelFold(.crew, "子 Agent", key: "info.agents", badge: "\(agents.count)") { taskRows(agents) }
        }
    }

    private func taskRows(_ tasks: [LiveSubagent]) -> some View {
        ForEach(tasks, id: \.id) { agent in
            HStack(spacing: AeroricSpace.m) {
                StatusDot(agent.status == "running" ? .running : agent.status == "failed" ? .failed : .done, label: agent.status)
                Text(agent.shownTitle).lineLimit(1)
                Spacer(minLength: 0)
            }
            .font(.system(size: AeroricType.caption))
            .help(agent.detail ?? agent.shownTitle)
        }
    }

    /// The live pictures moved here from the right sidebar; the switches are
    /// in 设置 › 浏览器与电脑.
    private var tools: some View {
        HStack(spacing: AeroricSpace.m) {
            tool(.web, "浏览器", "browser")
            tool(.desktop, "电脑", "computer")
        }
    }

    private func tool(_ glyph: AeroricGlyph, _ title: String, _ tool: String) -> some View {
        Button {
            NotificationCenter.default.post(name: .aeroricShowTool, object: nil, userInfo: ["taskID": taskID, "tool": tool])
        } label: {
            HStack(spacing: AeroricSpace.s) { GlyphIcon(glyph, size: 16); Text(title) }
                .font(.system(size: AeroricType.secondary, weight: .medium))
                .frame(maxWidth: .infinity)
                .frame(height: 32)
                .background(glyph.tint.opacity(0.1), in: AeroricRadius.shape(AeroricRadius.m))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("看 Agent 的\(title)画面和操作记录")
        .accessibilityIdentifier("session.info.\(tool)")
    }

    private var more: some View {
        PanelFold(.info, "更多", key: "info.more", startsOpen: false) {
            VStack(alignment: .leading, spacing: AeroricSpace.m) {
                if !facts.linkedFolders.isEmpty {
                    // Q3-a: what this harness gets from the project's linked folders.
                    row("关联文件夹", LinkedFolderReach.text(count: facts.linkedFolders.count, agent: facts.agent))
                }
                row("开始", facts.startedAt?.formatted(Self.dateFormat) ?? "—")
                HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.s) {
                    // 目检 1209a: on one line, its middle elided; the button copies it whole.
                    row("会话 id", state?.sessionId ?? "—", lines: 1)
                        .font(.system(size: AeroricType.caption, design: .monospaced))
                    if let id = state?.sessionId { CopyGlyphButton(text: id) }
                }
                SessionSkillsSection(taskID: taskID)
                // C8: what this launch could call.
                if let family = state?.family {
                    // H1: through which surfaces it uses Aeroric.
                    SessionSurfacesSection(taskID: taskID)
                    SessionToolsSection(taskID: taskID, family: family)
                }
            }
            .font(.system(size: AeroricType.caption))
        }
    }

    private func row(_ label: String, _ value: String, lines: Int = 2) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.s) {
            Text(label).foregroundStyle(AeroricColor.textTertiary).frame(width: 60, alignment: .leading)
            Text(value).lineLimit(lines).truncationMode(.middle).textSelection(.enabled)
        }
    }
}
