import AeroricProtocol
import SwiftUI

/// 扩展 → Hook: every command that runs by itself, one line each, drawn along
/// a session from its start to its end, with a stop where it runs.
struct HooksTab: View {
    @Bindable var book: ExtensionsBook
    /// Holds the packs a hook of the user's own is one of.
    let packs: PackBook
    let projects: [PackProject]
    @Binding var sheet: ServerSheet?
    var openPlugins: () -> Void = {}
    @State var harness: String?
    @State var picked: String?
    @State private var removing: LivePack?
    @State private var confirming: LivePack?

    private struct Trigger: Hashable { let project: String?, generation: Int }

    var body: some View {
        let project = ProjectScopePicker.known(book.projectID, in: projects.map { ($0.id, $0.name) })
        Group {
            if let groups = book.hooks {
                board(groups)
            } else {
                ExtensionWaiting(errorText: book.hooksError) { Task { await book.loadHooks() } }
            }
        }
        .task(id: Trigger(project: project, generation: book.generation)) {
            book.projectID = project
            await book.loadHooks()
        }
        // One added, changed or switched: what runs is read again.
        .task(id: packs.generation) { await packs.refresh() }
        .onChange(of: packs.overview) { Task { await book.loadHooks() } }
        .packDialogs(book: packs, confirming: $confirming, removing: $removing)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.hooks")
    }

    private func board(_ groups: [LiveHookGroup]) -> some View {
        let all = HookLine.lines(groups, packs: packs.overview.packs.map(\.pack))
        let harnesses = SkillCard.order.filter { id in all.contains { $0.harnesses.contains(id) } }
        let only = harnesses.contains { $0 == harness } ? harness : nil
        let lines = all.filter { only == nil || $0.harnesses.contains(only ?? "") }
        let phases = HookPhase.shown(for: lines)
        let shown = Binding(get: { picked.flatMap { id in lines.contains { $0.id == id } ? id : nil } }, set: { picked = $0 })
        let error = book.hooksError.map { ExtensionError(text: $0, identifier: "extensions.hooks.error") { book.clearHooksError() } }
            ?? packs.errorText.map { ExtensionError(text: $0, identifier: "extensions.hooks.pack-error") { packs.errorText = nil } }
        return ExtensionBoard(picked: shown, error: error, identifier: "extensions.hooks.board") {
            if all.isEmpty {
                ExtensionStart(symbol: ExtensionsTab.hooks.systemImage, title: "到了时机，自己运行一条命令",
                               line: "做完了提醒你，改完文件跑一遍检查。Claude 和 Codex 都能用。") {
                    Button("添加 Hook…") { sheet = .hook(HookDraft()) }
                        .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                        .accessibilityIdentifier("extensions.hooks.start")
                }
            } else {
                ExtensionSection(title: "一次会话里", count: lines.count, info: HookText.rules,
                                 identifier: "extensions.hooks.lines") {
                    if harnesses.count > 1 { filter(harnesses, only) }
                } content: {
                    VStack(spacing: AeroricSpace.m) {
                        HookAxis(phases: phases)
                        ForEach(lines) { row($0, phases) }
                    }
                }
            }
            problems(groups)
        } panel: { id in
            if let line = lines.first(where: { $0.id == id }) { panel(line).id(id) }
        }
    }

    private func pack(_ line: HookLine) -> LivePack? {
        line.pack.flatMap { id in packs.overview.packs.first { $0.id == id }?.pack }
    }

    private func panel(_ line: HookLine) -> some View {
        let pack = pack(line).flatMap { $0.isOwnHook ? $0 : nil }
        return HookPanel(line: line, title: pack?.name ?? line.name, projects: projects, from: self.pack(line), pack: pack, openPlugins: openPlugins,
                         onClose: { picked = nil }) {
            if let pack {
                HStack(spacing: AeroricSpace.m) {
                    Button("编辑…") { sheet = .hook(HookDraft(pack)) }
                        .buttonStyle(AeroricCapsuleButtonStyle(.primary, compact: true))
                        .accessibilityIdentifier("extensions.hook.edit")
                    Button("删除…") { removing = pack }
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                        .accessibilityIdentifier("extensions.hook.remove")
                    Spacer(minLength: 0)
                    PackSwitch(book: packs, pack: pack)
                }
            }
        }
    }

