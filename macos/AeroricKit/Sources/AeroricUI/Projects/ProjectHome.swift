import AeroricProtocol
import AppKit
import QuickLook
import SwiftUI

/// 项目首页 (2026-12-22): what the page asks the App.
@MainActor
public protocol ProjectHomeActions: AnyObject {
    func projectDeliverables(projectID: String) async throws -> LiveProjectDeliverables
    /// One version written out whole on this Mac, for Quick Look.
    func exportDeliverable(_ file: LiveDeliveredFile) async throws -> LiveArtifactExport
    /// `nil` clears it. Returns once the project's record shows it.
    func setProjectGoal(projectID: String, goal: String?) async throws
}

/// The project as the page's first lines show it.
public struct ProjectHomeFacts: Equatable, Sendable {
    public var id: String
    public var name: String
    public var path: String
    public var color: String?
    public var goal: String?
    /// "远程项目 · host · path" for a project on an SSH host.
    public var remote: String?

    public init(id: String, name: String, path: String, color: String? = nil, goal: String? = nil,
                remote: String? = nil) {
        self.id = id
        self.name = name
        self.path = path
        self.color = color
        self.goal = goal
        self.remote = remote
    }
}

public enum ProjectHomeText {
    /// The host's limit (`GOAL_MAX_CHARS`), counted the way it counts.
    public static let goalLimit = 200
    public static let goalPrompt = "写一句：这个项目要做成什么"
    public static let results = "最近成果"

    /// Why `goal` cannot be saved; nil when it can.
    public static func goalProblem(_ goal: String) -> String? {
        let count = goal.trimmingCharacters(in: .whitespacesAndNewlines).unicodeScalars.count
        return count > goalLimit ? "最多 \(goalLimit) 个字，现在是 \(count) 个" : nil
    }

    /// What a session delivered besides the files its row names.
    public static func rest(_ row: LiveSessionDeliverables) -> String? {
        var changed: [String] = []
        if row.codeFiles > 0 { changed.append("\(row.codeFiles) 个代码文件") }
        if row.otherFiles > 0 { changed.append("\(row.otherFiles) 个其他文件") }
        var parts: [String] = []
        if row.moreFiles > 0 { parts.append("等 \(row.files.count + row.moreFiles) 个文件") }
        if !changed.isEmpty { parts.append("改了 " + changed.joined(separator: "、")) }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// The file's name; with the folders it takes to tell it from the others
    /// of its row (three `README.md` in one session).
    public static func file(_ file: LiveDeliveredFile, among row: [LiveDeliveredFile] = []) -> String {
        let parts = file.path.split(separator: "/").map(String.init)
        let others = row.filter { $0.id != file.id }.map { $0.path.split(separator: "/").map(String.init) }
        var shown = 1
        while shown < parts.count, others.contains(where: { $0.suffix(shown) == parts.suffix(shown) }) { shown += 1 }
        let name = parts.isEmpty ? file.path : parts.suffix(shown).joined(separator: "/")
        return file.version > 1 ? "\(name) · 第 \(file.version) 版" : name
    }

    /// `~/Projects/stats` instead of the whole path.
    public static func path(_ facts: ProjectHomeFacts) -> String {
        facts.remote ?? (facts.path as NSString).abbreviatingWithTildeInPath
    }
}

/// One project's deliverables and what the page is doing with them.
@MainActor
@Observable
public final class ProjectHomeStore {
    public let projectID: String
    public private(set) var sessions: [LiveSessionDeliverables] = []
    public private(set) var unavailable: String?
    /// False until the first answer: "nothing yet" is not said before then.
    public private(set) var loaded = false
    public var errorText: String?
    public var goalError: String?
    /// A deliverable shown with Quick Look.
    public var previewURL: URL?
    @ObservationIgnored private let actions: any ProjectHomeActions

    public init(projectID: String, actions: any ProjectHomeActions) {
        self.projectID = projectID
        self.actions = actions
    }

    /// A failed read keeps what is shown and says so.
    public func load() async {
        do {
            let page = try await actions.projectDeliverables(projectID: projectID)
            guard !Task.isCancelled else { return }
            sessions = page.sessions
            unavailable = page.unavailable
            errorText = nil
            loaded = true
        } catch {
            guard !Task.isCancelled else { return }
            errorText = "读取成果失败：\(error)"
        }
    }

