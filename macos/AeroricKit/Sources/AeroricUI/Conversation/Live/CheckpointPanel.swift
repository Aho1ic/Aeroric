import SwiftUI
import AeroricProtocol

/// B4′ (2026-10-30): the right sidebar's 进度 page — the task's checkpoint
/// as the host derived it, plus the few things a person adds by hand: a
/// constraint, an obligation settled, a side branch.
public struct CheckpointPanel: View {
    let checkpoint: LiveCheckpoint?
    let errorText: String?
    /// This task is a side branch (it can bring its conclusion back).
    let isBranch: Bool
    let onAddConstraint: (String) -> Void
    let onSetObligation: (_ id: String, _ state: String) -> Void
    let onStartBranch: () -> Void
    let onReturnBranch: () -> Void
    let onOpenTask: (String) -> Void
    /// B4-1: the task's review loop; nil while it is read (or on a host without one).
    let review: ReviewPanelModel?
    let onReview: (ReviewPanelAction) -> Void
    /// B4-2: the task's delegations; nil while they are read.
    let delegation: DelegationPanelModel?
    let onDelegation: (DelegationPanelAction) -> Void
    /// B4-3: the board the task works on; nil while it is read.
    let board: BoardPanelModel?
    let onBoard: (BoardPanelAction) -> Void
    /// R2-3a: conclusions whose files changed since they were drawn.
    let stale: [LiveStaleConclusion]
    /// B6: what the task delivered; nil while it is read.
    let artifacts: ArtifactStore?
    /// M2: the memory the task was handed or found; nil while it is read.
    let memoryUses: MemoryUsesStore?
    let onOpenMemory: (LiveMemoryItem) -> Void
    /// The messages Aeroric delivered for the task (was on the 详情 tab).
    let deliveries: ((String) async -> [LiveDelivery])?
    @State private var constraint = ""

    public init(checkpoint: LiveCheckpoint?, errorText: String?, isBranch: Bool,
                onAddConstraint: @escaping (String) -> Void,
                onSetObligation: @escaping (_ id: String, _ state: String) -> Void,
                onStartBranch: @escaping () -> Void, onReturnBranch: @escaping () -> Void,
                onOpenTask: @escaping (String) -> Void,
                review: ReviewPanelModel? = nil, onReview: @escaping (ReviewPanelAction) -> Void = { _ in },
                delegation: DelegationPanelModel? = nil,
                onDelegation: @escaping (DelegationPanelAction) -> Void = { _ in },
                board: BoardPanelModel? = nil, onBoard: @escaping (BoardPanelAction) -> Void = { _ in },
                stale: [LiveStaleConclusion] = [], artifacts: ArtifactStore? = nil,
                memoryUses: MemoryUsesStore? = nil, onOpenMemory: @escaping (LiveMemoryItem) -> Void = { _ in },
                deliveries: ((String) async -> [LiveDelivery])? = nil) {
        self.deliveries = deliveries
        self.memoryUses = memoryUses
        self.onOpenMemory = onOpenMemory
        self.stale = stale
        self.artifacts = artifacts
        self.board = board
        self.onBoard = onBoard
        self.review = review
        self.onReview = onReview
        self.delegation = delegation
        self.onDelegation = onDelegation
        self.checkpoint = checkpoint
        self.errorText = errorText
        self.isBranch = isBranch
        self.onAddConstraint = onAddConstraint
        self.onSetObligation = onSetObligation
        self.onStartBranch = onStartBranch
        self.onReturnBranch = onReturnBranch
        self.onOpenTask = onOpenTask
    }

