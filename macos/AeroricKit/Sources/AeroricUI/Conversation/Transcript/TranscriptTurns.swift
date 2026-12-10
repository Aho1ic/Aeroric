import AeroricProtocol
import AppKit
import SwiftUI

/// One turn of a finished transcript (2026-10-29): the person's message, the
/// work in between (thinking, tool calls, interim replies) and the final
/// reply. The work folds under "已完成，用时 N 秒".
public struct TranscriptTurn: Identifiable, Equatable {
    public var id: String
    public var user: TranscriptItem?
    public var process: [TranscriptItem]
    public var answer: TranscriptItem?
    public var stat: SessionTranscriptStats.TurnStat?
}

public enum TranscriptTurns {
    /// Pure: splits at each user message; the last assistant message with
    /// text in a turn is its answer, everything else before it is process.
    public static func group(_ items: [TranscriptItem]) -> [TranscriptTurn] {
        var turns: [TranscriptTurn] = []
        var current = TranscriptTurn(id: "turn.0", user: nil, process: [], answer: nil)
        func flush() {
            guard current.user != nil || !current.process.isEmpty else { return }
            if let index = current.process.lastIndex(where: hasAnswerText) {
                current.answer = current.process[index]
                current.process.remove(at: index)
            }
            turns.append(current)
        }
        for item in items {
            if case let .message(id, role, _) = item, role == "user" {
                flush()
                current = TranscriptTurn(id: "turn.\(id)", user: item, process: [], answer: nil)
            } else {
                current.process.append(item)
            }
        }
        flush()
        return turns
    }

    /// Pure: attaches each turn's timing, matched from the newest turn back
    /// (the transcript and the history may disagree on early turns, e.g. a
    /// resumed session's preamble).
    /// CU 2026-11-03: a steered turn took several of the person's messages,
    /// which history shows as turns of their own; its timing goes on the
    /// first of them and the rest get none.
    public static func attach(_ stats: [SessionTranscriptStats.TurnStat], to turns: [TranscriptTurn]) -> [TranscriptTurn] {
        var out = turns
        var statIndex = stats.count - 1
        var index = out.count - 1
        while index >= 0, statIndex >= 0 {
            guard out[index].user != nil else {
                index -= 1
                continue
            }
            var remaining = max(1, stats[statIndex].messages)
            var first = index
            while index >= 0, remaining > 0 {
                if out[index].user != nil {
                    first = index
                    remaining -= 1
                }
                index -= 1
            }
            out[first].stat = stats[statIndex]
            statIndex -= 1
        }
        return out
    }

    static func hasAnswerText(_ item: TranscriptItem) -> Bool {
        guard case let .message(_, role, content) = item, role != "user" else { return false }
        return content.contains { if case let .text(text) = $0 { return !text.isEmpty }; return false }
    }

    /// The plain text a copy button puts on the pasteboard.
    public static func text(of item: TranscriptItem?) -> String {
        guard case let .message(_, _, content)? = item else { return "" }
        return content.compactMap { if case let .text(text) = $0 { return text }; return nil }
            .joined(separator: "\n\n")
    }

    /// `已完成，用时 13 秒`; `已完成` without timing; `已中断…` for a turn
    /// the person stopped; `没跑成（额度或限流）…` for one that ended on the
    /// agent's API error (R5-1).
    public static func header(_ stat: SessionTranscriptStats.TurnStat?) -> String {
        // 1126c: a turn cut mid-work (停止 in the title bar ends the process)
        // reads as stopped too; a live page clears it while the turn runs.
        let state = if stat?.interrupted == true || stat?.unfinished == true {
            "已中断"
        } else if let notRun = stat?.notRun {
            "没跑成（\(TurnBillText.notRunReason(notRun.reason))）"
        } else if stat?.failed == true {
            "失败"
        } else {
            "已完成"
        }
        guard let stat, let ended = stat.endedAt, ended >= stat.startedAt else { return state }
        return "\(state)，用时 \(SessionStatsText.duration(ended - stat.startedAt))"
    }

    /// `思考 · 3 步工具调用`.
    public static func processSummary(_ process: [TranscriptItem]) -> String {
        var thought = false
        var steps = 0
        for item in process {
            switch item {
            case let .message(_, _, content):
                if content.contains(where: { if case .thinking = $0 { return true }; return false }) { thought = true }
            case .tool: steps += 1
            case let .toolGroup(_, calls): steps += calls.count
            }
        }
        return [thought ? "思考" : nil, steps > 0 ? "\(steps) 步工具调用" : nil].compactMap { $0 }.joined(separator: " · ")
    }

    /// `11:47` today, `10/28 16:25` on another day.
    public static func clock(_ ms: UInt64, now: Date = Date()) -> String {
        let date = Date(timeIntervalSince1970: Double(ms) / 1000)
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "zh_CN")
        formatter.dateFormat = Calendar.current.isDate(date, inSameDayAs: now) ? "HH:mm" : "M/d HH:mm"
        return formatter.string(from: date)
    }

    static func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }
}

