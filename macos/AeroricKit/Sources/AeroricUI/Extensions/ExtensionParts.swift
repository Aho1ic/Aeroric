import AeroricProtocol
import AppKit
import SwiftUI

// The pieces the tabs of the 扩展 page share: one centred column, rows parted
// by hairlines, and detail that opens under a row.

/// The page's reading column.
struct ExtensionColumn<Content: View>: View {
    @ViewBuilder let content: () -> Content

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0, content: content)
                .frame(maxWidth: NativePanelGeometry.mainShell.readingColumnWidth, alignment: .leading)
                .padding(.horizontal, AeroricSpace.xxxl)
                .padding(.top, AeroricSpace.xl)
                .padding(.bottom, AeroricSpace.huge)
                .frame(maxWidth: .infinity)
        }
        .scrollIndicators(.hidden)
    }
}

/// One line under the tabs: what this tab is about.
struct ExtensionNote: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(.system(size: AeroricType.caption))
            .foregroundStyle(AeroricColor.textTertiary)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// A group's heading: its name, how many, and what can be done with the whole.
struct ExtensionHeading<Trailing: View>: View {
    let title: String
    var count: Int?
    var detail: String?
    @ViewBuilder let trailing: () -> Trailing

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.s) {
            Text(title)
                .font(.system(size: AeroricType.body, weight: .semibold))
                .foregroundStyle(AeroricColor.text)
                .lineLimit(1)
                .layoutPriority(1)
                .accessibilityAddTraits(.isHeader)
            if let count {
                Text("\(count)")
                    .font(.system(size: AeroricType.caption).monospacedDigit())
                    .foregroundStyle(AeroricColor.textTertiary)
            }
            if let detail {
                Text(detail)
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(detail)
            }
            Spacer(minLength: AeroricSpace.m)
            trailing()
        }
        .frame(minHeight: 24)
    }
}

extension ExtensionHeading where Trailing == EmptyView {
    init(title: String, count: Int? = nil, detail: String? = nil) {
        self.init(title: title, count: count, detail: detail) { EmptyView() }
    }
}

/// The chevron's width, so a row that does not open lines up with one that does.
private let chevronWidth: CGFloat = 12

/// Name and one line under it; a click opens the detail.
struct ExtensionRow<Title: View, Trailing: View, Detail: View>: View {
    let label: String
    let identifier: String
    /// Nil: the row does not open.
    var open: Binding<Bool>?
    @ViewBuilder let title: () -> Title
    @ViewBuilder let trailing: () -> Trailing
    @ViewBuilder let detail: () -> Detail
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var isOpen: Bool { open?.wrappedValue ?? false }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: AeroricSpace.l) {
                if let open {
                    Button {
                        withAnimation(AeroricMotion.animation(AeroricMotion.standard, reduceMotion: reduceMotion)) {
                            open.wrappedValue.toggle()
                        }
                    } label: { head }
                        .buttonStyle(.plain)
                        .accessibilityLabel(label)
                        .accessibilityValue(isOpen ? "已展开" : "已收起")
                        .accessibilityIdentifier("\(identifier).open")
                } else {
                    head
                }
                trailing()
            }
            .frame(minHeight: 52)
            if isOpen {
                detail()
                    .padding(.leading, chevronWidth + AeroricSpace.m)
                    .padding(.bottom, AeroricSpace.l)
                    .transition(.opacity)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }

    private var head: some View {
        HStack(spacing: AeroricSpace.m) {
            Image(systemName: "chevron.right")
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(AeroricColor.textTertiary)
                .rotationEffect(.degrees(isOpen ? 90 : 0))
                .frame(width: chevronWidth)
                .opacity(open == nil ? 0 : 1)
                .accessibilityHidden(true)
            title()
            Spacer(minLength: 0)
        }
        // Enough to read a name; the rest of the row takes what is over.
        .frame(minWidth: 170, maxWidth: .infinity)
        .contentShape(Rectangle())
    }
}

/// A row's name and its quieter second line.
struct ExtensionTitle: View {
    let name: String
    var badge: String?
    let line: String
    /// Said after the line and never cut off.
    var tail: String?
    var dimmed = false
    var help: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: AeroricSpace.s) {
                Text(name)
                    .font(.system(size: AeroricType.body, weight: .medium))
                    .foregroundStyle(dimmed ? AeroricColor.textTertiary : AeroricColor.text)
                if let badge {
                    Text(badge)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.warning)
                        .fixedSize()
                }
            }
            .lineLimit(1)
            HStack(spacing: 0) {
                Text(line).truncationMode(.tail)
                if let tail { Text(" · \(tail)").fixedSize() }
            }
            .font(.system(size: AeroricType.caption))
            .foregroundStyle(dimmed ? AeroricColor.textTertiary : AeroricColor.textSecondary)
            .lineLimit(1)
        }
        .help(help ?? line)
    }
}

/// Who gets it: a tick or a dash before each name, never colour alone.
struct AgentMarks: View {
    let marks: [AgentMark]

    var body: some View {
        HStack(spacing: AeroricSpace.l) {
            ForEach(marks) { mark in
                HStack(spacing: 3) {
                    Image(systemName: mark.ready ? "checkmark" : "minus")
                        .font(.system(size: 8, weight: .bold))
                        .frame(width: 9)
                    Text(mark.title)
                }
                .foregroundStyle(mark.ready ? AeroricColor.textSecondary : AeroricColor.textTertiary)
                .help(mark.help)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(mark.ready ? "\(mark.title) 能用" : "\(mark.title) 用不上")
                .accessibilityHint(mark.help)
            }
        }
        .font(.system(size: AeroricType.caption))
        .lineLimit(1)
        .fixedSize()
    }
}

/// A label on the left, its value beside it, all values on one edge.
struct ExtensionFacts<Rows: View>: View {
    @ViewBuilder let rows: () -> Rows

    var body: some View {
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: AeroricSpace.l, verticalSpacing: AeroricSpace.s,
             content: rows)
            .font(.system(size: AeroricType.caption))
            .foregroundStyle(AeroricColor.textSecondary)
    }
}

struct ExtensionFact: View {
    let label: String
    let value: String
    var monospaced = false
    /// A tick or a dash before the value.
    var ready: Bool?

    var body: some View {
        GridRow {
            Text(label)
                .foregroundStyle(AeroricColor.textTertiary)
                .lineLimit(1)
                .fixedSize()
            HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.xs) {
                if let ready {
                    Image(systemName: ready ? "checkmark" : "minus")
                        .font(.system(size: 8, weight: .bold))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .frame(width: 9)
                        .accessibilityLabel(ready ? "能用" : "用不上")
                }
                Text(value)
                    .font(monospaced ? AeroricType.mono(AeroricType.caption) : .system(size: AeroricType.caption))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// The reasons behind a row's marks.
struct ExtensionReasons: View {
    let marks: [AgentMark]

    var body: some View {
        ForEach(Array(AgentMark.lines(marks).enumerated()), id: \.offset) { _, line in
            ExtensionFact(label: line.label, value: line.why, ready: line.ready)
        }
    }
}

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
