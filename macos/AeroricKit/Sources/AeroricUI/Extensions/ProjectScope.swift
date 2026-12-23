import AeroricProtocol
import SwiftUI

/// A project whose files are on this Mac, as the scope control shows it.
public typealias PackProject = (id: String, name: String, path: String)

/// 在哪些项目里用, as a sheet holds it before it is saved.
public struct PackScopeDraft: Equatable, Sendable {
    public var limited: Bool
    /// Kept while 所有项目 is picked, so going back does not start over.
    public private(set) var chosen: [String]
    /// Nil was every project.
    private let was: [String]?

    public init(_ projects: [String]? = nil) {
        limited = projects != nil
        chosen = projects ?? []
        was = projects
    }

    public mutating func toggle(_ id: String) {
        if let index = chosen.firstIndex(of: id) { chosen.remove(at: index) } else { chosen.append(id) }
    }

    public var problem: String? { limited && chosen.isEmpty ? "至少选一个项目" : nil }

    /// What to save; nil when it is as it was.
    public var change: LivePackScope? {
        if limited { return Set(chosen) == was.map(Set.init) ? nil : .projects(chosen) }
        return was == nil ? nil : .all
    }

    public struct Chip: Equatable, Identifiable {
        public var id: String
        public var title: String
        public var help: String
    }

    /// The projects to pick from, then those listed that are gone. One of
    /// these stays while the sheet is open, so taking it off can be undone.
    public func chips(_ projects: [PackProject]) -> [Chip] {
        projects.map { Chip(id: $0.id, title: ScopeText.title($0, among: projects), help: homePath($0.path)) }
            + (was ?? []).filter { id in !projects.contains { $0.id == id } }
            .map { Chip(id: $0, title: "项目已移除", help: "这个项目已经不在 Aeroric 里了") }
    }
}

/// The words of a pack that is not for every project.
public enum ScopeText {
    /// Projects of one name are told apart by the folder they are in, else by
    /// the whole path.
    public static func title(_ project: PackProject, among projects: [PackProject]) -> String {
        let namesakes = projects.filter { $0.name == project.name }
        guard namesakes.count > 1 else { return project.name }
        let parent = { (path: String) in ((path as NSString).deletingLastPathComponent as NSString).lastPathComponent }
        let parents = Set(namesakes.map { parent($0.path) })
        return "\(project.name) · " + (parents.count == namesakes.count ? parent(project.path) : homePath(project.path))
    }

    /// "只在 2 个项目", for a row; nil when it is for every project.
    public static func short(_ ids: [String]?, _ projects: [PackProject]) -> String? {
        guard let ids else { return nil }
        if ids.isEmpty { return "没有选项目" }
        return nobody(ids, projects) ?? "只在 \(projects.filter { ids.contains($0.id) }.count) 个项目"
    }

    /// Why no session gets it although it is for some projects: they are gone.
    /// The host does not know that and still answers for one of them.
    public static func nobody(_ ids: [String]?, _ projects: [PackProject]) -> String? {
        guard let ids, !ids.isEmpty, !projects.contains(where: { ids.contains($0.id) }) else { return nil }
        return "选的项目都已移除"
    }

    /// "Aeroric、dbx，另有 1 个已移除"; nil when `short` says it all.
    public static func names(_ ids: [String]?, _ projects: [PackProject]) -> String? {
        let here = projects.filter { (ids ?? []).contains($0.id) }
        guard let ids, !here.isEmpty else { return nil }
        let gone = ids.count - here.count
        return here.map { title($0, among: projects) }.joined(separator: "、") + (gone > 0 ? "，另有 \(gone) 个已移除" : "")
    }
}

/// 所有项目, or the ones ticked.
struct ProjectScopeField: View {
    @Binding var scope: PackScopeDraft
    let projects: [PackProject]
    let identifier: String

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            CapsuleSlider(selection: $scope.limited, groupTitle: "在哪些项目里用", mode: .titleOnly, identifier: identifier,
                          segments: [.init(value: false, title: "所有项目"), .init(value: true, title: "只在选中的项目")])
                .fixedSize()
            if scope.limited {
                let chips = scope.chips(projects)
                if chips.isEmpty {
                    Text("还没有这台 Mac 上的项目")
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                } else {
                    FlowLayout(spacing: AeroricSpace.s) { ForEach(chips, content: chipButton) }
                }
            }
        }
    }

    private func chipButton(_ chip: PackScopeDraft.Chip) -> some View {
        let on = scope.chosen.contains(chip.id)
        return Button { scope.toggle(chip.id) } label: {
            Text(chip.title).lineLimit(1).truncationMode(.middle).frame(maxWidth: 260)
        }
        .buttonStyle(AeroricChipStyle(selected: on))
        .help(chip.help)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier("\(identifier).\(chip.id)")
    }
}

/// 在哪些项目里用…, from the menu of a server or a pack.
struct ScopeSheet: View {
    let pack: LivePack
    let projects: [PackProject]
    @State var scope: PackScopeDraft
    var room = CGFloat.infinity
    let onCancel: () -> Void
    /// Nil when saved, else why not.
    let onSave: (LivePackScope) async -> String?

    var body: some View {
        SavingSheet(title: "“\(pack.name)”在哪些项目里用", note: scope.problem ?? "改动在会话下次启动时生效。",
                    room: room, ready: scope.problem == nil && scope.change != nil, identifier: "extensions.scope",
                    onCancel: onCancel) { _ in
            guard let change = scope.change else { return nil }
            return await onSave(change)
        } content: { _ in
            ProjectScopeField(scope: $scope, projects: projects, identifier: "extensions.scope.projects")
        }
    }
}