    private func filter(_ harnesses: [String], _ only: String?) -> some View {
        CapsuleSlider(selection: Binding(get: { only ?? "" }, set: { harness = $0.isEmpty ? nil : $0 }),
                      groupTitle: "哪个 Agent 的 Hook", mode: .titleOnly, identifier: "extensions.hooks.harness",
                      segments: [.init(value: "", title: "全部")] + harnesses.map { .init(value: $0, title: SkillText.harness($0)) })
                      .fixedSize()
    }

    private func row(_ line: HookLine, _ phases: [HookPhase]) -> some View {
        let own = pack(line).flatMap { $0.isOwnHook ? $0 : nil }
        let name = own?.name ?? line.name
        // The state first: it is what a narrow window must not cut.
        let source = [line.runs ? nil : line.enabled ? "不会运行" : "已停用", ScopeText.short(own?.projects, projects),
                      own == nil ? line.source : "你添加的"].compactMap { $0 }.joined(separator: " · ")
        return ExtensionCapsule(label: "\(name)，\(line.spoken)", identifier: "extensions.hook.\(line.index)",
                                selected: picked == line.id, onOpen: { picked = picked == line.id ? nil : line.id }) {
            HookRowLayout {
                HStack(spacing: AeroricSpace.l) {
                    HookTile(line: line)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(name)
                            .font(.system(size: AeroricType.body, weight: .semibold))
                            .foregroundStyle(line.runs ? AeroricColor.text : AeroricColor.textTertiary)
                            .truncationMode(.middle)
                        Text(source)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(line.runs ? AeroricColor.textSecondary : AeroricColor.textTertiary)
                    }
                    .lineLimit(1)
                    .help(line.command)
                }
            } track: {
                HookTrack(line: line, phases: phases)
            }
        }
        .id(line.id)
    }

    /// Files that could not be read in full.
    @ViewBuilder private func problems(_ groups: [LiveHookGroup]) -> some View {
        let broken = Array(groups.enumerated()).filter { $0.element.problem != nil }
        if !broken.isEmpty {
            VStack(alignment: .leading, spacing: AeroricSpace.m) {
                ForEach(broken, id: \.offset) { index, group in
                    HStack(spacing: AeroricSpace.m) {
                        Image(systemName: "exclamationmark.triangle").foregroundStyle(AeroricColor.warning)
                        Text("\(HookText.title(group))：\(group.problem ?? "")")
                            .foregroundStyle(AeroricColor.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                        if let path = group.path { RevealButton(path: path, identifier: "extensions.hooks.reveal.\(index)") }
                    }
                }
            }
            .font(.system(size: AeroricType.caption))
            .padding(.horizontal, AeroricSpace.xs)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("extensions.hooks.problems")
        }
    }
}

/// The stretches of a session, in the order they come.
enum HookPhase: Int, CaseIterable {
    case start, message, tool, subagent, compact, turnEnd, end, other

    var title: String {
        switch self {
        case .start: "开始"
        case .message: "发消息"
        case .tool: "用工具"
        case .subagent: "子代理"
        case .compact: "压缩"
        case .turnEnd: "回合末"
        case .end: "结束"
        case .other: "其他"
        }
    }

    static func of(_ event: String) -> HookPhase {
        switch event.lowercased() {
        case "sessionstart", "setup": .start
        case "userpromptsubmit": .message
        case "pretooluse", "posttooluse", "posttoolusefailure", "permissionrequest", "permissiondenied": .tool
        case "subagentstart", "subagentstop", "teammateidle", "taskcreated", "taskcompleted": .subagent
        case "precompact", "postcompact": .compact
        case "stop", "stopfailure", "interrupt", "notify": .turnEnd
        case "sessionend": .end
        default: .other
        }
    }

    /// The ones every session has, and those `lines` stop at.
    static func shown(for lines: [HookLine]) -> [HookPhase] {
        let used = Set(lines.flatMap { $0.stops.map { of($0.event) } })
        return allCases.filter { [.start, .message, .tool, .turnEnd, .end].contains($0) || used.contains($0) }
    }
}

/// One command of one file, with every moment it runs at. A pack's is one line
/// for both Agents that take it.
struct HookLine: Identifiable, Equatable {
    var index = 0
    let id: String
    var harnesses: [String]
    /// "你的 Claude 设置", "插件 lint".
    let source: String
    let path: String?
    let pack: String?
    let command: String
    var stops: [LiveHook]
    var name: String