/// R2-1: the header button with the turn's ledger beside it, on one line.
private struct TurnLedgerLine: ViewModifier {
    let ledger: TurnLedgerControls?

    func body(content: Content) -> some View {
        if let ledger {
            HStack(spacing: AeroricSpace.s) {
                content
                TurnLedgerAccessory(controls: ledger)
            }
        } else {
            content
        }
    }
}

/// A finished turn, drawn like the reference the owner chose (2026-10-29):
/// the person's bubble with time and copy (on hover, always on the latest),
/// "已完成，用时 N 秒 ⌄" over a hairline with the work folded inside, the
/// reply, then copy · 本回合账单 · time.
struct TranscriptTurnView<Row: View>: View {
    let turn: TranscriptTurn
    let column: CGFloat
    let isLatest: Bool
    @Binding var expanded: Bool
    let row: (TranscriptItem) -> Row
    /// 2026-12-08: whose turn it was; its face says how it ended.
    var sprite: SpriteKind? = nil
    /// R2-1: this turn's recorded changes, when it made any.
    var ledger: TurnLedgerControls? = nil
    @State private var userHovered = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            if let user = turn.user {
                VStack(alignment: .trailing, spacing: AeroricSpace.xs) {
                    row(user)
                    HStack(spacing: AeroricSpace.l) {
                        if let started = turn.stat?.startedAt { Text(TranscriptTurns.clock(started)) }
                        copyButton(TranscriptTurns.text(of: user))
                    }
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .padding(.trailing, AeroricSpace.s)
                    .opacity(isLatest || userHovered ? 1 : 0)
                }
                .frame(maxWidth: .infinity, alignment: .trailing)
                .contentShape(Rectangle())
                .onHover { userHovered = $0 }
            }
            if !turn.process.isEmpty || turn.stat?.endedAt != nil || ledger != nil {
                header
            }
            if expanded {
                VStack(alignment: .leading, spacing: AeroricSpace.l) {
                    ForEach(turn.process) { item in row(item) }
                }
            }
            if let answer = turn.answer {
                row(answer)
                actions(answer)
            } else if let notRun = turn.stat?.notRun {
                // R5-1 目检 (2026-11-11): a turn that never answered had
                // nowhere to show why; its status and error are spelled out.
                TurnNotRunLine(notRun: notRun)
            }
        }
    }

    private var mood: SpriteMood {
        guard let stat = turn.stat else { return .calm }
        if stat.failed || stat.notRun != nil { return .worried }
        if stat.interrupted { return .sleepy }
        return stat.endedAt == nil ? .thinking : .happy
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            Button { withAnimation(AeroricMotion.animation(AeroricMotion.standard, reduceMotion: reduceMotion)) {
                expanded.toggle()
            } } label: {
                HStack(spacing: AeroricSpace.s) {
                    if let sprite { Sprite(sprite, mood, size: 24).padding(.trailing, 2) }
                    Text(TranscriptTurns.header(turn.stat))
                        .foregroundStyle(AeroricColor.textSecondary)
                    if !turn.process.isEmpty {
                        Image(systemName: "chevron.down")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .rotationEffect(.degrees(expanded ? 180 : 0))
                        let summary = TranscriptTurns.processSummary(turn.process)
                        if !summary.isEmpty {
                            Text(summary).foregroundStyle(AeroricColor.textTertiary)
                                .font(.system(size: AeroricType.caption))
                        }
                    }
                }
                .font(.system(size: AeroricType.secondary))
                .lineLimit(1)
                .fixedSize()
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(turn.process.isEmpty)
            .accessibilityIdentifier("session.turn.header")
            .modifier(TurnLedgerLine(ledger: ledger))
            HairlineDivider()
        }
    }

    private func actions(_ answer: TranscriptItem) -> some View {
        HStack(spacing: AeroricSpace.l) {
            copyButton(TranscriptTurns.text(of: answer))
            // R3-1: the 用量 line became the turn's bill.
            if let stat = turn.stat, TurnBillText.hasBill(stat) {
                TurnBillChip(stat: stat)
            }
            if let stat = turn.stat, let outcome = TurnBillText.outcome(stat) {
                TurnOutcomeChip(outcome: outcome)
            }
            if let ended = turn.stat?.endedAt { Text(TranscriptTurns.clock(ended)) }
        }
        .font(.system(size: AeroricType.caption))
        .foregroundStyle(AeroricColor.textTertiary)
        .lineLimit(1)
        .fixedSize()
    }

    private func copyButton(_ text: String) -> some View {
        CopyGlyphButton(text: text)
    }
}

/// Copy icon that turns into a check for a moment.
struct CopyGlyphButton: View {
    let text: String
    @State private var copied = false

    var body: some View {
        Button {
            TranscriptTurns.copy(text)
            copied = true
            Task { try? await Task.sleep(for: .seconds(1.2)); copied = false }
        } label: {
            Image(systemName: copied ? "checkmark" : "doc.on.doc")
                .font(.system(size: 12))
                .frame(width: 18, height: 18)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("复制")
        .accessibilityLabel("复制")
    }
}
