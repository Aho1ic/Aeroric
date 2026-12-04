import AeroricMobileTransport
import QuickLook
import SwiftUI

/// M4 (2026-12-04): 有事要你决定 on the tasks page — a delegation's criteria
/// 通过 / 未通过 with its deliverables a tap away, and a review's held
/// findings sent on. Approvals keep their own rows above it.
struct CompanionAttentionSection: View {
    @Bindable var store: CompanionStore
    let attempt: (() throws -> Void) -> Void

    private var items: [CompanionAttentionItem] {
        store.attention.filter { $0.kind == "acceptance" || $0.kind == "review" || $0.kind == "question" }
    }

    var body: some View {
        if !items.isEmpty || store.attentionError != nil || store.artifactPreview != nil {
            VStack(alignment: .leading, spacing: 8) {
                Text("有事要你决定").font(.subheadline).bold()
                if let error = store.attentionError {
                    Text(error).font(.caption).foregroundStyle(.red)
                }
                ForEach(items) { item in
                    row(item)
                }
                if let preview = store.artifactPreview {
                    previewLine(preview)
                }
            }
            .padding(8)
            .accessibilityIdentifier("companion.attention")
            .quickLookPreview(Binding(
                get: {
                    if case let .ready(url) = store.artifactPreview?.state { return url }
                    return nil
                },
                set: { if $0 == nil { store.closeDeliverable() } }))
        }
    }

    @ViewBuilder private func row(_ item: CompanionAttentionItem) -> some View {
        let online = store.connectionState.isMacOnline
        let sending = store.attentionActions[item.id]?.state == .sending
        VStack(alignment: .leading, spacing: 4) {
            Text(item.summary).font(.callout)
            if item.kind == "acceptance" {
                ForEach(item.criteria.filter(\.isOpen)) { criterion in
                    HStack {
                        Text(criterion.stale ? "\(criterion.text)（之后有文件变了）" : criterion.text)
                            .font(.caption)
                            .lineLimit(2)
                        Spacer()
                        Button("通过") {
                            attempt { try store.settleCriterion(item, criterionId: criterion.id, passed: true) }
                        }
                        .disabled(!online || sending)
                        Button("未通过") {
                            attempt { try store.settleCriterion(item, criterionId: criterion.id, passed: false) }
                        }
                        .disabled(!online || sending)
                    }
                    .accessibilityIdentifier("companion.attention.criterion.\(criterion.id)")
                }
                if !item.deliverables.isEmpty {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack {
                            Text("交付").font(.caption).foregroundStyle(.secondary)
                            ForEach(item.deliverables) { deliverable in
                                Button("\(deliverable.name) · 第 \(deliverable.version) 版") {
                                    store.openDeliverable(item, deliverable)
                                }
                                .font(.caption)
                                .disabled(!online)
                            }
                        }
                    }
                }
            }
            if item.kind == "review" {
                ForEach(Array(item.findings.prefix(3).enumerated()), id: \.offset) { _, text in
                    Text("· \(text)").font(.caption).lineLimit(2)
                }
                if item.findings.count > 3 {
                    Text("等 \(item.findings.count) 条").font(.caption).foregroundStyle(.secondary)
                }
                if item.canSettleHere {
                    Button("发给写代码的会话") { attempt { try store.sendReview(item) } }
                        .disabled(!online || sending)
                        .accessibilityIdentifier("companion.attention.review.send")
                }
            }
            if let elsewhere = item.elsewhere {
                Text(elsewhere).font(.caption).foregroundStyle(.secondary)
            }
            if let note = store.attentionActions[item.id]?.note {
                Text(note).font(.caption).foregroundStyle(.secondary)
                    .accessibilityIdentifier("companion.attention.note")
            }
        }
        .accessibilityIdentifier("companion.attention.\(item.id)")
    }

    @ViewBuilder private func previewLine(_ preview: CompanionArtifactPreview) -> some View {
        switch preview.state {
        case .loading:
            HStack {
                ProgressView()
                Text("正在从 Mac 读 \(preview.name)…").font(.caption)
            }
        case let .failed(why):
            HStack {
                Text("\(preview.name)：\(why)").font(.caption).foregroundStyle(.red)
                Button("关闭") { store.closeDeliverable() }.font(.caption)
            }
        case .ready:
            EmptyView()
        }
    }
}
