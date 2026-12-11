import SwiftUI
import AeroricProtocol

/// B4-2: one delegation in the timeline — who it went to under which
/// contract, its state, the result once it is back, each criterion's check,
/// and what the user can do next. Rows are capsules; nothing wraps.
struct DelegationCard: View {
    let card: LiveDelegationCard
    let onOpen: (String) -> Void
    let onSend: () -> Void
    let onStop: () -> Void
    let onRedo: (String) -> Void
    var onAck: () -> Void = {}
    /// Review 2026-11-23 (1123b): settle a criterion by hand from the card
    /// (`id`, `"passed"` or `"failed"`), without opening the child.
    var onSettle: (_ id: String, _ state: String) -> Void = { _, _ in }
    /// M1 (2026-12-04): open one of the child's deliverables whole.
    var onOpenArtifact: (LiveArtifactRef) -> Void = { _ in }
    /// M2 (2026-12-04): what the child was handed or found from memory, and
    /// showing one item on the memory page.
    var loadMemoryUses: () async -> [LiveMemoryUse] = { [] }
    var onOpenMemory: (LiveMemoryItem) -> Void = { _ in }
    @State private var memoryShown = false
    @State private var memoryUses: [LiveMemoryUse]?
    @State private var expanded = false
    @State private var redoing = false
    @State private var note = ""

    // B3-4: counts, sizes and times that change keep their width.
    var body: some View { bodyContent.monospacedDigit() }

