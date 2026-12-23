import AeroricProtocol
import SwiftUI

/// 扩展 → 插件: capability packs (H6, 2026-11-21), installed once for every
/// harness, and the plugins of Claude Code, which only it loads.
struct PluginsTab: View {
    let book: ExtensionsBook
    let packs: PackBook
    let projects: [PackProject]
    @Binding var sheet: ServerSheet?
    @State var open: Set<String> = []
    @State private var confirming: LivePack?
    @State private var removing: LivePack?

    var body: some View {
        ExtensionColumn {
            ExtensionNote(PluginText.packs)
                .padding(.bottom, AeroricSpace.l)
            packSection
                .padding(.bottom, AeroricSpace.huge)
            pluginSection
        }
        .task(id: packs.generation) { await packs.refresh() }
        .task(id: book.generation) { await book.loadPlugins() }
        .packDialogs(book: packs, confirming: $confirming, removing: $removing)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.plugins")
    }

    // MARK: 能力包

    private var packSection: some View {
        let shown = packs.overview.packs.filter { !$0.pack.isSingleServer }
        return VStack(alignment: .leading, spacing: 0) {
            ExtensionHeading(title: "能力包", count: shown.isEmpty ? nil : shown.count)
                .padding(.bottom, AeroricSpace.xs)
            HairlineDivider()
            if let error = packs.errorText {
                CapsuleErrorLine(error, identifier: "extensions.packs.error") { packs.errorText = nil }
                    .padding(.vertical, AeroricSpace.m)
            }
            if !packs.loaded {
                if packs.errorText == nil { quiet("读取中…") }
            } else if shown.isEmpty {
                quiet("还没有。能力包是一个含 pack.json 的文件夹，点右上角导入。")
            }
            ForEach(shown) { view in
                packRow(view)
                if view.id != shown.last?.id { HairlineDivider() }
            }
            BrokenPacks(broken: packs.overview.broken, identifier: "extensions.packs.broken")
        }
    }

    private func packRow(_ view: LivePackView) -> some View {
        let pack = view.pack
        let names = ScopeText.names(pack.projects, projects)
        return ExtensionRow(label: pack.name, identifier: "extensions.pack.\(pack.id)", open: binding("pack.\(pack.id)")) {
            ExtensionTitle(name: pack.name, badge: view.trusted ? nil : "待确认来源",
                           line: "\(PackText.contents(pack)) · \(PackText.source(pack))",
                           tail: ScopeText.short(pack.projects, projects), dimmed: !pack.enabled,
                           help: [pack.description.isEmpty ? PackText.source(pack) : pack.description,
                                  names.map { "项目：\($0)" }].compactMap { $0 }.joined(separator: "\n"))
        } trailing: {
            HStack(spacing: AeroricSpace.l) {
                if !view.trusted {
                    Button("确认来源") { confirming = pack }
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                        .fixedSize()
                        .help("先看它会运行什么、连接哪里，再确认")
                        .accessibilityIdentifier("extensions.pack.confirm.\(pack.id)")
                }
                PackSwitch(book: packs, pack: pack).frame(width: 30)
                Menu {
                    Button("在哪些项目里用…") { sheet = .scope(pack) }
                    if view.trusted && pack.sourceKind == "local" {
                        Button("撤销确认") { Task { await packs.setConfirmed(pack.id, false) } }
                    }
                    Button("删除…", role: .destructive) { removing = pack }
                } label: {
                    Image(systemName: "ellipsis").frame(width: 20, height: 24).contentShape(Rectangle())
                }
                .labelledMenuStyle()
                .foregroundStyle(AeroricColor.textSecondary)
                .fixedSize()
                .accessibilityLabel("\(pack.name) 的更多操作")
                .accessibilityIdentifier("extensions.pack.menu.\(pack.id)")
            }
        } detail: {
            packDetail(view)
        }
    }

