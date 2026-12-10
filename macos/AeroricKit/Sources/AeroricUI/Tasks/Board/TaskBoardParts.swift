import SwiftUI

// 2026-12-10: the board and list moved to `WorkBoardView` (任务、需要我处理
// and 待办 on one page); the pieces below are still shared.

/// Project tint dot + name · Agent glyph · relative time.
struct TaskMetaLine: View {
    let task: TaskStore.TaskEntry
    let projectName: String?

    static let tints: [Color] = [
        Color(red: 0.42, green: 0.56, blue: 0.86), Color(red: 0.36, green: 0.68, blue: 0.56),
        Color(red: 0.80, green: 0.58, blue: 0.36), Color(red: 0.66, green: 0.50, blue: 0.82),
        Color(red: 0.82, green: 0.46, blue: 0.52), Color(red: 0.46, green: 0.66, blue: 0.74),
    ]

    var body: some View {
        HStack(spacing: AeroricSpace.s) {
            Circle().fill(Self.tints[ProjectTint.index(for: task.projectID)]).frame(width: 7, height: 7)
            Text(projectName ?? "未知项目").lineLimit(1)
            Text("·")
            HarnessLogo(harness: task.harness, agent: task.agent, size: 12)
            if let date = TaskBoard.date(of: task) {
                Text("·")
                Text(RelativeTime.short(date))
            }
        }
        .font(.system(size: AeroricType.caption))
        .foregroundStyle(AeroricColor.textTertiary)
    }
}

/// A project as the task page groups it (T1, 2026-10-28).
public struct TaskBoardProject: Identifiable, Equatable, Sendable {
    public var id: String
    public var name: String
    public var color: String?
    public var group: String?
    public var remote: Bool
    public init(id: String, name: String, color: String? = nil, group: String? = nil, remote: Bool = false) {
        self.id = id
        self.name = name
        self.color = color
        self.group = group
        self.remote = remote
    }
}

/// The list mode's layout: groups → projects → tasks, in the sidebar's order.
enum TaskListLayout {
    struct ProjectBlock: Identifiable {
        let project: TaskBoardProject
        let tasks: [TaskStore.TaskEntry]
        var id: String { project.id }
    }

    struct GroupBlock: Identifiable {
        let name: String
        let projects: [ProjectBlock]
        var id: String { name }
    }

    static func groups(_ tasks: [TaskStore.TaskEntry], projects: [TaskBoardProject]) -> [GroupBlock] {
        let known = Set(projects.map(\.id))
        var all = projects
        for id in Set(tasks.map(\.projectID)).subtracting(known).sorted() {
            all.append(TaskBoardProject(id: id, name: "其他项目"))
        }
        let blocks = all.compactMap { project -> ProjectBlock? in
            let rows = TaskBoard.sorted(tasks.filter { $0.projectID == project.id })
            return rows.isEmpty ? nil : ProjectBlock(project: project, tasks: rows)
        }
        var names = [""]
        for block in blocks { if let group = block.project.group, !names.contains(group) { names.append(group) } }
        return names.compactMap { name in
            let inGroup = blocks.filter { ($0.project.group ?? "") == name }
            return inGroup.isEmpty ? nil : GroupBlock(name: name, projects: inGroup)
        }
    }

    /// The row's second line: who answers it, the model, the branch, the
    /// change size and when it last moved. Missing facts are left out.
    static func meta(_ task: TaskStore.TaskEntry, remote: Bool, preset: String?) -> String {
        var parts: [String] = [preset ?? (remote ? "远程自带登录" : "本机登录")]
        if let model = task.model, !model.isEmpty { parts.append(model) }
        if let branch = task.worktreeBranch, !branch.isEmpty { parts.append("分支 \(branch)") }
        if let added = task.additions, let removed = task.deletions, added + removed > 0 {
            parts.append("+\(added) −\(removed)")
        }
        if let date = TaskBoard.date(of: task) { parts.append(RelativeTime.short(date)) }
        return parts.joined(separator: " · ")
    }
}

/// A task's status as a small text capsule (T2).
struct TaskStatusTag: View {
    let status: String

    static func tint(_ status: String) -> Color {
        switch status {
        case "running", "pending", "detached": AeroricColor.accent
        case "input_required": AeroricColor.warning
        case "done": AeroricColor.success
        case "failed": AeroricColor.danger
        default: AeroricColor.textTertiary
        }
    }

    var body: some View {
        Text(SessionStatusDot.label(status))
            .font(.system(size: AeroricType.caption, weight: .medium))
            .foregroundStyle(Self.tint(status))
            .padding(.horizontal, AeroricSpace.m)
            .padding(.vertical, 2)
            .background(Self.tint(status).opacity(0.13), in: Capsule(style: .continuous))
            .fixedSize()
    }
}