    public func open(_ file: LiveDeliveredFile) async {
        do {
            previewURL = URL(fileURLWithPath: try await actions.exportDeliverable(file).path)
        } catch {
            errorText = "打不开 \(file.name)：\(error)"
        }
    }

    /// False keeps the editor open with why.
    public func saveGoal(_ text: String, was old: String?) async -> Bool {
        let goal = text.trimmingCharacters(in: .whitespacesAndNewlines)
        goalError = ProjectHomeText.goalProblem(goal)
        guard goalError == nil else { return false }
        guard goal != old ?? "" else { return true }
        do {
            try await actions.setProjectGoal(projectID: projectID, goal: goal.isEmpty ? nil : goal)
            return true
        } catch {
            goalError = "没保存下来：\(error)"
            return false
        }
    }
}

/// 项目首页: the goal, what needs you, what runs, what came out. A part
/// with nothing in it is not there at all.
public struct ProjectHomePage<Work: View>: View {
    let facts: ProjectHomeFacts
    /// Changes when the project's sessions do; the deliverables are read again.
    let revision: Int
    let sessionTitle: (String) -> String?
    let onNewSession: () -> Void
    let onOpenSession: (String) -> Void
    let work: Work
    @State private var store: ProjectHomeStore
    @State private var copied = false

    public init(facts: ProjectHomeFacts, revision: Int, actions: any ProjectHomeActions,
                sessionTitle: @escaping (String) -> String?, onNewSession: @escaping () -> Void,
                onOpenSession: @escaping (String) -> Void, @ViewBuilder work: () -> Work) {
        self.facts = facts
        self.revision = revision
        self.sessionTitle = sessionTitle
        self.onNewSession = onNewSession
        self.onOpenSession = onOpenSession
        self.work = work()
        _store = State(initialValue: ProjectHomeStore(projectID: facts.id, actions: actions))
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                header
                ProjectGoalLine(goal: facts.goal, store: store)
                    .padding(.top, AeroricSpace.l)
                work
                results
            }
            .padding(.horizontal, AeroricSpace.xxxl)
            .padding(.top, AeroricSpace.xxl)
            .padding(.bottom, AeroricSpace.huge)
            .frame(maxWidth: 760 + AeroricSpace.xxxl * 2, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .scrollIndicators(.never)
        .background(AeroricColor.canvas)
        .task(id: revision) { await store.load() }
        .quickLookPreview($store.previewURL)
        .accessibilityIdentifier("project.home")
    }

    private var header: some View {
        HStack(spacing: AeroricSpace.m) {
            Image(systemName: "folder")
                .font(.system(size: AeroricType.title))
                .foregroundStyle(ProjectColor.color(facts.color) ?? AeroricColor.textSecondary)
                .accessibilityHidden(true)
            Text(facts.name)
                .font(.system(size: AeroricType.largeTitle, weight: .semibold))
                .foregroundStyle(AeroricColor.text)
                .lineLimit(1)
                .truncationMode(.middle)
                .layoutPriority(1)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("project.home.title")
            Button(action: copyPath) {
                Text(copied ? "已复制" : ProjectHomeText.path(facts))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            .buttonStyle(.plain)
            .help("复制路径：\(facts.path)")
            .accessibilityLabel("复制路径")
            .accessibilityIdentifier("project.home.path")
            Spacer(minLength: AeroricSpace.m)
            Button(action: onNewSession) { Label("新建会话", systemImage: "square.and.pencil") }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .fixedSize()
                .accessibilityIdentifier("project.home.new")
        }
    }

    private func copyPath() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(facts.path, forType: .string)
        copied = true
        Task {
            try? await Task.sleep(for: .seconds(1.5))
            copied = false
        }
    }

