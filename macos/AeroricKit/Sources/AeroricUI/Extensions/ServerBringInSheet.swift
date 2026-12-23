import AeroricProtocol
import SwiftUI

/// Servers from pasted JSON, Claude, Codex or a project: a list to tick, then
/// how adding them went.
struct ServerBringInSheet: View {
    @Bindable var work: ServerBringIn
    let projects: [PackProject]
    let onClose: () -> Void
    @State private var shown = ""
    @State private var listHeight: CGFloat = 0

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                Text(ServerText.title(work.kind))
                    .font(.system(size: AeroricType.headline, weight: .semibold))
                Text(ServerText.explanation(work.kind))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let result = work.result {
                added(result)
            } else {
                sourcePart
                found
                if let error = work.errorText {
                    Label(error, systemImage: "exclamationmark.triangle")
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.warning)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                        .accessibilityIdentifier("extensions.bring-in.error")
                }
            }
            buttons
        }
        .padding(AeroricSpace.xl)
        .frame(width: 560)
        // Claude and Codex are read as the sheet opens, a project when it is picked.
        .task(id: work.projectID ?? "") { if work.kind != .text { await work.read() } }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.bring-in.\(work.kind.rawValue)")
    }

    /// The project servers are brought in from, told apart from its namesakes.
    var picked: String? {
        projects.first { $0.id == work.projectID }.map { ScopeText.title($0, among: projects) }
    }

    @ViewBuilder private var sourcePart: some View {
        switch work.kind {
        case .text:
            PasteBox(text: $work.text, shown: $shown,
                     placeholder: "{\n  \"mcpServers\": {\n    \"github\": { \"command\": \"npx\", \"args\": [\"-y\", \"…\"] }\n  }\n}",
                     label: "MCP 服务器的 JSON 配置", identifier: "extensions.bring-in.text")
                .frame(height: 132)
                .disabled(work.adding)
        case .project:
            CapsulePicker(title: picked ?? "选一个项目", systemImage: "folder") {
                ForEach(projects, id: \.id) { project in
                    Button(ScopeText.title(project, among: projects)) { work.projectID = project.id }
                }
            }
            .background(AeroricColor.layer1, in: Capsule(style: .continuous))
            .disabled(work.adding)
            .accessibilityIdentifier("extensions.bring-in.project-picker")
        case .claude, .codex:
            EmptyView()
        }
    }

    @ViewBuilder private var found: some View {
        if work.reading {
            HStack(spacing: AeroricSpace.m) {
                ProgressView().controlSize(.small)
                Text("读取中…").foregroundStyle(AeroricColor.textTertiary)
            }
            .font(.system(size: AeroricType.secondary))
            .frame(maxWidth: .infinity, minHeight: 80)
        } else if let preview = work.preview {
            if preview.servers.isEmpty {
                Text(ServerText.nothing(work.kind))
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .frame(maxWidth: .infinity, minHeight: 80)
            } else {
                VStack(alignment: .leading, spacing: AeroricSpace.s) {
                    HStack {
                        Text(preview.origin.map(homePath) ?? "找到 \(preview.servers.count) 个")
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .foregroundStyle(AeroricColor.textTertiary)
                            .help(preview.origin ?? "")
                        Spacer(minLength: AeroricSpace.m)
                        if work.offered.count > 1 {
                            Button(work.chosen.count == work.offered.count ? "全不选" : "全选") { work.toggleAll() }
                                .buttonStyle(.plain)
                                .foregroundStyle(AeroricColor.accent)
                                .accessibilityIdentifier("extensions.bring-in.all")
                        }
                    }
                    .font(.system(size: AeroricType.caption))
                    list(preview.servers)
                }
            }
        }
    }

    private func list(_ servers: [LiveServerCandidate]) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(servers.enumerated()), id: \.offset) { index, server in
                    candidate(server)
                    if index != servers.count - 1 { HairlineDivider() }
                }
            }
            .background {
                GeometryReader { Color.clear.preference(key: BringInListHeight.self, value: $0.size.height) }
            }
        }
        .scrollIndicators(.hidden)
        .frame(height: min(max(listHeight, 48), 320))
        .onPreferenceChange(BringInListHeight.self) { listHeight = $0 }
    }

    /// A blocked one is no button: a disabled one would fade its reason too.
    @ViewBuilder private func candidate(_ server: LiveServerCandidate) -> some View {
        Group {
            if server.problem == nil {
                Button { work.toggle(server.name) } label: { face(server) }
                    .buttonStyle(.plain)
                    .disabled(work.adding)
            } else {
                face(server).accessibilityElement(children: .ignore)
            }
        }
        .accessibilityLabel(server.name)
        .accessibilityValue(server.problem ?? (work.chosen.contains(server.name) ? "已勾选" : "未勾选"))
        .accessibilityHint(ServerText.target(server))
        .accessibilityIdentifier("extensions.bring-in.server.\(server.name)")
    }

    private func face(_ server: LiveServerCandidate) -> some View {
        let ticked = work.chosen.contains(server.name)
        let blocked = server.problem != nil
        return HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.m) {
            Image(systemName: blocked ? "minus.circle" : ticked ? "checkmark.circle.fill" : "circle")
                .foregroundStyle(ticked ? AeroricColor.accent : AeroricColor.textTertiary)
                .font(.system(size: AeroricType.body))
            VStack(alignment: .leading, spacing: 3) {
                Text(server.name)
                    .font(.system(size: AeroricType.body, weight: .medium))
                    .foregroundStyle(blocked ? AeroricColor.textTertiary : AeroricColor.text)
                    .lineLimit(1)
                if let problem = server.problem {
                    Text(problem)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                let target = ServerText.target(server)
                if !target.isEmpty {
                    Text(target)
                        .foregroundStyle(blocked ? AeroricColor.textTertiary : AeroricColor.textSecondary)
                        .lineLimit(2)
                        .help(target)
                }
                if !server.headers.isEmpty {
                    Text("请求头 \(ServerText.headerNames(server.headers))")
                        .foregroundStyle(AeroricColor.textTertiary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(ServerText.headerNames(server.headers))
                }
                if !server.env.isEmpty {
                    Text(ServerText.env(server.env))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(ServerText.env(server.env))
                }
            }
            .font(AeroricType.mono(AeroricType.caption))
            Spacer(minLength: 0)
        }
        .padding(.vertical, AeroricSpace.m)
        .contentShape(Rectangle())
    }

    private func added(_ result: LiveServersAdded) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            if !result.added.isEmpty {
                Label {
                    Text("已添加 \(result.added.joined(separator: "、"))").fixedSize(horizontal: false, vertical: true)
                } icon: {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(AeroricColor.success)
                }
            }
            ForEach(Array(result.failed.enumerated()), id: \.offset) { _, failure in
                Label {
                    Text("\(failure.name) 没有添加：\(failure.reason)").fixedSize(horizontal: false, vertical: true)
                } icon: {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(AeroricColor.warning)
                }
            }
            if !result.added.isEmpty {
                Text(ServerText.afterAdding(project: work.kind == .project ? picked ?? "那个项目" : nil))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .font(.system(size: AeroricType.secondary))
        .frame(maxWidth: .infinity, minHeight: 60, alignment: .topLeading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.bring-in.result")
    }

    private var buttons: some View {
        HStack(spacing: AeroricSpace.m) {
            Spacer()
            if work.result != nil {
                Button("完成", action: onClose)
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("extensions.bring-in.done")
            } else {
                Button("取消", action: onClose)
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                    .keyboardShortcut(.cancelAction)
                    .disabled(work.adding)
                if work.kind == .text && work.preview == nil {
                    Button("识别") {
                        SteadyTextEditor.finishComposing()
                        Task { await work.read() }
                    }
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                    .disabled(work.source == nil || work.reading)
                    .accessibilityIdentifier("extensions.bring-in.read")
                } else {
                    Button(work.adding ? "添加中…" : work.chosen.isEmpty ? "添加" : "添加 \(work.chosen.count) 个") {
                        Task { await work.add() }
                    }
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                    .disabled(work.chosen.isEmpty || work.adding)
                    .accessibilityIdentifier("extensions.bring-in.add")
                }
            }
        }
    }
}

private struct BringInListHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}