    /// M2: the child's 这次用到的记忆; a row opens the item on the memory page.
    @ViewBuilder private var memoryList: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            Text(MemoryUsesText.header(memoryUses?.count ?? card.memoryUses))
                .font(.system(size: AeroricType.caption, weight: .medium))
                .foregroundStyle(AeroricColor.textSecondary)
            if let uses = memoryUses {
                if uses.isEmpty {
                    Text(MemoryUsesText.empty)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textSecondary)
                }
                ForEach(uses) { use in
                    Button {
                        memoryShown = false
                        onOpenMemory(use.item)
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(use.item.text)
                                .font(.system(size: AeroricType.secondary))
                                .foregroundStyle(AeroricColor.text)
                                .lineLimit(2)
                                .multilineTextAlignment(.leading)
                            Text([MemoryUsesText.kinds(use.kinds), MemoryUsesText.scope(use.item),
                                  MemoryUsesText.state(use.item)].compactMap { $0 }.joined(separator: " · "))
                                .font(.system(size: AeroricType.caption))
                                .foregroundStyle(AeroricColor.textTertiary)
                                .lineLimit(1)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help("到记忆页修订或撤回")
                    .accessibilityIdentifier("delegation.memory.\(use.item.id)")
                }
            } else {
                ProgressView().controlSize(.small)
            }
        }
        .padding(AeroricSpace.l)
        .frame(width: 320, alignment: .leading)
    }

    @ViewBuilder private var bodyContent: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            HStack(spacing: AeroricSpace.m) {
                Image(systemName: "person.2").foregroundStyle(AeroricColor.textSecondary)
                Text(DelegationText.title(card))
                    .font(.system(size: AeroricType.body, weight: .medium))
                    .lineLimit(1)
                    .fixedSize()
                Text(DelegationText.contract(card))
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
                let (label, tint) = DelegationText.state(card)
                CheckpointBadge(text: label, tint: tint)
            }
            Text(card.contract.instruction)
                .font(.system(size: AeroricType.secondary))
                .lineLimit(1)
                .truncationMode(.tail)
                .help(card.contract.instruction)
            if let result = card.result {
                Button { expanded.toggle() } label: {
                    HStack(spacing: AeroricSpace.m) {
                        Text("结论")
                            .font(.system(size: AeroricType.caption, weight: .medium))
                            .foregroundStyle(AeroricColor.textSecondary)
                            .fixedSize()
                        Text(DelegationText.firstLine(result))
                            .font(.system(size: AeroricType.secondary))
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Image(systemName: expanded ? "chevron.up" : "chevron.down")
                            .font(.system(size: 10))
                            .foregroundStyle(AeroricColor.textSecondary)
                    }
                    .padding(.horizontal, AeroricSpace.l)
                    .frame(height: 30)
                    .background(Capsule(style: .continuous).fill(AeroricColor.layer2))
                    .contentShape(Capsule(style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("delegation.result")
                if expanded {
                    Text(result)
                        .font(.system(size: AeroricType.caption))
                        .textSelection(.enabled)
                        .padding(.horizontal, AeroricSpace.l)
                }
            }
            ForEach(card.acceptance, id: \.id) { item in
                HStack(spacing: AeroricSpace.m) {
                    let (word, tint) = DelegationText.acceptance(item)
                    CheckpointBadge(text: word, tint: tint)
                    Text(item.text)
                        .font(.system(size: AeroricType.secondary))
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    // B3: what the verdict rests on.
                    if let basis = DelegationText.basis(item) {
                        Text(basis)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .lineLimit(1)
                            .fixedSize()
                            .help(DelegationText.basisDetail(item))
                            .accessibilityIdentifier("delegation.acceptance.basis.\(item.id)")
                    }
                    if DelegationText.canSettle(card, item) {
                        Button("通过") { onSettle(item.id, "passed") }
                            .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                            .fixedSize()
                            .help("你核对过了，把这条验收标成通过")
                            .accessibilityIdentifier("delegation.acceptance.pass.\(item.id)")
                        Button("未通过") { onSettle(item.id, "failed") }
                            .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                            .fixedSize()
                            .help("把这条验收标成未通过")
                            .accessibilityIdentifier("delegation.acceptance.fail.\(item.id)")
                    }
                }
                .padding(.horizontal, AeroricSpace.l)
                .frame(height: 30)
                .background(Capsule(style: .continuous).fill(AeroricColor.layer2))
            }
            if let probes = BoardText.probes(card.probes) {
                HStack(spacing: AeroricSpace.m) {
                    Image(systemName: "exclamationmark.triangle")
                        .foregroundStyle(AeroricColor.warning)
                    Text(probes)
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(AeroricColor.warning)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .help(probes)
                    Button("知道了", action: onAck)
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                        .accessibilityIdentifier("delegation.probes.ack")
                }
                .padding(.horizontal, AeroricSpace.l)
                .frame(height: 30)
                .background(Capsule(style: .continuous).fill(AeroricColor.warning.opacity(0.12)))
                .accessibilityIdentifier("delegation.probes")
            }
            if let note = DelegationText.footnote(card) {
                Text(note)
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .help(note)
            }
            if (!card.artifacts.isEmpty || card.memoryUses > 0) && card.childTaskId != nil {
                HStack(spacing: AeroricSpace.s) {
                    if !card.artifacts.isEmpty {
                        Text("交付")
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textSecondary)
                    }
                    ForEach(card.artifacts.prefix(DelegationText.shownDeliverables), id: \.artifactId) { ref in
                        Button(DelegationText.chip(ref)) { onOpenArtifact(ref) }
                            .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                            .lineLimit(1)
                            .help("打开 \(ref.path) 的第 \(ref.version) 版")
                            .accessibilityIdentifier("delegation.artifact.\(ref.artifactId)")
                    }
                    if card.artifacts.count > DelegationText.shownDeliverables {
                        Text("等 \(card.artifacts.count) 个，见子会话的进度页")
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .lineLimit(1)
                    }
                    if let used = MemoryUsesText.count(card.memoryUses) {
                        Spacer(minLength: 0)
                        Button(used) {
                            memoryShown.toggle()
                            if memoryShown { Task { memoryUses = await loadMemoryUses() } }
                        }
                        .buttonStyle(.plain)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.accent)
                        .fixedSize()
                        .help("子会话开场带入、附在消息前或自己查到的记忆")
                        .accessibilityIdentifier("delegation.memory")
                        .popover(isPresented: $memoryShown, arrowEdge: .bottom) { memoryList }
                    }
                }
            }
            if redoing {
                HStack(spacing: AeroricSpace.m) {
                    CapsuleField(placeholder: "要它补什么（可留空）", text: $note)
                        .accessibilityIdentifier("delegation.redo.note")
                    Button("退回") {
                        onRedo(note)
                        note = ""
                        redoing = false
                    }
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                    .fixedSize()
                    .accessibilityIdentifier("delegation.redo.confirm")
                    Button("取消") { redoing = false }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                }
            }
            HStack(spacing: AeroricSpace.m) {
                if card.canSend && (card.origin == "user" || card.returnDelivery != nil) {
                    // A1: a result that did not arrive (or nobody knows) can go again.
                    Button(card.returnDelivery == nil ? "发给主会话" : "再发一次", action: onSend)
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                        .fixedSize()
                        .accessibilityIdentifier("delegation.send")
                }
                if !card.isOpen && card.childTaskId != nil && !redoing {
                    Button("退回重做") { redoing = true }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                        .accessibilityIdentifier("delegation.redo")
                }
                if card.isOpen {
                    Button("停止", action: onStop)
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                        .accessibilityIdentifier("delegation.stop")
                }
                Spacer(minLength: 0)
                if let child = card.childTaskId, card.state != "starting" {
                    Button("打开子会话") { onOpen(child) }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                        .accessibilityIdentifier("delegation.open")
                }
            }
        }
        .padding(AeroricSpace.l)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(AeroricColor.layer1))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(AeroricColor.separator2, lineWidth: 0.5))
        // Review 2026-11-23 (1123c): a container, or the card's id replaces
        // every id inside it (the 通过 button read as `delegation.card`).
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("delegation.card")
    }
}

