import SwiftUI
import AeroricProtocol

/// B4-1: what the progress page knows about a task's review loop.
public struct ReviewPanelModel: Equatable, Sendable {
    /// nil for a task that is never reviewed (a reviewer, a side branch).
    public var settings: LiveReviewSettings?
    public var candidates: [LiveReviewerCandidate]
    /// 2026-11-22: the project's Agent configurations that could review.
    public var configurations: [LiveReviewerConfiguration] = []
    /// Whom `auto` picks now; nil when no harness can review.
    public var auto: LiveReviewerCandidate?
    public var card: LiveReviewCard?
    /// This task reviews that one.
    public var reviewOf: String?
    /// E4: the review rules in force for the task's project.
    public var rules: LiveReviewRules?

    public init(settings: LiveReviewSettings?, candidates: [LiveReviewerCandidate] = [],
                auto: LiveReviewerCandidate? = nil, card: LiveReviewCard? = nil, reviewOf: String? = nil) {
        self.settings = settings
        self.candidates = candidates
        self.auto = auto
        self.card = card
        self.reviewOf = reviewOf
    }

    /// The reviewer picker's closed title.
    public var reviewerTitle: String {
        switch settings?.reviewer ?? .auto {
        case .auto:
            guard let auto else { return "自动 · 本机没有可用的审查者" }
            return "自动 · \(auto.label)\(auto.sameFamily ? "（同族）" : "")"
        case let .named(agent, configID?, model):
            guard let config = configurations.first(where: { $0.agentConfigId == configID && $0.agent == agent }) else {
                return "配置 \(configID) · 现在不能用"
            }
            let title = "\(config.title) · \(AgentGlyph.displayName(for: config.agent))"
            return model.map { "\(title) · \($0)" } ?? title
        case let .named(agent, nil, model):
            let label = candidates.first { $0.agent == agent }?.label ?? agent
            return model.map { "\(label) · \($0)" } ?? label
        }
    }

    /// 目检 1208a: the card's 先别自动发 as a setting that is always there:
    /// while the loop is on, or while it is held (a requested review).
    public var showsAutoSend: Bool {
        guard let settings else { return false }
        return settings.enabled || settings.paused
    }

    public static let loopHelp = "打开后，每个改了文件的回合结束时，由另一族的 Agent 只读审查改动；会用你的账号调用模型"
    public static let autoSendHelp = "打开时，有阻断意见的一轮直接发回这个会话；关掉后先停在审查卡上，由你决定是否发出。没有阻断意见算通过，不发回"

    /// E2 (2026-11-26): what turning the fact check on does.
    public static let factCheckHelp = "打开后，有阻断意见的审查轮在发给写代码的会话之前，先用记忆“整理设置”里的分析模型对照改动核查一遍："
        + "只删两种意见：引用的代码不在这次改动里，或改动里有一行字面上直接驳倒它。"
        + "并发、内存安全、声明一致、行为或兼容性变化、未使用的参数、安全类，以及上一轮提过的意见一律不删。"
        + "删掉的意见留在审查卡上，可以逐条看依据。"

    /// 2026-11-22: a configuration's entry in the picker.
    /// 目检 1210i: two configurations may share a name (a Magpie for Codex
    /// and one for Claude Code), so the Harness is always named.
    public static func configurationTitle(_ config: LiveReviewerConfiguration) -> String {
        let title = "\(config.title) · \(AgentGlyph.displayName(for: config.agent))"
        return config.sameFamily ? "\(title)（同族）" : title
    }

    /// 目检 1211h: the picker listed every configuration twice (once per
    /// Harness) and reached the window's bottom edge. Configurations are
    /// grouped under their Harness instead, other family first; inside a
    /// group the entry is the configuration's own name.
    public static func configurationGroups(_ configs: [LiveReviewerConfiguration])
        -> [(title: String, configs: [LiveReviewerConfiguration])] {
        var order: [String] = []
        var groups: [String: [LiveReviewerConfiguration]] = [:]
        for config in configs {
            if groups[config.agent] == nil { order.append(config.agent) }
            groups[config.agent, default: []].append(config)
        }
        return order
            .sorted { (groups[$0]?.first?.sameFamily == true ? 1 : 0) < (groups[$1]?.first?.sameFamily == true ? 1 : 0) }
            .map { agent in
                let list = groups[agent] ?? []
                let name = AgentGlyph.displayName(for: agent)
                return (list.first?.sameFamily == true ? "\(name)（同族）的 Agent 配置" : "\(name) 的 Agent 配置", list)
            }
    }

    /// 2026-11-22: picking a configuration (and one of its models; its
    /// first when none is named).
    public static func choice(_ config: LiveReviewerConfiguration, model: String? = nil) -> LiveReviewerChoice {
        .named(agent: config.agent, configID: config.agentConfigId, model: model ?? config.models.first)
    }

    /// The picked configuration is gone or blocked: the next review fails.
    public var reviewerUnavailable: Bool {
        guard case let .named(agent, configID?, _) = settings?.reviewer ?? .auto else { return false }
        return !configurations.contains { $0.agentConfigId == configID && $0.agent == agent }
    }