    private func packDetail(_ view: LivePackView) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            if !view.pack.description.isEmpty {
                Text(view.pack.description)
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            // One grid, so the reasons of every item start on the same edge.
            let items = PackItems.of(view)
            let scope = ScopeText.short(view.pack.projects, projects)
            let nobody = ScopeText.nobody(view.pack.projects, projects)
            ExtensionFacts {
                if let scope {
                    ExtensionFact(label: "项目", value: ScopeText.names(view.pack.projects, projects) ?? scope)
                }
                ForEach(items) { item in
                    HStack(spacing: AeroricSpace.s) {
                        Text(item.kind == "hook" ? HookText.event(item.name) : item.name).foregroundStyle(AeroricColor.text)
                        Text(PackText.kind(item.kind)).foregroundStyle(AeroricColor.textTertiary)
                    }
                    .padding(.top, item.id == items.first?.id && scope == nil ? 0 : AeroricSpace.m)
                    ExtensionReasons(marks: AgentMark.blocked(item.marks, nobody))
                }
            }
        }
    }

    // MARK: Claude Code 插件

    private var pluginSection: some View {
        VStack(alignment: .leading, spacing: 0) {
            ExtensionHeading(title: "Claude Code 里装的插件",
                             count: (book.plugins?.plugins.isEmpty ?? true) ? nil : book.plugins?.plugins.count)
            ExtensionNote("只有直连的 Claude 会话会加载它们。安装、更新和开关在 Claude Code 里做，这里还不能装。")
                .padding(.bottom, AeroricSpace.m)
            HairlineDivider()
            if let error = book.pluginsError {
                CapsuleErrorLine(error, identifier: "extensions.plugins.error") { book.clearPluginsError() }
                    .padding(.vertical, AeroricSpace.m)
            }
            if let list = book.plugins {
                if let problem = list.problem {
                    Label(problem, systemImage: "exclamationmark.triangle")
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.warning)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.vertical, AeroricSpace.m)
                } else if list.plugins.isEmpty {
                    quiet("没有装插件。")
                }
                ForEach(Array(list.plugins.enumerated()), id: \.offset) { index, plugin in
                    pluginRow(plugin, index: index)
                    if index != list.plugins.count - 1 { HairlineDivider() }
                }
            } else if book.pluginsError == nil {
                quiet("读取中…")
            }
        }
    }

    private func pluginRow(_ plugin: LivePlugin, index: Int) -> some View {
        ExtensionRow(label: plugin.name, identifier: "extensions.plugin.\(index)", open: nil) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.m) {
                    Text(plugin.name)
                        .font(.system(size: AeroricType.body, weight: .medium))
                        .foregroundStyle(plugin.enabled ? AeroricColor.text : AeroricColor.textTertiary)
                    Text(PluginText.origin(plugin))
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                }
                HStack(spacing: AeroricSpace.m) {
                    if let contents = PluginText.contents(plugin) {
                        Text(contents).foregroundStyle(plugin.enabled ? AeroricColor.textSecondary : AeroricColor.textTertiary)
                    }
                    if let problem = plugin.problem {
                        Text(problem).foregroundStyle(AeroricColor.warning).help(problem)
                    }
                }
                .font(.system(size: AeroricType.caption))
            }
            .lineLimit(1)
        } trailing: {
            HStack(spacing: AeroricSpace.l) {
                Text(plugin.enabled ? "已启用" : "已停用")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(plugin.enabled ? AeroricColor.textSecondary : AeroricColor.textTertiary)
                    .fixedSize()
                if !plugin.path.isEmpty {
                    RevealButton(path: plugin.path, identifier: "extensions.plugin.reveal.\(index)")
                }
            }
        } detail: {
            EmptyView()
        }
    }

    private func quiet(_ text: String) -> some View {
        Text(text)
            .font(.system(size: AeroricType.secondary))
            .foregroundStyle(AeroricColor.textTertiary)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.vertical, AeroricSpace.l)
    }

    private func binding(_ id: String) -> Binding<Bool> {
        Binding(get: { open.contains(id) }, set: { if $0 { open.insert(id) } else { open.remove(id) } })
    }
}

/// A pack's things turned round: each once, with who gets it.
struct PackItems: Identifiable, Equatable {
    let kind: String
    let name: String
    let marks: [AgentMark]
    var id: String { "\(kind).\(name)" }

    static func of(_ view: LivePackView) -> [PackItems] {
        var order: [String] = []
        var found: [String: (kind: String, name: String, places: [(place: String, ready: Bool, why: String)])] = [:]
        for place in view.places {
            for item in place.items {
                let key = "\(item.kind).\(item.name)"
                if found[key] == nil {
                    order.append(key)
                    found[key] = (item.kind, item.name, [])
                }
                found[key]?.places.append((place: place.place, ready: item.ready, why: PackText.basis(item, of: view.pack)))
            }
        }
        return order.compactMap { key in
            found[key].map { PackItems(kind: $0.kind, name: $0.name, marks: AgentMark.fold($0.places)) }
        }
    }
}