public enum DelegationText {
    /// H5: the two kinds of subagent in one list, each saying who manages it.
    public static let nativeGroup = "Harness 自己的子代理 · 由 Harness 管理，Aeroric 只能看"
    public static let delegatedGroup = "经 Aeroric 委派 · 由 Aeroric 管理"

    /// H5: "检索 · 进行中 · 读取 src/main.rs".
    public static func native(_ agent: LiveSubagent) -> String {
        var parts = [agent.shownTitle, nativeStatus(agent.status)]
        if agent.status == "running", let detail = agent.detail, !detail.isEmpty { parts.append(detail) }
        return parts.joined(separator: " · ")
    }

    public static func nativeStatus(_ status: String) -> String {
        switch status {
        case "running": return "进行中"
        case "completed": return "已完成"
        case "failed": return "失败"
        case "cancelled": return "已取消"
        default: return status
        }
    }

    /// "委派 · 调研员" or "委派".
    public static func title(_ card: LiveDelegationCard) -> String {
        card.roleName.map { "委派 · \($0)" } ?? "委派"
    }

    /// "Codex · 隔离 · 只读".
    public static func contract(_ card: LiveDelegationCard) -> String {
        var parts: [String] = []
        parts.append(card.harnessLabel.isEmpty ? "正在启动子会话" : card.harnessLabel)
        parts.append(mode(card.contract.contextMode ?? "brief"))
        parts.append(workspace(card.contract.workspace ?? "readOnly", permission: card.contract.permission ?? "plan"))
        if card.origin == "session" { parts.append("会话发起") }
        return parts.joined(separator: " · ")
    }

    public static func mode(_ mode: String) -> String {
        switch mode {
        case "fork": return "续做"
        case "isolated": return "隔离"
        default: return "交接清单"
        }
    }

    public static func workspace(_ workspace: String, permission: String) -> String {
        if workspace == "readOnly" || permission == "plan" { return "只读" }
        // R2-3b: writable in an isolated copy, or in the parent's directory.
        if workspace == "copy" { return "独立副本 · \(DelegationText.permission(permission))" }
        return "共享可写 · \(DelegationText.permission(permission))"
    }

    /// The card's badge: how it ended, then where its result stands (A1).
    public static func state(_ card: LiveDelegationCard) -> (String, Color) {
        let own: (String, Color)
        switch card.state {
        case "starting": own = ("启动中", AeroricColor.accent)
        case "running": own = ("进行中", AeroricColor.accent)
        case "checking": own = ("核对验收中", AeroricColor.accent)
        case "reported": own = ("已回报", AeroricColor.success)
        case "failed": own = ("失败", AeroricColor.danger)
        case "stopped": own = ("已停止", AeroricColor.textSecondary)
        case "overBudget": own = ("超出预算", AeroricColor.danger)
        case "interrupted": own = ("已中断", AeroricColor.warning)
        default: own = (card.state, AeroricColor.textSecondary)
        }
        // 目检 1210i: a green 已回报 beside a failed criterion read as done.
        if card.state == "reported", card.acceptance.contains(where: { $0.state == "failed" && !$0.stale }) {
            return ("已回报 · 验收未过", AeroricColor.warning)
        }
        guard !card.isOpen, let (word, tint) = delivery(card) else { return own }
        return ("\(own.0) · \(word)", card.state == "reported" ? tint : own.1)
    }

    /// A1: where the result stands on its way to the parent, read from the
    /// delivery it follows; nil while nothing was handed over.
    public static func delivery(_ card: LiveDelegationCard) -> (String, Color)? {
        guard let follow = card.returnDelivery else {
            guard card.sent else { return nil }
            // 2026-11-17: an expert's answer is not queued; the parent's
            // `ask_expert` call takes it, which is what `sent` records.
            if card.contract.role == "expert" { return ("主会话已取走", AeroricColor.success) }
            // Written before A1: it went, with no record to prove it arrived.
            return ("已发送（没有投递记录）", AeroricColor.textSecondary)
        }
        switch follow.state {
        case "waiting": return ("已入队", AeroricColor.accent)
        case "sending": return ("正在发送", AeroricColor.accent)
        case "accepted": return ("对方已收下", AeroricColor.accent)
        case "delivered": return ("已送达", AeroricColor.success)
        case "failed": return ("没送到", AeroricColor.danger)
        case "unknown": return ("结果不明", AeroricColor.warning)
        case "paused": return ("已暂停", AeroricColor.textSecondary)
        case "withdrawn": return ("已撤回", AeroricColor.textSecondary)
        default: return (follow.state, AeroricColor.textSecondary)
        }
    }

