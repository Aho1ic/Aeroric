import AeroricProtocol
import SwiftUI

/// M2 (2026-12-04): what the 这次用到的记忆 section asks the host.
public protocol MemoryUseActions: Sendable {
    func memoryUses(taskId: String) async throws -> [LiveMemoryUse]
}

public enum MemoryUsesText {
    /// Rows shown before 显示全部.
    public static let shownAtFirst = 6

    public static func header(_ count: Int) -> String {
        count == 0 ? "这次用到的记忆" : "这次用到的记忆 \(count)"
    }

    /// e.g. `开场带入 · 自己查到`, in the order a session meets them.
    public static func kinds(_ kinds: [String]) -> String {
        let order = ["injected", "attached", "retrieved"]
        return kinds.sorted { (order.firstIndex(of: $0) ?? 9) < (order.firstIndex(of: $1) ?? 9) }
            .map { kind in
                switch kind {
                case "injected": "开场带入"
                case "attached": "附在消息前"
                case "retrieved": "自己查到"
                default: kind
                }
            }
            .joined(separator: " · ")
    }

    public static func scope(_ item: LiveMemoryItem) -> String {
        item.projectId == nil ? "全局" : "项目"
    }

    /// Said when the item no longer stands as it was used.
    public static func state(_ item: LiveMemoryItem) -> String? {
        switch item.state {
        case "archived": "已归档"
        case "superseded": "已有新版"
        default: nil
        }
    }

    /// A delegation card's footnote part.
    public static func count(_ n: Int) -> String? {
        n > 0 ? "用了 \(n) 条记忆" : nil
    }

    public static let empty = "这个会话还没用到记忆：开场没有带入，也没有查到。"

    public static func help(_ use: LiveMemoryUse) -> String {
        "\(use.item.text)\n\n\(kinds(use.kinds)) · \(scope(use.item))记忆 · 点开到记忆页修订或撤回"
    }

    public static func symbol(_ item: LiveMemoryItem) -> String {
        switch item.kind {
        case "profile": "person"
        case "experience": "lightbulb"
        case "sessionFact": "clock.arrow.circlepath"
        default: "doc.text"
        }
    }
}

/// M2: the task's uses, read with the rest of the 进度 page.
@MainActor
@Observable
public final class MemoryUsesStore {
    public let taskID: String
    @ObservationIgnored private let actions: MemoryUseActions
    public private(set) var uses: [LiveMemoryUse] = []
    public private(set) var loaded = false
    public var showsAll = false
    public var errorText: String?

    public init(taskID: String, actions: MemoryUseActions) {
        self.taskID = taskID
        self.actions = actions
    }

    public func load() async {
        do {
            uses = try await actions.memoryUses(taskId: taskID)
            loaded = true
            errorText = nil
        } catch {
            errorText = "读取用到的记忆失败：\(error)"
        }
    }
}

struct MemoryUsesSection: View {
    @Bindable var store: MemoryUsesStore
    let onOpen: (LiveMemoryItem) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            PanelLead(title: MemoryUsesText.header(store.uses.count))
            if let errorText = store.errorText {
                note(errorText, tint: AeroricColor.danger)
            }
            if store.loaded && store.uses.isEmpty {
                note(MemoryUsesText.empty)
            }
            let shown = store.showsAll ? store.uses : Array(store.uses.prefix(MemoryUsesText.shownAtFirst))
            ForEach(shown) { use in row(use) }
            if store.uses.count > MemoryUsesText.shownAtFirst {
                Button(store.showsAll ? "收起" : "显示全部 \(store.uses.count) 条") { store.showsAll.toggle() }
                    .buttonStyle(.plain)
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .accessibilityIdentifier("progress.memory.all")
            }
        }
    }

    private func row(_ use: LiveMemoryUse) -> some View {
        Button { onOpen(use.item) } label: {
            HStack(spacing: AeroricSpace.s) {
                Image(systemName: MemoryUsesText.symbol(use.item))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .frame(width: 14)
                // 目检 1210i: one line showed only the openings, which look alike.
                Text(use.item.text)
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(MemoryUsesText.state(use.item) == nil ? AeroricColor.text : AeroricColor.textSecondary)
                    .lineLimit(2)
                    .truncationMode(.tail)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let state = MemoryUsesText.state(use.item) {
                    CheckpointBadge(text: state, tint: AeroricColor.textSecondary)
                }
                Text(MemoryUsesText.kinds(use.kinds))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .lineLimit(1)
                    .fixedSize()
            }
            .padding(.horizontal, AeroricSpace.l)
            .padding(.vertical, 6)
            .frame(minHeight: 30)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(AeroricColor.layer2))
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .help(use.item.text)
        .help(MemoryUsesText.help(use))
        .accessibilityIdentifier("progress.memory.\(use.item.id)")
    }

    private func note(_ text: String, tint: Color = AeroricColor.textSecondary) -> some View {
        Text(text)
            .font(.system(size: AeroricType.caption))
            .foregroundStyle(tint)
            .fixedSize(horizontal: false, vertical: true)
    }
}
