import AeroricProtocol
import SwiftUI

/// 扩展 → 插件: capability packs (H6, 2026-11-21), installed once for every
/// harness, and the plugins of Claude Code, which only it loads.
struct PluginsTab: View {
    enum Pick: Hashable {
        case pack(String)
        /// What it is, not where it stands: the list can change under it.
        case plugin(String)
    }

    struct Plugin: Identifiable {
        let id: String
        let plugin: LivePlugin

        /// One plugin can be there twice, for two projects.
        static func list(_ plugins: [LivePlugin]) -> [Plugin] {
            var seen: [String: Int] = [:]
            return plugins.map { plugin in
                let key = [plugin.name, plugin.marketplace, plugin.scope, plugin.path].joined(separator: "\u{1}")
                seen[key, default: 0] += 1
                return Plugin(id: "\(key)\u{1}\(seen[key] ?? 0)", plugin: plugin)
            }
        }
    }

    let book: ExtensionsBook
    let packs: PackBook
    let projects: [PackProject]
    @Binding var sheet: ServerSheet?
    /// Opens the sheet that installs one; nil asks for a Git address.
    var install: (LivePluginSource?) -> Void = { _ in }
    @State var picked: Pick?
    @State private var confirming: LivePack?
    @State private var removing: LivePack?

    var body: some View {
        let shown = packs.overview.packs.filter { !$0.pack.isSingleServer && !$0.pack.isOwnHook }
        let plugins = Plugin.list(book.plugins?.plugins ?? [])
        let error = packs.errorText.map { ExtensionError(text: $0, identifier: "extensions.packs.error") { packs.errorText = nil } }
            ?? book.pluginsError.map { ExtensionError(text: $0, identifier: "extensions.plugins.error") { book.clearPluginsError() } }
        let pick = Binding(get: { picked.flatMap { exists($0, shown, plugins) ? $0 : nil } }, set: { picked = $0 })
        Group {
            if packs.loaded {
                ExtensionBoard(picked: pick, error: error, identifier: "extensions.plugins.board") {
                    packSection(shown)
                    pluginSection(plugins)
                } panel: { pick in
                    switch pick {
                    case let .pack(id):
                        if let view = shown.first(where: { $0.id == id }) { packPanel(view).id(pick) }
                    case let .plugin(id):
                        if let found = plugins.first(where: { $0.id == id }) { pluginPanel(found.plugin).id(pick) }
                    }
                }
            } else {
                ExtensionWaiting(errorText: packs.errorText) { Task { await packs.refresh() } }
            }
        }
        .task(id: packs.generation) { await packs.refresh() }
        .task(id: book.generation) { await book.loadPlugins() }
        .packDialogs(book: packs, confirming: $confirming, removing: $removing)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.plugins")
    }

    private func exists(_ pick: Pick, _ packs: [LivePackView], _ plugins: [Plugin]) -> Bool {
        switch pick {
        case let .pack(id): packs.contains { $0.id == id }
        case let .plugin(id): plugins.contains { $0.id == id }
        }
    }

    // MARK: Installed here

    private func packSection(_ shown: [LivePackView]) -> some View {
        ExtensionSection(title: "已安装", count: shown.isEmpty ? nil : shown.count, info: PluginText.packs,
                         identifier: "extensions.packs") {
            ExtensionGrid(minimum: 320) {
                ForEach(shown) { packCard($0) }
                installCard(first: shown.isEmpty)
            }
            BrokenPacks(broken: packs.overview.broken, identifier: "extensions.packs.broken")
        }
    }

    /// The last card is the way to the next one.
    private func installCard(first: Bool) -> some View {
        ExtensionCard(label: "安装插件", identifier: "extensions.plugins.install-card", selected: false, dashed: true,
                      onOpen: { install(nil) }) {
            HStack(spacing: AeroricSpace.l) {
                Image(systemName: "plus")
                    .font(.system(size: 16, weight: .medium))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .frame(width: 44, height: 44)
                    .background(AeroricColor.textSecondary.opacity(0.1), in: AeroricRadius.shape(13))
                VStack(alignment: .leading, spacing: 2) {
                    Text("安装插件…")
                        .font(.system(size: AeroricType.body, weight: .semibold))
                        .foregroundStyle(AeroricColor.text)
                    Text(first ? "一次装好技能、命令、Hook 和 MCP 服务器，各家的新会话都能用" : "填一个 Git 地址，先看再装")
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .frame(maxHeight: .infinity)
        }
    }

    private func packCard(_ view: LivePackView) -> some View {
        let pack = view.pack
        let limit = ScopeText.short(pack.projects, projects)
        let nobody = ScopeText.nobody(pack.projects, projects) != nil
        return card(name: pack.name, line: pack.description.nonEmpty ?? PackText.source(pack), counts: PackText.counts(pack),
                    nothing: "里面是空的", limit: limit.map { ExtensionTag(text: $0, tone: nobody ? .warning : .quiet) }, art: .of(pack.id, fallback: "shippingbox"), dimmed: !pack.enabled,
                    pick: .pack(pack.id), identifier: "extensions.pack.\(pack.id)") {
            if view.trusted {
                PackSwitch(book: packs, pack: pack)
            } else {
                Button("确认来源…") { confirming = pack }
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary, compact: true))
                    .fixedSize()
                    .help("先看它会运行什么、连接哪里，再确认")
                    .accessibilityIdentifier("extensions.pack.confirm.\(pack.id)")
            }
        }
        .contextMenu { packMenu(view) }
    }