    /// E4: "审查规则 · 内置 9 条 · 项目 2 条（关了 1 条内置）".
    public var rulesTitle: String? {
        guard let rules else { return nil }
        let builtin = rules.rules.filter { $0.source == "builtin" }
        let on = builtin.filter { !$0.disabled }.count
        let project = rules.rules.count - builtin.count
        var title = "审查规则 · 内置 \(on) 条"
        if project > 0 { title += " · 项目 \(project) 条" }
        if on < builtin.count { title += "（关了 \(builtin.count - on) 条内置）" }
        return title
    }

    /// E4: where the project's own rules come from.
    public var rulesHint: String? {
        guard let rules else { return nil }
        switch rules.state {
        case "missing": return "项目可以在 \(rules.file) 里加规则、关掉或替换内置规则"
        case "loaded": return "项目规则来自 \(rules.file)；审查时按改动前的版本"
        case "invalid": return "规则文件读不懂，只用了内置规则：\(rules.error ?? rules.file)"
        case "unavailable": return "远程项目读不到规则文件，只用内置规则"
        default: return nil
        }
    }

    /// E4: one rule, e.g. "rust · 重要 · *.rs" or "money · 阻断 · src/billing/**（项目）".
    public static func ruleLine(_ rule: LiveReviewRules.Rule) -> String {
        var line = "\(rule.id) · \(ReviewText.severity(rule.severity).0) · \(rule.paths.joined(separator: ", "))"
        if rule.source == "project" { line += "（项目）" }
        if rule.disabled { line += "（已关闭）" }
        return line
    }

    /// One line under the picker.
    public var reviewerHint: String {
        if reviewerUnavailable {
            return "这个配置不在本项目能用的配置里，下一次审查会失败；换一个"
        }
        if case .auto = settings?.reviewer ?? .auto, auto?.sameFamily == true {
            return "本机只有同族可用；只读、只看 diff"
        }
        return "与当前会话不同族时更有效；只读、只看 diff"
    }
}

public enum ReviewPanelAction: Equatable, Sendable {
    case setEnabled(Bool)
    /// 目检 1208a: off is the card's 之后先别自动发.
    case setAutoSend(Bool)
    /// E2 (2026-11-26): the fact check of blocking findings.
    case setFactCheck(Bool)
    case pick(LiveReviewerChoice)
    case request
    case open(String)
}