    var enabled: Bool { stops.contains(where: \.enabled) }
    var runs: Bool { stops.contains { Self.runs($0) } }

    static func runs(_ hook: LiveHook) -> Bool { hook.enabled && hook.runs.contains(where: \.runs) }

    /// `packs`: where the settings of a pack's hooks are.
    static func lines(_ groups: [LiveHookGroup], packs: [LivePack] = []) -> [HookLine] {
        var out: [HookLine] = []
        var at: [String: Int] = [:]
        // Over both of a pack's lists: one Agent can have fewer moments.
        var commands: [String: Set<String>] = [:]
        for group in groups { if let pack = group.pack { commands[pack, default: []].formUnion(group.hooks.map(\.command)) } }
        for (number, group) in groups.enumerated() {
            // Claude's list of a pack has every hook of it, in the pack's order.
            let own = group.harness == "claude" ? packs.first { $0.id == group.pack }?.hooks ?? [] : []
            for (place, listed) in group.hooks.enumerated() {
                var hook = listed
                if own.indices.contains(place), own[place].event.lowercased() == hook.event.lowercased() {
                    hook.claude = own[place].claude
                }
                // Two groups can be of one file: a plugin installed for two projects.
                // One command alone in its pack is still itself once it is edited.
                let key = group.pack.map { "pack\u{1}\($0)" + (commands[$0]?.count == 1 ? "" : "\u{1}\(hook.command)") }
                    ?? [group.harness, group.source, group.title, group.path ?? "", "\(number)", hook.command].joined(separator: "\u{1}")
                if let index = at[key] {
                    out[index].add(hook, of: group.harness)
                } else {
                    at[key] = out.count
                    out.append(HookLine(id: key, harnesses: [group.harness], source: HookText.title(group), path: group.path,
                                        pack: group.pack, command: hook.command, stops: [hook], name: HookText.name(hook)))
                }
            }
        }
        tellApart(&out)
        // What runs first; the rest is there to be known about.
        out = out.filter(\.runs) + out.filter { !$0.runs }
        for index in out.indices { out[index].index = index }
        return out
    }

    /// The host lists a pack's hook once for each Agent; the answer for an
    /// Agent's sessions is in its own list.
    private mutating func add(_ hook: LiveHook, of harness: String) {
        let first = harnesses[0]
        if !harnesses.contains(harness) { harnesses.append(harness) }
        guard harness != first,
              // One with settings only Claude knows is on no other list.
              let same = stops.firstIndex(where: { $0.event == hook.event && $0.matcher == hook.matcher && $0.claude.isEmpty }) else {
            stops.append(hook)
            return
        }
        stops[same].runs = stops[same].runs.map { run in
            AgentLogos.harness(run.place.replacingOccurrences(of: AgentMark.preset, with: "")) == harness
                ? hook.runs.first { $0.place == run.place } ?? run : run
        }
    }

    /// Two of one source that run the same script are named with the first
    /// word that differs.
    private static func tellApart(_ lines: inout [HookLine]) {
        let same = Dictionary(grouping: lines.indices) { "\(lines[$0].source)\u{1}\(lines[$0].name)" }.values.filter { $0.count > 1 }
        for indices in same {
            let words = indices.map { lines[$0].command.split(whereSeparator: \.isWhitespace).map(String.init) }
            for (at, index) in indices.enumerated() {
                let others = Set(words.enumerated().filter { $0.offset != at }.flatMap(\.element))
                guard let own = words[at].first(where: { !others.contains($0) }) else { continue }
                lines[index].name += " · " + (own.trimmingCharacters(in: .punctuationCharacters) as NSString).lastPathComponent.prefix(24)
            }
        }
    }

    /// What the host says of its moments, each once.
    var notes: [String] {
        var seen: Set<String> = []
        return stops.compactMap { $0.note?.nonEmpty }.filter { seen.insert($0).inserted }
    }

    /// The moments, those of one answer together: Codex trusts each apart.
    var answers: [(stops: [LiveHook], marks: [AgentMark])] {
        var out: [(stops: [LiveHook], marks: [AgentMark])] = []
        for stop in stops {
            let marks = HookText.marks(stop)
            if let index = out.firstIndex(where: { $0.marks == marks && $0.stops[0].note == stop.note && $0.stops[0].claude == stop.claude }) {
                out[index].stops.append(stop)
            } else {
                out.append(([stop], marks))
            }
        }
        return out
    }

