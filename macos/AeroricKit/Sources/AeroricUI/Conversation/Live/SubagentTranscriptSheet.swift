import SwiftUI

/// 2026-12-11 (user): a subagent the harness dispatched, opened from 委派.
/// Read-only: what it was asked, the tools it ran, and what it answered,
/// read from the transcript the harness keeps for it.
public struct SubagentTranscriptSheet: View {
    let title: String
    let status: String
    let load: @MainActor () async throws -> [SessionMessage]
    let onClose: () -> Void
    @State private var rows: [SubagentTranscriptRow]?
    @State private var failure: String?

    public init(title: String, status: String, load: @escaping @MainActor () async throws -> [SessionMessage],
                onClose: @escaping () -> Void) {
        self.title = title; self.status = status; self.load = load; self.onClose = onClose
    }

    public var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: AeroricSpace.m) {
                GlyphTile(.crew, size: 26)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title)
                        .font(.system(size: AeroricType.headline, weight: .semibold))
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Text("子代理 · \(status) · 只读")
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                }
                Spacer()
                NativeIconButton(systemImage: "arrow.clockwise", label: "重新读取", identifier: "subagent.reload") {
                    Task { await reload() }
                }
                Button("关闭", action: onClose)
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                    .keyboardShortcut(.cancelAction)
            }
            .padding(AeroricSpace.l)
            HairlineDivider()
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(width: 760, height: 640)
        .background(AeroricColor.canvas)
        .task { await reload() }
        .accessibilityIdentifier("subagent.sheet")
    }

    @ViewBuilder private var content: some View {
        if let failure {
            AeroricEmptyState(systemImage: "exclamationmark.triangle", title: "读不到这个子代理的记录", message: failure)
        } else if let rows {
            if rows.isEmpty {
                AeroricEmptyState(systemImage: "doc.text", title: "还没有记录",
                                  message: "子代理刚开始，或这个 Agent 不单独保存子代理的记录。")
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: AeroricSpace.m) {
                        ForEach(rows) { row in rowView(row) }
                    }
                    .padding(AeroricSpace.xl)
                }
            }
        } else {
            ProgressView().controlSize(.small)
        }
    }

    @ViewBuilder private func rowView(_ row: SubagentTranscriptRow) -> some View {
        switch row.kind {
        case .ask:
            VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                Text("任务").font(AeroricType.sectionLabel()).foregroundStyle(AeroricColor.textTertiary)
                Text(row.text)
                    .font(.system(size: AeroricType.body))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(AeroricSpace.m)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(AeroricColor.layer1, in: RoundedRectangle(cornerRadius: AeroricRadius.m, style: .continuous))
        case .answer:
            Text(row.text)
                .font(.system(size: AeroricType.body))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        case let .tool(failed):
            HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.s) {
                Image(systemName: failed ? "xmark.circle" : "chevron.right.square")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(failed ? AeroricColor.danger : AeroricColor.textTertiary)
                Text(row.text)
                    .font(AeroricType.mono(AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .lineLimit(2)
                    .truncationMode(.tail)
                    .textSelection(.enabled)
            }
        }
    }

    private func reload() async {
        do {
            rows = SubagentTranscriptRow.rows(try await load())
            failure = nil
        } catch {
            failure = error.localizedDescription
        }
    }
}

/// One line of a subagent's record: its task, a tool it ran, or its words.
public struct SubagentTranscriptRow: Identifiable, Equatable, Sendable {
    public enum Kind: Equatable, Sendable { case ask, answer, tool(failed: Bool) }
    public let id: String
    public let kind: Kind
    public let text: String

    /// Pure: user text is the task, assistant text the answer; each tool call
    /// is one line "名称 · 参数", marked failed when its result says so.
    /// Thinking and tool output stay out: this is a quick look, not a log.
    public static func rows(_ messages: [SessionMessage]) -> [SubagentTranscriptRow] {
        var failed = Set<String>()
        for message in messages {
            for case let .toolResult(id, _, true) in message.content { failed.insert(id) }
        }
        var rows: [SubagentTranscriptRow] = []
        for (m, message) in messages.enumerated() {
            for (c, content) in message.content.enumerated() {
                let id = "\(m).\(c)"
                switch content {
                case let .text(text):
                    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !trimmed.isEmpty else { continue }
                    rows.append(.init(id: id, kind: message.role == "user" ? .ask : .answer, text: trimmed))
                case let .toolUse(toolID, name, input):
                    rows.append(.init(id: id, kind: .tool(failed: failed.contains(toolID)),
                                      text: "\(name) · \(toolInput(input))"))
                default:
                    continue
                }
            }
        }
        return rows
    }

    /// The input's most telling field (command, path, pattern…), else the JSON on one line.
    static func toolInput(_ input: String) -> String {
        if let data = input.data(using: .utf8),
           let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            for key in ["command", "file_path", "path", "pattern", "url", "query", "description", "prompt"] {
                if let value = object[key] as? String, !value.isEmpty {
                    return value.replacingOccurrences(of: "\n", with: " ")
                }
            }
        }
        return input.replacingOccurrences(of: "\n", with: " ")
    }
}