    @ViewBuilder private func packMenu(_ view: LivePackView) -> some View {
        Button("在哪些项目里用…") { sheet = .scope(view.pack) }
        if let previous = view.previous {
            Button("换回留着的那一版（\(previous.prefix(7))）") { Task { await packs.rollBack(view.pack.id) } }
        }
        if view.trusted && ["local", "git"].contains(view.pack.sourceKind) {
            Button("撤销确认") { Task { await packs.setConfirmed(view.pack.id, false) } }
        }
        Divider()
        Button("删除…", role: .destructive) { removing = view.pack }
    }

    private func packPanel(_ view: LivePackView) -> some View {
        let pack = view.pack
        let nobody = ScopeText.nobody(pack.projects, projects)
        return ExtensionPanel(title: pack.name, subtitle: PackText.source(pack), onClose: { picked = nil }) {
            ExtensionTile(art: .of(pack.id, fallback: "shippingbox"), size: 48, dimmed: !pack.enabled)
        } actions: {
            HStack(spacing: AeroricSpace.m) {
                if !view.trusted {
                    Button("确认来源…") { confirming = pack }
                        .buttonStyle(AeroricCapsuleButtonStyle(.primary, compact: true))
                }
                if pack.version != nil {
                    Button("检查更新…") { install(.update(id: pack.id)) }
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                        .accessibilityIdentifier("extensions.pack.update.\(pack.id)")
                } else {
                    Button("在哪些项目里用…") { sheet = .scope(pack) }
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                }
                Spacer(minLength: 0)
                Menu { packMenu(view) } label: {
                    Image(systemName: "ellipsis").frame(width: 28, height: 24).contentShape(Rectangle())
                }
                .labelledMenuStyle()
                .foregroundStyle(AeroricColor.textSecondary)
                .fixedSize()
                .accessibilityLabel("\(pack.name) 的更多操作")
                .accessibilityIdentifier("extensions.pack.menu.\(pack.id)")
                PackSwitch(book: packs, pack: pack)
            }
        } content: {
            if !pack.description.isEmpty { PanelText(Written.line(pack.description, most: 2000)) }
            PanelBlock(title: "在哪些项目里用") {
                PanelText(ScopeText.short(pack.projects, projects)
                    .map { ScopeText.names(pack.projects, projects) ?? $0 } ?? "所有项目", quiet: true)
            }
            ForEach(PackItems.of(view)) { item in
                let marks = AgentMark.blocked(item.marks, nobody)
                VStack(alignment: .leading, spacing: AeroricSpace.m) {
                    HStack(spacing: AeroricSpace.m) {
                        Image(systemName: ExtensionCount.symbol(item.kind))
                            .font(.system(size: AeroricType.caption, weight: .medium))
                            .foregroundStyle(AeroricColor.textSecondary)
                            .frame(width: 16)
                        Text(item.title)
                            .font(.system(size: AeroricType.secondary, weight: .medium))
                            .foregroundStyle(AeroricColor.text)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Text(PackText.kind(item.kind))
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .fixedSize()
                        Spacer(minLength: 0)
                        AgentLogos(marks: marks)
                    }
                    if item.kind == "hook" {
                        ForEach(Array(pack.hooks.filter { $0.event == item.name }.enumerated()), id: \.offset) { _, hook in
                            VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                                if let matcher = hook.matcher {
                                    Text("只在 \(Written.whole(matcher)) 时")
                                        .font(.system(size: AeroricType.caption))
                                        .foregroundStyle(AeroricColor.textSecondary)
                                }
                                PanelCode(text: HookText.plain(hook.command, of: pack))
                                ClaudeSettings(lines: HookText.settings(hook.claude))
                            }
                            .padding(.leading, 24)
                        }
                    }
                    // Only what is not given needs a reason here.
                    ForEach(PanelAgents.rows(marks).filter { !$0.ready }, id: \.titles) { row in
                        // Several reasons each name their sessions already.
                        Text((row.why.count > 1 ? "" : "\(row.titles.joined(separator: "、"))：") + row.why.joined(separator: "；"))
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.leading, 24)
                    }
                }
            }
            if !pack.leftOut.isEmpty { LeftOutBlock(items: pack.leftOut) }
        }
    }

    // MARK: Claude Code 插件

    private func pluginSection(_ plugins: [Plugin]) -> some View {
        ExtensionSection(title: "Claude Code 里的", count: plugins.isEmpty ? nil : plugins.count, info: PluginText.claude,
                         identifier: "extensions.claude-plugins") {
            if let problem = book.plugins?.problem {
                Label(problem, systemImage: "exclamationmark.triangle")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.warning)
                    .fixedSize(horizontal: false, vertical: true)
            } else if plugins.isEmpty && book.pluginsError == nil {
                Text(book.plugins == nil ? "读取中…" : "Claude Code 里还没有装插件。")
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .padding(.horizontal, AeroricSpace.xs)
            }
            ExtensionGrid(minimum: 320) {
                ForEach(plugins) { entry in
                    let plugin = entry.plugin
                    card(name: plugin.name, line: PluginText.origin(plugin), counts: PluginText.counts(plugin),
                         nothing: plugin.problem ?? "没有找到它带的内容", art: .of(plugin.name, fallback: "shippingbox"), dimmed: !plugin.enabled, pick: .plugin(entry.id),
                         identifier: "extensions.plugin.\(plugin.name)") {
                        if plugin.problem != nil {
                            Image(systemName: "exclamationmark.triangle").foregroundStyle(AeroricColor.warning)
                                .help(plugin.problem ?? "")
                        }
                        ExtensionTag(text: plugin.enabled ? "已启用" : "已停用", tone: plugin.enabled ? .good : .quiet)
                    }
                }
            }
        }
    }

    private func pluginPanel(_ plugin: LivePlugin) -> some View {
        ExtensionPanel(title: plugin.name, subtitle: PluginText.origin(plugin), onClose: { picked = nil }) {
            ExtensionTile(art: .of(plugin.name, fallback: "shippingbox"), size: 48, dimmed: !plugin.enabled)
        } actions: {
            EmptyView()
        } content: {
            if let problem = plugin.problem {
                Label(problem, systemImage: "exclamationmark.triangle")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.warning)
                    .fixedSize(horizontal: false, vertical: true)
            }
            PanelBlock(title: "带了什么") {
                let counts = PluginText.counts(plugin)
                if counts.isEmpty {
                    PanelText("没有找到它带的内容", quiet: true)
                } else {
                    VStack(alignment: .leading, spacing: AeroricSpace.m) {
                        ForEach(counts, id: \.kind) { count in
                            ExtensionCount(symbol: ExtensionCount.symbol(count.kind), count: count.count, what: count.what)
                        }
                    }
                }
            }
            PanelBlock(title: "谁能用") {
                PanelText("只有直连的 Claude 会话会加载它。安装、更新和开关在 Claude Code 里做。", quiet: true)
            }
            if !plugin.path.isEmpty {
                PanelBlock(title: "放在") { PanelPath(path: plugin.path, identifier: "extensions.plugin.reveal") }
            }
        }
    }

    // MARK: A card

    /// `nothing`: said where what it brings would stand; `limit`: beside that,
    /// whole, when only some projects get it.
    private func card(name: String, line: String, counts: [PluginText.Count], nothing: String, limit: ExtensionTag? = nil, art: ExtensionArt,
                      dimmed: Bool, pick: Pick, identifier: String, @ViewBuilder trailing: @escaping () -> some View) -> some View {
        ExtensionCard(label: name, identifier: identifier, selected: picked == pick,
                      onOpen: { picked = picked == pick ? nil : pick }) {
            VStack(alignment: .leading, spacing: AeroricSpace.l) {
                HStack(spacing: AeroricSpace.l) {
                    ExtensionTile(art: art, size: 44, dimmed: dimmed)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(Written.line(name))
                            .font(.system(size: AeroricType.body, weight: .semibold))
                            .foregroundStyle(dimmed ? AeroricColor.textTertiary : AeroricColor.text)
                            .truncationMode(.middle)
                        Text(line)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textSecondary)
                            .truncationMode(.tail)
                    }
                    .lineLimit(1)
                    Spacer(minLength: 0)
                    trailing()
                }
                FlowLayout(spacing: AeroricSpace.l) {
                    if let limit { limit }
                    ForEach(counts, id: \.kind) { count in
                        ExtensionCount(symbol: ExtensionCount.symbol(count.kind), count: count.count, what: count.what)
                    }
                    if counts.isEmpty {
                        Text(nothing)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .lineLimit(1)
                    }
                }
            }
        }
        .id(pick)
    }
}

/// A pack's things turned round: each once, with who gets it.
struct PackItems: Identifiable, Equatable {
    let kind: String
    let name: String
    let marks: [AgentMark]
    var id: String { "\(kind).\(name)" }
    /// The host names a hook by its event.
    var title: String { kind == "hook" ? HookText.event(name) : name }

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
                let answer = (place: place.place, ready: item.ready, why: PackText.basis(item, of: view.pack))
                // Two hooks at one moment are one here, given when one of them is.
                if let at = found[key]?.places.firstIndex(where: { $0.place == place.place }) {
                    if answer.ready { found[key]?.places[at] = answer }
                } else {
                    found[key]?.places.append(answer)
                }
            }
        }
        return order.compactMap { key in
            found[key].map { PackItems(kind: $0.kind, name: $0.name, marks: AgentMark.fold($0.places)) }
        }
    }
}