    @ViewBuilder private var results: some View {
        if let error = store.errorText {
            CapsuleErrorLine(error, identifier: "project.home.error") { store.errorText = nil }
                .padding(.top, AeroricSpace.xxl)
        }
        if store.loaded, !store.sessions.isEmpty || store.unavailable != nil {
            VStack(alignment: .leading, spacing: AeroricSpace.s) {
                // The same head as the lanes above, without a count.
                HStack(spacing: AeroricSpace.s) {
                    Circle().fill(WorkLook.laneColor(.done)).frame(width: 7, height: 7)
                    Text(ProjectHomeText.results)
                        .font(.system(size: AeroricType.body, weight: .semibold))
                        .foregroundStyle(AeroricColor.text)
                        .accessibilityAddTraits(.isHeader)
                }
                .padding(.horizontal, AeroricSpace.s)
                .padding(.top, AeroricSpace.xxl)
                if let reason = store.unavailable {
                    Text(reason)
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .padding(.horizontal, AeroricSpace.s)
                }
                ForEach(store.sessions) { row in
                    ProjectResultRow(row: row, title: sessionTitle(row.taskId) ?? "会话",
                                     onOpen: { onOpenSession(row.taskId) },
                                     onFile: { file in Task { await store.open(file) } })
                }
            }
        }
    }
}

/// The 目标: reads as text, a click edits it; Return or a click elsewhere
/// saves, Esc leaves it as it was.
private struct ProjectGoalLine: View {
    let goal: String?
    let store: ProjectHomeStore
    @State private var editing = false
    @State private var saving = false
    @State private var draft = ""
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.xs) {
            if editing {
                TextField(ProjectHomeText.goalPrompt, text: $draft, axis: .vertical)
                    .textFieldStyle(.plain)
                    .font(.system(size: AeroricType.headline))
                    .foregroundStyle(AeroricColor.text)
                    .lineLimit(1 ... 6)
                    .focused($focused)
                    .onSubmit(commit)
                    .onExitCommand {
                        store.goalError = nil
                        editing = false
                    }
                    .onChange(of: focused) { _, now in if !now, editing { commit() } }
                    .onAppear { focused = true }
                    .accessibilityIdentifier("project.home.goal.field")
            } else {
                Button {
                    draft = goal ?? ""
                    editing = true
                } label: {
                    Text(goal ?? ProjectHomeText.goalPrompt)
                        .font(.system(size: AeroricType.headline))
                        .foregroundStyle(goal == nil ? AeroricColor.textTertiary : AeroricColor.text)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(goal == nil ? "只给你自己看，不会告诉 Agent" : "点一下修改。只给你自己看，不会告诉 Agent")
                .accessibilityLabel(goal.map { "目标：\($0)" } ?? "写目标")
                .accessibilityIdentifier("project.home.goal")
            }
            if let error = store.goalError {
                Text(error)
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.danger)
                    .accessibilityIdentifier("project.home.goal.error")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func commit() {
        // Return also drops the focus: one save, not two.
        guard editing, !saving else { return }
        saving = true
        Task {
            if await store.saveGoal(draft, was: goal) { editing = false }
            saving = false
        }
    }
}

/// One session's row in 最近成果.
private struct ProjectResultRow: View {
    let row: LiveSessionDeliverables
    let title: String
    let onOpen: () -> Void
    let onFile: (LiveDeliveredFile) -> Void
    @State private var hovered = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: WorkLook.cardRadius, style: .continuous)
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            HStack(spacing: AeroricSpace.m) {
                Text(title)
                    .font(.system(size: AeroricType.body, weight: .medium))
                    .foregroundStyle(AeroricColor.text)
                    .lineLimit(1)
                Spacer(minLength: AeroricSpace.m)
                // Only code: one line says it all.
                if row.files.isEmpty { restText }
                Text(WorkLook.time(row.atMs) ?? "")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .fixedSize()
            }
            if !row.files.isEmpty {
                WorkFlow(spacing: AeroricSpace.s) {
                    ForEach(row.files) { file in
                        Button { onFile(file) } label: {
                            Label(ProjectHomeText.file(file, among: row.files), systemImage: ArtifactText.symbol(file.kind))
                                .labelStyle(.titleAndIcon)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                        .help(file.path)
                        .accessibilityIdentifier("project.home.file.\(file.artifactId)")
                    }
                    restText.frame(height: 24)
                }
            }
        }
        .monospacedDigit()
        .padding(.horizontal, AeroricSpace.xl)
        .padding(.vertical, AeroricSpace.l)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(WorkLook.cardFill, in: shape)
        .background(hovered ? AeroricColor.hover : .clear, in: shape)
        .overlay { shape.strokeBorder(hovered ? AeroricColor.separator3 : AeroricColor.separator1, lineWidth: 1) }
        .contentShape(shape)
        .onTapGesture(perform: onOpen)
        .onHover { hovered = $0 }
        .help(title)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(title)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { onOpen() }
        .accessibilityIdentifier("project.home.session.\(row.taskId)")
    }

    @ViewBuilder private var restText: some View {
        if let rest = ProjectHomeText.rest(row) {
            Text(rest)
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(AeroricColor.textTertiary)
                .lineLimit(1)
        }
    }
}