struct ReviewPanelSection: View {
    let model: ReviewPanelModel
    let onAction: (ReviewPanelAction) -> Void
    @State private var showsRules = false

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            PanelLead(title: "审查")
            if let parent = model.reviewOf {
                Button { onAction(.open(parent)) } label: {
                    CheckpointRow(symbol: "eye", text: "这是一个审查会话，只读") {
                        Text("打开被审的会话")
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.accent)
                            .fixedSize()
                    }
                }
                .buttonStyle(.plain)
            } else if let settings = model.settings {
                switchRow("审查回环", symbol: "eye.trianglebadge.exclamationmark", isOn: settings.enabled,
                          help: ReviewPanelModel.loopHelp, id: "progress.review.toggle") { .setEnabled($0) }
                if model.showsAutoSend {
                    switchRow("阻断意见自动发回", symbol: "paperplane", isOn: !settings.paused,
                              help: ReviewPanelModel.autoSendHelp, id: "progress.review.auto-send") { .setAutoSend($0) }
                }
                if settings.enabled {
                    switchRow("核查意见", symbol: "checkmark.shield", isOn: settings.factCheck,
                              help: ReviewPanelModel.factCheckHelp, id: "progress.review.fact-check") { .setFactCheck($0) }
                }
                HStack(spacing: AeroricSpace.m) {
                    CapsulePicker(title: model.reviewerTitle, systemImage: "person.crop.circle.badge.checkmark") {
                        Button("自动（优先不同族）") { onAction(.pick(.auto)) }
                        if !model.candidates.isEmpty { Divider() }
                        ForEach(model.candidates, id: \.agent) { candidate in
                            Button(candidate.sameFamily ? "\(candidate.label)（同族）" : candidate.label) {
                                onAction(.pick(.named(agent: candidate.agent)))
                            }
                        }
                        // 2026-11-22: an Agent configuration, and its model.
                        if !model.configurations.isEmpty {
                            Divider()
                            ForEach(ReviewPanelModel.configurationGroups(model.configurations), id: \.title) { group in
                                Menu(group.title) {
                                    ForEach(group.configs, id: \.agentConfigId) { config in
                                        if config.models.count > 1 {
                                            Menu(config.title) {
                                                ForEach(config.models, id: \.self) { name in
                                                    Button(name) {
                                                        onAction(.pick(ReviewPanelModel.choice(config, model: name)))
                                                    }
                                                }
                                            }
                                        } else {
                                            Button(config.title) { onAction(.pick(ReviewPanelModel.choice(config))) }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    .help(model.reviewerHint)
                    .accessibilityIdentifier("progress.review.reviewer")
                    Spacer(minLength: 0)
                    Button("请人审查") { onAction(.request) }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                        .disabled(model.card?.isOpen == true)
                        .help("现在审查上一个改了文件的回合")
                        .accessibilityIdentifier("progress.review.request")
                }
                // 2026-12-08: only what needs acting on; the rest is the picker's help.
                if model.reviewerUnavailable {
                    Text(model.reviewerHint)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.warning)
                        .lineLimit(2)
                }
                if let title = model.rulesTitle, let rules = model.rules {
                    Button { showsRules.toggle() } label: {
                        HStack(spacing: AeroricSpace.xs) {
                            Image(systemName: "list.bullet.rectangle")
                            Text(title).lineLimit(1).truncationMode(.tail)
                            Image(systemName: showsRules ? "chevron.down" : "chevron.right")
                                .font(.system(size: AeroricType.caption - 2))
                        }
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(rules.state == "invalid" ? AeroricColor.warning : AeroricColor.textSecondary)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help("按文件路径匹配的审查规则；只有命中改动文件的规则会交给审查者")
                    .accessibilityIdentifier("progress.review.rules")
                    if showsRules {
                        // 1211 (user): one rule per row — name and severity
                        // on top, the files it covers below in small mono —
                        // instead of a wall of "id · 级别 · globs" lines.
                        VStack(alignment: .leading, spacing: AeroricSpace.s) {
                            if let hint = model.rulesHint {
                                Text(hint)
                                    .font(.system(size: AeroricType.caption))
                                    .foregroundStyle(rules.state == "invalid" ? AeroricColor.warning : AeroricColor.textTertiary)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .textSelection(.enabled)
                            }
                            VStack(alignment: .leading, spacing: 0) {
                                ForEach(Array(rules.rules.enumerated()), id: \.element.id) { index, rule in
                                    if index > 0 { HairlineDivider() }
                                    ruleRow(rule)
                                }
                            }
                            .padding(.horizontal, AeroricSpace.m)
                            .background(AeroricColor.layer2.opacity(0.5),
                                        in: RoundedRectangle(cornerRadius: AeroricRadius.s, style: .continuous))
                        }
                    }
                }
                if let card = model.card {
                    Button {
                        if let reviewer = card.reviewerTaskId { onAction(.open(reviewer)) }
                    } label: {
                        CheckpointRow(symbol: "eye", text: ReviewText.summary(card),
                                      highlight: card.needsUser ? AeroricColor.warning : nil) {
                            if card.reviewerTaskId != nil {
                                Image(systemName: "chevron.right")
                                    .font(.system(size: AeroricType.caption))
                                    .foregroundStyle(AeroricColor.textTertiary)
                            }
                        }
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    private func ruleRow(_ rule: LiveReviewRules.Rule) -> some View {
        let (label, tint) = ReviewText.severity(rule.severity)
        return VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: AeroricSpace.xs) {
                Text(rule.id)
                    .font(.system(size: AeroricType.caption, weight: .medium))
                    .strikethrough(rule.disabled)
                    .foregroundStyle(rule.disabled ? AeroricColor.textTertiary : AeroricColor.text)
                    .lineLimit(1)
                if rule.source == "project" {
                    Text("项目").font(.system(size: AeroricType.caption - 1)).foregroundStyle(AeroricColor.textTertiary)
                }
                Spacer(minLength: AeroricSpace.xs)
                Text(rule.disabled ? "已关闭" : label)
                    .font(.system(size: AeroricType.caption - 1, weight: .medium))
                    .foregroundStyle(rule.disabled ? AeroricColor.textTertiary : tint)
                    .padding(.horizontal, 6)
                    .frame(height: 16)
                    .background((rule.disabled ? AeroricColor.layer2 : tint.opacity(0.14)), in: Capsule(style: .continuous))
            }
            Text(rule.paths.joined(separator: "  "))
                .font(AeroricType.mono(AeroricType.caption - 1))
                .foregroundStyle(AeroricColor.textTertiary)
                .lineLimit(1)
                .truncationMode(.tail)
        }
        .padding(.vertical, AeroricSpace.xs + 1)
        .help("\(ReviewPanelModel.ruleLine(rule))\n\(rule.text)")
        .accessibilityElement(children: .combine)
    }

    private func switchRow(_ title: String, symbol: String, isOn: Bool, help: String, id: String,
                           action: @escaping (Bool) -> ReviewPanelAction) -> some View {
        HStack(spacing: AeroricSpace.m) {
            Image(systemName: symbol)
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.textSecondary)
                .frame(width: 16)
            Text(title)
                .font(.system(size: AeroricType.secondary))
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            Toggle(title, isOn: Binding(get: { isOn }, set: { onAction(action($0)) }))
                .toggleStyle(.switch)
                .controlSize(.mini)
                .labelsHidden()
                .accessibilityIdentifier(id)
        }
        .padding(.horizontal, AeroricSpace.l)
        .frame(height: 30)
        .background(Capsule(style: .continuous).fill(AeroricColor.layer2))
        .help(help)
    }
}
