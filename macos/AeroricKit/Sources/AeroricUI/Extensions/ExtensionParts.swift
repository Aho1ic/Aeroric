import AeroricProtocol
import AppKit
import SwiftUI

// Small pieces the 扩展 page and its sheets share.

/// "~/.claude/settings.json".
func homePath(_ path: String) -> String { (path as NSString).abbreviatingWithTildeInPath }

/// Shows a file in the Finder; its place stays empty when nothing is there.
struct RevealButton: View {
    let path: String
    let identifier: String

    static func target(_ path: String) -> URL? {
        let path = (path as NSString).expandingTildeInPath
        return FileManager.default.fileExists(atPath: path) ? URL(fileURLWithPath: path) : nil
    }

    var body: some View {
        ZStack {
            if let target = Self.target(path) {
                Button { NSWorkspace.shared.activateFileViewerSelecting([target]) } label: {
                    Image(systemName: "folder")
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .frame(width: 20, height: 24)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("在访达中显示 \(homePath(path))")
                .accessibilityLabel("在访达中显示")
                .accessibilityIdentifier(identifier)
            }
        }
        .frame(width: 20, height: 24)
    }
}

/// Folders under `packs/` that cannot be read. A server's looks like any
/// other, so 插件 and MCP 服务器 both show them.
struct BrokenPacks: View {
    let broken: [(folder: String, reason: String)]
    let identifier: String

    var body: some View {
        if !broken.isEmpty {
            VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                ForEach(Array(broken.enumerated()), id: \.offset) { _, entry in
                    Label("文件夹 \(entry.folder) 读不了：\(entry.reason)", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(AeroricColor.warning)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
            }
            .font(.system(size: AeroricType.caption))
            .padding(.vertical, AeroricSpace.m)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(identifier)
        }
    }
}

/// The first reading, or why there is none: a tab is never blank.
struct ExtensionWaiting: View {
    let errorText: String?
    let retry: () -> Void

    var body: some View {
        if let errorText {
            AeroricEmptyState(systemImage: "exclamationmark.triangle", title: "没读到", message: errorText) {
                Button("重试", action: retry)
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                    .accessibilityIdentifier("extensions.retry")
            }
        } else {
            HStack(spacing: AeroricSpace.m) {
                ProgressView().controlSize(.small)
                Text("读取中…").foregroundStyle(AeroricColor.textTertiary)
            }
            .font(.system(size: AeroricType.secondary))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

/// A sheet that saves: the title and the buttons stay put, and what is between
/// scrolls once the sheet would be taller than `room`, the page behind it.
struct SavingSheet<Content: View>: View {
    let title: String
    /// Beside the buttons.
    let note: String
    let room: CGFloat
    let ready: Bool
    let identifier: String
    let onCancel: () -> Void
    /// Nil when saved, or when the sheet says itself why not; else the error.
    let onSave: @MainActor (ScrollViewProxy) async -> String?
    @ViewBuilder let content: (ScrollViewProxy) -> Content
    @State private var errorText: String?
    @State private var saving = false
    @State private var contentHeight: CGFloat = 0
    @State private var shownHeight: CGFloat = 0

    var body: some View {
        ScrollViewReader { proxy in
            VStack(alignment: .leading, spacing: 0) {
                Text(title)
                    .font(.system(size: AeroricType.headline, weight: .semibold))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .padding([.horizontal, .top], AeroricSpace.xl)
                    .padding(.bottom, AeroricSpace.l)
                ScrollView {
                    content(proxy)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, AeroricSpace.xl)
                        .padding(.bottom, AeroricSpace.l)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                }
                .scrollIndicators(.hidden)
                .scrollBounceBehavior(.basedOnSize)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { shownHeight = $0 }
                .overlay(alignment: .bottom) { if contentHeight > shownHeight + 1 { HairlineDivider() } }
                if let errorText {
                    CapsuleErrorLine(errorText, identifier: "\(identifier).error") { self.errorText = nil }
                        .padding(.horizontal, AeroricSpace.xl)
                        .padding(.top, AeroricSpace.m)
                }
                buttons(proxy)
            }
            .frame(width: 500)
            .frame(maxHeight: room)
            .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }

    private func buttons(_ proxy: ScrollViewProxy) -> some View {
        HStack(spacing: AeroricSpace.m) {
            Text(note)
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(AeroricColor.textTertiary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            Button("取消", action: onCancel)
                .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                .keyboardShortcut(.cancelAction)
                .fixedSize()
                .disabled(saving)
            Button("保存") {
                saving = true
                Task {
                    errorText = await onSave(proxy)
                    saving = false
                }
            }
            .buttonStyle(AeroricCapsuleButtonStyle(.primary))
            .fixedSize()
            .disabled(!ready || saving)
            .accessibilityIdentifier("\(identifier).save")
        }
        .padding(.horizontal, AeroricSpace.xl)
        .padding(.top, AeroricSpace.m)
        .padding(.bottom, AeroricSpace.xl)
    }
}

/// Which project's own files count.
struct ProjectScopePicker: View {
    @Binding var projectID: String?
    let projects: [(id: String, name: String)]
    let help: String
    let identifier: String

    /// `id` while its project is still there: a removed one has no name to show
    /// in the picker, so it must not count either.
    static func known(_ id: String?, in projects: [(id: String, name: String)]) -> String? {
        projects.first { $0.id == id }?.id
    }

    var body: some View {
        CapsulePicker(title: projects.first { $0.id == projectID }?.name ?? "不看项目", systemImage: "folder") {
            Button("不看项目") { projectID = nil }
            if !projects.isEmpty { Divider() }
            ForEach(projects, id: \.id) { project in
                Button(project.name) { projectID = project.id }
            }
        }
        .help(help)
        .accessibilityIdentifier(identifier)
    }
}