    /// A1: why the result did not arrive, or what to check, for the footnote.
    static func deliveryNote(_ card: LiveDelegationCard) -> String? {
        guard let follow = card.returnDelivery else { return nil }
        switch follow.state {
        case "failed": return "没送到：\(follow.reason ?? "原因不明")"
        case "unknown":
            let why = follow.reason.map { "（\($0)）" } ?? ""
            return "不知道主会话有没有收到\(why)，先去主会话核对再决定要不要再发"
        case "paused": return "主会话按了停止，结果还没发出"
        case "waiting": return "等主会话这一轮结束再发"
        default: return nil
        }
    }

    public static func acceptance(_ state: String) -> (String, Color) {
        switch state {
        case "passed": return ("通过", AeroricColor.success)
        case "failed": return ("未通过", AeroricColor.danger)
        default: return ("未核对", AeroricColor.textSecondary)
        }
    }

    /// B3: a pass whose files changed since is not shown as passed.
    public static func acceptance(_ item: LiveDelegationAcceptance) -> (String, Color) {
        if item.stale { return ("需要重新确认", AeroricColor.warning) }
        return acceptance(item.state)
    }

    /// Review 2026-11-23 (1123b): the card offers 通过 / 未通过 once the
    /// child has reported, for a criterion not passed or whose pass went
    /// stale — the same ones the child's 手动核销 lists.
    public static func canSettle(_ card: LiveDelegationCard, _ item: LiveDelegationAcceptance) -> Bool {
        guard card.childTaskId != nil, !card.isOpen else { return false }
        return item.state != "passed" || item.stale
    }

    /// B3: one short line on what the verdict rests on; nil while unchecked.
    public static func basis(_ item: LiveDelegationAcceptance) -> String? {
        guard item.state == "passed" || item.state == "failed" else { return nil }
        guard let first = item.evidence.first else { return "依据未记录" }
        switch first.kind {
        case "autoCheck": return first.turn.map { "依据：自动检查 · 第 \($0) 轮" } ?? "依据：自动检查"
        case "userConfirmation": return "依据：你确认的"
        default: return "依据：\(first.kind)"
        }
    }

    /// B3: the hover text: the basis, the files' version, and why it is stale.
    public static func basisDetail(_ item: LiveDelegationAcceptance) -> String {
        var lines: [String] = []
        if let basis = basis(item) { lines.append(basis) }
        if let revision = item.checkedRevision { lines.append("检查时的文件版本：\(revision.prefix(10))") }
        if item.stale { lines.append("之后有文件变了，这条结论不再算通过，需要重新检查或确认。") }
        return lines.joined(separator: "\n")
    }