    func stops(in phase: HookPhase) -> [LiveHook] { stops.filter { HookPhase.of($0.event) == phase } }

    /// "会话开始、工具运行前".
    var spoken: String {
        var seen: Set<String> = []
        return stops.map { HookText.event($0.event) }.filter { seen.insert($0).inserted }.joined(separator: "、")
    }
}

/// A row's name on the left, its track in one column with every other row's.
struct HookRowLayout<Name: View, Track: View>: View {
    @ViewBuilder let name: () -> Name
    @ViewBuilder let track: () -> Track

    var body: some View {
        HStack(spacing: AeroricSpace.l) {
            name().frame(minWidth: 130, maxWidth: .infinity, alignment: .leading)
            track().frame(minWidth: 250, maxWidth: 560)
        }
    }
}

/// The names of the stretches, over the tracks.
struct HookAxis: View {
    let phases: [HookPhase]

    var body: some View {
        HookRowLayout { Color.clear.frame(height: 1) } track: {
            HStack(spacing: 0) {
                ForEach(phases, id: \.self) { phase in
                    Text(phase.title)
                        .font(.system(size: AeroricType.caption, weight: .medium))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .padding(.horizontal, 2)
                        .frame(maxWidth: .infinity)
                }
            }
        }
        .padding(.leading, AeroricSpace.m)
        .padding(.trailing, AeroricSpace.xl)
        .accessibilityHidden(true)
    }
}

/// A line through the session with a stop at each stretch the hook runs in.
struct HookTrack: View {
    let line: HookLine
    let phases: [HookPhase]

    var body: some View {
        HStack(spacing: 0) {
            ForEach(phases, id: \.self) { phase in
                stop(phase).frame(maxWidth: .infinity)
            }
        }
        .frame(height: 24)
        .background { Capsule().fill(AeroricColor.separator2).frame(height: 1.5) }
        .accessibilityHidden(true)
    }

    @ViewBuilder private func stop(_ phase: HookPhase) -> some View {
        let here = line.stops(in: phase)
        let moments = Set(here.map(\.event)).count
        let running = Set(here.filter(HookLine.runs).map(\.event)).count
        let size: CGFloat = moments > 1 ? 18 : 12
        if here.isEmpty {
            Circle().fill(WorkLook.cardFill).frame(width: 9, height: 9)
                .overlay { Circle().fill(AeroricColor.separator3).frame(width: 4, height: 4) }
        } else {
            Circle().fill(running == moments ? AeroricColor.primary : WorkLook.cardFill)
                .overlay {
                    if running < moments {
                        // Only some of them run: half of it is filled.
                        if running > 0 { AeroricColor.primary.mask(alignment: .leading) { Rectangle().frame(width: size / 2) }.clipShape(Circle()) }
                        Circle().strokeBorder(running > 0 ? AeroricColor.primary : AeroricColor.textTertiary, lineWidth: 1.5)
                    }
                }
                .overlay {
                    if moments > 1 && (running == moments || running == 0) {
                        Text("\(moments)")
                            .font(.system(size: 10, weight: .bold).monospacedDigit())
                            .foregroundStyle(running > 0 ? AeroricColor.onPrimary : AeroricColor.textSecondary)
                    }
                }
                .frame(width: size, height: size)
                .padding(3)
                .background(WorkLook.cardFill, in: Circle())
                .help(here.map { stop in
                    [HookText.event(stop.event), stop.matcher ?? "", HookLine.runs(stop) ? "" : "不会运行"]
                        .filter { !$0.isEmpty }.joined(separator: " · ")
                }.joined(separator: "\n"))
        }
    }
}

/// Whose it is: an Agent's mark for one of its own files, a picture for a pack's.
struct HookTile: View {
    let line: HookLine
    var size: CGFloat = 38