    public var body: some View {
        ScrollView(showsIndicators: false) {
            VStack(alignment: .leading, spacing: AeroricSpace.m) {
                checkpointHeader
                if let errorText {
                    CheckpointRow(symbol: "exclamationmark.triangle", text: errorText, highlight: AeroricColor.danger) {
                        EmptyView()
                    }
                }
                if !stale.isEmpty {
                    Label(StaleText.header(stale.count), systemImage: "exclamationmark.triangle")
                        .font(.system(size: AeroricType.caption, weight: .medium))
                        .foregroundStyle(AeroricColor.warning)
                        .lineLimit(1)
                        .padding(.horizontal, AeroricSpace.l)
                        .frame(maxWidth: .infinity, minHeight: 26, alignment: .leading)
                        .background(Capsule(style: .continuous).fill(AeroricColor.warning.opacity(0.12)))
                        .help("这些结论依据的文件之后又变了，可以让 Agent 重新确认。")
                        .accessibilityIdentifier("progress.stale.count")
                }
                if let checkpoint, !checkpoint.isBlank {
                    let waiting = checkpoint.unknown.count + checkpoint.obligations.filter { $0.state == "failed" }.count
                    PanelFold(.progress, "进展", key: "progress.facts", badge: waiting > 0 ? "\(waiting) 待核对" : nil,
                              badgeTint: AeroricColor.warning) {
                        CheckpointFacts(checkpoint: checkpoint, stale: stale, brief: true)
                        obligationControls(checkpoint)
                    }
                } else if checkpoint != nil {
                    VStack(spacing: AeroricSpace.m) {
                        Sprite(.cloud, .sleepy, size: 64, lively: true)
                        Text("还没有进展")
                            .font(.system(size: AeroricType.secondary, weight: .medium))
                            .foregroundStyle(AeroricColor.textSecondary)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, AeroricSpace.xl)
                }
                if let review {
                    PanelFold(.thought, "审查", key: "progress.review",
                              badge: review.card?.needsUser == true ? "要你定" : review.settings?.enabled == true ? "开" : nil,
                              badgeTint: review.card?.needsUser == true ? AeroricColor.warning : nil) {
                        ReviewPanelSection(model: review, onAction: onReview)
                    }
                }
                if let delegation {
                    PanelFold(.crew, "委派", key: "progress.delegation", badge: count(delegation.delegations.count)) {
                        DelegationPanelSection(model: delegation, onAction: onDelegation)
                    }
                }
                if let artifacts {
                    PanelFold(.output, "交付物", key: "progress.artifacts", badge: count(artifacts.counted.count)) {
                        ArtifactPanelSection(store: artifacts)
                    }
                }
                if let memoryUses {
                    PanelFold(.memory, "用到的记忆", key: "progress.memory", startsOpen: false,
                              badge: count(memoryUses.uses.count)) {
                        MemoryUsesSection(store: memoryUses, onOpen: onOpenMemory)
                    }
                }
                if let board, !board.board.entries.isEmpty || delegation?.delegations.isEmpty == false || board.shared {
                    PanelFold(.files, board.shared ? "黑板 · 主会话的" : "黑板", key: "progress.board", startsOpen: false,
                              badge: count(board.board.entries.count)) {
                        BoardPanelSection(model: board, onAction: onBoard)
                    }
                }
                PanelFold(.git, "约束与侧支", key: "progress.steer", startsOpen: false,
                          badge: count((checkpoint?.constraints.count ?? 0) + (checkpoint?.branches.count ?? 0))) { steering }
                if let deliveries, let taskID = checkpoint?.taskId {
                    PanelFold(.plug, "投递", key: "progress.deliveries", startsOpen: false) {
                        DeliveryTimeline(taskID: taskID, load: deliveries)
                    }
                }
            }
            .padding(AeroricSpace.l)
        }
        .scrollIndicators(.hidden)
    }

    private func count(_ n: Int) -> String? { n > 0 ? "\(n)" : nil }

    @ViewBuilder private var steering: some View {
        if let checkpoint {
            ForEach(Array(checkpoint.constraints.enumerated()), id: \.offset) { _, entry in
                CheckpointRow(symbol: "lock", text: entry.text) { EpistemicBadge(status: entry.status) }
            }
            ForEach(checkpoint.branches, id: \.taskId) { branch in
                Button { onOpenTask(branch.taskId) } label: {
                    CheckpointRow(symbol: "arrow.triangle.branch", text: "\(branch.title) · \(branch.summary)") {
                        if let found = StaleText.find(stale, kind: "branch", key: branch.taskId) {
                            StaleBadge(conclusion: found, checkpoint: checkpoint)
                        }
                        Image(systemName: "chevron.right")
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                    }
                }
                .buttonStyle(.plain)
            }
            if !checkpoint.consents.isEmpty { ConsentSection(consents: checkpoint.consents) }
        }
        HStack(spacing: AeroricSpace.m) {
            CapsuleField(placeholder: "加一条约束，例如：不要推送", text: $constraint, height: 26)
                .onSubmit(addConstraint)
            Button("添加", action: addConstraint)
                .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                .fixedSize()
        }
        HStack(spacing: AeroricSpace.m) {
            Button("开侧支", action: onStartBranch)
                .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                .frame(maxWidth: .infinity)
                .help("从当前对话分出一个子会话处理局部问题，结论再带回这里")
                .accessibilityIdentifier("progress.branch.start")
            if isBranch {
                Button("带回结论", action: onReturnBranch)
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                    .frame(maxWidth: .infinity)
                    .help("把这个侧支的最后一条回答作为结论交回主会话")
                    .accessibilityIdentifier("progress.branch.return")
            }
        }
    }