    /// One line under the card: changes, evidence, rework, why it stopped.
    public static func footnote(_ card: LiveDelegationCard) -> String? {
        var parts: [String] = []
        if let note = deliveryNote(card) { parts.append(note) }
        if let error = card.error { parts.append(error) }
        if card.files > 0 { parts.append("改动 \(card.files) 个文件 +\(card.additions) −\(card.deletions)") }
        // M1: deliverables are buttons of their own; only named here when
        // there is no child to open them from.
        if card.childTaskId == nil, let delivered = deliverables(card) { parts.append(delivered) }
        if card.state == "reported" && !card.evidence { parts.append("没有可核对的证据") }
        if card.contract.acceptance.isEmpty && card.state == "reported" {
            parts.append("没有验收条款，建议继续拆分")
        }
        if card.reworks > 0 { parts.append("退回 \(card.reworks) 次") }
        if let tokens = card.tokens { parts.append("\(tokens) token") }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// M1: deliverables shown as buttons on the card.
    public static let shownDeliverables = 3

    /// M1: one deliverable's button, e.g. `report.md · 第 2 版`.
    public static func chip(_ ref: LiveArtifactRef) -> String { "\(ref.name) · 第 \(ref.version) 版" }

    /// B6: what the child delivered, by name and version.
    public static func deliverables(_ card: LiveDelegationCard) -> String? {
        switch card.artifacts.count {
        case 0: return nil
        case 1: return "交付 \(card.artifacts[0].name)（第 \(card.artifacts[0].version) 版）"
        case 2: return "交付 \(card.artifacts.map(\.name).joined(separator: "、"))"
        default:
            return "交付 \(card.artifacts.count) 个文件：\(card.artifacts.prefix(2).map(\.name).joined(separator: "、")) 等"
        }
    }

    static func firstLine(_ text: String) -> String {
        let line = text.split(whereSeparator: \.isNewline).first.map(String.init) ?? text
        return plain(line)
    }

    /// 目检 1211b: the folded line read `[notes.md](/Users/…)`; a link keeps
    /// its text and code marks go.
    static func plain(_ line: String) -> String {
        var out = line.replacingOccurrences(of: #"\[([^\]]*)\]\([^)]*\)"#, with: "$1", options: .regularExpression)
        out = out.replacingOccurrences(of: "`", with: "")
        out = out.replacingOccurrences(of: "**", with: "")
        return out
    }

    /// The progress page's one-line summary of a delegation.
    public static func summary(_ card: LiveDelegationCard) -> String {
        var parts = [title(card), state(card).0]
        if !card.acceptance.isEmpty { parts.append("验收 \(card.passedCount)/\(card.acceptance.count)") }
        return parts.joined(separator: " · ")
    }

    /// "#调研员 查一下 X" → ("调研员", "查一下 X"); nil for anything else.
    public static func hashCommand(_ text: String) -> (target: String, instruction: String)? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("#"), trimmed.count > 1, !trimmed.hasPrefix("##") else { return nil }
        let body = trimmed.dropFirst()
        guard let space = body.firstIndex(where: { $0 == " " || $0.isNewline }) else { return nil }
        let target = String(body[..<space])
        let instruction = body[space...].trimmingCharacters(in: .whitespacesAndNewlines)
        guard !target.isEmpty, !instruction.isEmpty else { return nil }
        return (target, instruction)
    }

    /// The harness a `#` target names, if it names one.
    public static func agent(for target: String) -> LiveDelegateAgent? {
        switch target.lowercased() {
        case "claude", "claude-code", "claudecode": return .named(agent: "claude")
        case "codex": return .named(agent: "codex")
        default: return nil
        }
    }

    /// The `#` suggestions while the composer holds "#…" with no space yet.
    public static func suggestions(_ text: String, roles: [LiveDelegationRole]) -> [String] {
        guard text.hasPrefix("#"), !text.contains(" "), !text.contains("\n") else { return [] }
        let typed = text.dropFirst().lowercased()
        let names = roles.map(\.name) + ["claude-code", "codex"]
        return names.filter { typed.isEmpty || $0.lowercased().hasPrefix(typed) }
    }

    /// "Codex · gpt-5 · 调研员：5 次，回报 4，验收 2/3，退回 1".
    public static func reputation(_ row: LiveReputationRow, roles: [LiveDelegationRole]) -> String {
        var who = [agentLabel(row.agent)]
        if let model = row.model { who.append(model) }
        if let role = row.role { who.append(roles.first { $0.id == role }?.name ?? role) }
        var parts = ["\(row.total) 次", "回报 \(row.reported)"]
        if row.withAcceptance > 0 { parts.append("验收 \(row.accepted)/\(row.withAcceptance)") }
        if row.reworks > 0 { parts.append("退回 \(row.reworks)") }
        if row.failed > 0 { parts.append("失败 \(row.failed)") }
        return who.joined(separator: " · ") + "：" + parts.joined(separator: "，")
    }

    public static func permission(_ mode: String) -> String {
        switch mode {
        case "plan": return "只读"
        case "ask": return "每次询问"
        case "auto_edit": return "自动编辑"
        case "full_access": return "完全访问"
        default: return mode
        }
    }

    public static func agentLabel(_ agent: String) -> String {
        switch agent {
        case "claude": return "Claude Code"
        case "codex": return "Codex"
        default: return agent
        }
    }

    public static func audit(_ entry: LiveDelegationAudit) -> String {
        let action: String
        switch entry.action {
        case "start": action = "发起"
        case "refuse": action = "被拒绝"
        case "report": action = "回报"
        case "fail": action = "失败"
        case "stop": action = "停止"
        case "redo": action = "退回重做"
        case "send": action = "发给主会话"
        case "overBudget": action = "超出预算"
        default: action = entry.action
        }
        let actor = entry.actor == "user" ? "你" : (entry.actor == "aeroric" ? "Aeroric" : "会话")
        var parts = [actor + action]
        if !entry.permission.isEmpty { parts.append(DelegationText.permission(entry.permission)) }
        if !entry.detail.isEmpty { parts.append(entry.detail) }
        return parts.joined(separator: " · ")
    }
}