    var body: some View {
        if line.pack != nil {
            let art = ExtensionArt.of(line.name, fallback: "bolt")
            ExtensionTile(art: ExtensionArt(symbol: art.symbol ?? "bolt", letters: art.letters, hue: art.hue), size: size,
                          round: true, dimmed: !line.runs)
        } else {
            HarnessLogo(harness: line.harnesses[0], agent: line.harnesses[0], size: size * 0.5)
                .opacity(line.runs ? 1 : 0.45)
                .frame(width: size, height: size)
                .background(AeroricColor.textSecondary.opacity(0.1), in: Circle())
                .accessibilityHidden(true)
        }
    }
}

/// All there is to know of one command.
struct HookPanel<Actions: View>: View {
    let line: HookLine
    let title: String
    var projects: [PackProject] = []
    /// The pack it is one of, and the same when it was added in Aeroric.
    var from: LivePack?
    var pack: LivePack?
    var openPlugins: () -> Void = {}
    let onClose: () -> Void
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        let answers = line.answers
        ExtensionPanel(title: title, subtitle: pack == nil ? line.source : "你添加的", onClose: onClose) {
            HookTile(line: line, size: 48)
        } actions: {
            actions()
        } content: {
            PanelBlock(title: "运行") {
                PanelCode(text: HookText.plain(line.command, of: from))
                if !PanelCode.whole(line.command) { PanelText("这里打了码或截短了，完整的在文件里。", quiet: true) }
            }
            if answers.count == 1 {
                PanelBlock(title: "时机") {
                    moments(line.stops)
                    settings(line.stops)
                    notes(line.stops)
                }
                PanelBlock(title: "哪些会话会跑它") { PanelAgents(marks: answers[0].marks) }
            } else {
                ForEach(Array(answers.enumerated()), id: \.offset) { _, answer in
                    PanelBlock(title: answer.marks.contains(where: \.ready) ? "这时会运行" : "这时不会运行") {
                        moments(answer.stops)
                        settings(answer.stops)
                        notes(answer.stops)
                        PanelAgents(marks: answer.marks)
                    }
                }
            }
            if let pack {
                PanelBlock(title: "在哪些项目里用") {
                    PanelText(ScopeText.short(pack.projects, projects).map { ScopeText.names(pack.projects, projects) ?? $0 } ?? "所有项目",
                              quiet: true)
                }
            } else if line.pack != nil {
                // Its file is Aeroric's own, not one to edit.
                PanelBlock(title: "来自") {
                    PanelText(line.source, quiet: true)
                    Button("在“插件”里管理", action: openPlugins)
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                        .accessibilityIdentifier("extensions.hook.plugins")
                }
            } else if let path = line.path {
                PanelBlock(title: "写在") { PanelPath(path: path, identifier: "extensions.hook.reveal") }
            }
        }
    }

    private func moments(_ stops: [LiveHook]) -> some View {
        FlowLayout(spacing: AeroricSpace.s) {
            ForEach(Array(stops.enumerated()), id: \.offset) { _, stop in moment(stop) }
        }
    }

    /// The same for all moments of one answer.
    private func settings(_ stops: [LiveHook]) -> some View {
        ClaudeSettings(lines: HookText.settings(stops.first?.claude ?? [:]))
    }

    private func notes(_ stops: [LiveHook]) -> some View {
        ForEach(Array(Set(stops.compactMap { $0.note?.nonEmpty })).sorted(), id: \.self) { PanelText($0, quiet: true) }
    }

    /// "工具运行前 · Bash|Edit"; the event's own name in the tooltip.
    private func moment(_ stop: LiveHook) -> some View {
        let matcher = stop.matcher.flatMap { $0 == "*" ? nil : $0.nonEmpty }
        return HStack(spacing: AeroricSpace.s) {
            Text(HookText.event(stop.event)).layoutPriority(1)
            if let matcher {
                Text(matcher)
                    .font(AeroricType.mono(AeroricType.caption - 1))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .truncationMode(.tail)
                    .frame(maxWidth: 190)
            }
        }
        .font(.system(size: AeroricType.caption, weight: .medium))
        .foregroundStyle(HookLine.runs(stop) ? AeroricColor.text : AeroricColor.textTertiary)
        .lineLimit(1)
        .padding(.horizontal, AeroricSpace.m)
        .frame(height: 22)
        .background(AeroricColor.textSecondary.opacity(0.1), in: Capsule(style: .continuous))
        .help([stop.event, matcher ?? "", stop.enabled ? "" : "已停用"].filter { !$0.isEmpty }.joined(separator: " · "))
        .accessibilityElement(children: .combine)
    }
}