    /// Settle an accepted criterion by hand (when no command decides it).
    @ViewBuilder private func obligationControls(_ checkpoint: LiveCheckpoint) -> some View {
        let open = checkpoint.obligations.filter { $0.source != "plan" && $0.state != "passed" }
        if !open.isEmpty {
            CheckpointSectionLabel(title: "手动核销")
            ForEach(open, id: \.id) { obligation in
                HStack(spacing: AeroricSpace.s) {
                    Text(obligation.text)
                        .font(.system(size: AeroricType.secondary))
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .help(obligation.text)
                    Button("通过") { onSetObligation(obligation.id, "passed") }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                    Button("未通过") { onSetObligation(obligation.id, "failed") }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                }
            }
        }
    }

    /// Flag, 检查点, a turn tag, and the time on the right.
    private var checkpointHeader: some View {
        let parts = CheckpointPanelText.parts(checkpoint)
        return HStack(spacing: AeroricSpace.s) {
            Image(systemName: "flag.checkered")
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(AeroricColor.textTertiary)
            Text(parts.title)
                .font(.system(size: AeroricType.caption, weight: .medium))
                .foregroundStyle(AeroricColor.textSecondary)
            if let turn = parts.turn {
                Text(turn)
                    .font(.system(size: AeroricType.caption - 1).monospacedDigit())
                    .foregroundStyle(AeroricColor.textSecondary)
                    .padding(.horizontal, 7)
                    .frame(height: 18)
                    .background(AeroricColor.layer2, in: Capsule(style: .continuous))
            }
            Spacer(minLength: AeroricSpace.xs)
            if let time = parts.time {
                Text(time)
                    .font(.system(size: AeroricType.caption).monospacedDigit())
                    .foregroundStyle(AeroricColor.textTertiary)
            }
        }
        .lineLimit(1)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(CheckpointPanelText.header(checkpoint))
    }

    private func addConstraint() {
        let text = constraint.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        onAddConstraint(text)
        constraint = ""
    }
}

public enum CheckpointPanelText {
    /// "检查点 · 第 7 回合结束 · 10:42", or why there is none yet; the
    /// accessibility label of the header row.
    public static func header(_ checkpoint: LiveCheckpoint?, now: Date = Date()) -> String {
        let parts = parts(checkpoint, now: now)
        return [parts.title, parts.turn, parts.time].compactMap { $0 }.joined(separator: " · ")
    }

    /// 1211 (user): the header as a title, a turn tag and a time, so the row
    /// reads at a glance instead of "Dec 9, 2026 at 15:44" run into the text.
    public static func parts(_ checkpoint: LiveCheckpoint?, now: Date = Date())
        -> (title: String, turn: String?, time: String?) {
        guard let checkpoint else { return ("正在读取检查点…", nil, nil) }
        guard checkpoint.updatedMs > 0 else { return ("检查点", "尚未开始", nil) }
        let date = Date(timeIntervalSince1970: TimeInterval(checkpoint.updatedMs) / 1000)
        return ("检查点", "第 \(checkpoint.turn) 回合结束", time(date, now: now))
    }

    /// "15:44" today, "昨天 15:44", "12月9日 15:44" this year, else with the year.
    public static func time(_ date: Date, now: Date = Date()) -> String {
        let calendar = Calendar.current
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "zh_CN")
        if calendar.isDate(date, inSameDayAs: now) {
            formatter.dateFormat = "HH:mm"
            return formatter.string(from: date)
        }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now),
           calendar.isDate(date, inSameDayAs: yesterday) {
            formatter.dateFormat = "HH:mm"
            return "昨天 " + formatter.string(from: date)
        }
        let sameYear = calendar.component(.year, from: date) == calendar.component(.year, from: now)
        formatter.dateFormat = sameYear ? "M月d日 HH:mm" : "yyyy年M月d日 HH:mm"
        return formatter.string(from: date)
    }
}

extension LiveCheckpoint {
    /// Nothing worth showing yet.
    var isBlank: Bool {
        goal == nil && decisions.isEmpty && effects.isEmpty && unknown.isEmpty && intents.isEmpty
            && obligations.isEmpty && constraints.isEmpty && branches.isEmpty && consents.isEmpty
    }
}
