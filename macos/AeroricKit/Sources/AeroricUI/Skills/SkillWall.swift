import AeroricProtocol
import AppKit
import SwiftUI

/// One skill on the wall. The same skill in the folders of several Agents is
/// one card: a copy each, one content.
public struct SkillCard: Equatable, Identifiable, Sendable {
    public var skill: LiveSkillDefinition
    /// Every Agent that has it, in the page's order.
    public var harnesses: [String]
    public var paths: [String]
    /// Why a copy does not count, or what stands over it.
    public var notes: [String]
    public var active: Bool
    /// What makes two copies the same card.
    public let id: String

    static let order = ["claude", "codex", "omp", "dsh"]

    public static func merge(_ skills: [LiveSkillDefinition]) -> [SkillCard] {
        var cards: [SkillCard] = []
        var at: [String: Int] = [:]
        for skill in skills {
            // Without a hash nothing says that two are the same, and a limited
            // one is called another way.
            let key = skill.contentHash.isEmpty ? "\(skill.id)#\(skill.version)#\(at.count)"
                : "\(skill.source)#\(skill.skillId)#\(skill.contentHash)" + (skill.limited ? "#limited" : "")
            if let index = at[key] {
                cards[index].add(skill)
            } else {
                at[key] = cards.count
                cards.append(SkillCard(skill: skill, harnesses: skill.harnesses, paths: skill.path.map { [$0] } ?? [],
                                       notes: skill.note.map { [$0] } ?? [], active: skill.active, id: key))
            }
        }
        return cards.map { card in
            var card = card
            card.harnesses = order.filter(card.harnesses.contains) + card.harnesses.filter { !order.contains($0) }
            return card
        }
    }

    private mutating func add(_ other: LiveSkillDefinition) {
        harnesses += other.harnesses.filter { !harnesses.contains($0) }
        if let path = other.path, !paths.contains(path) { paths.append(path) }
        if let note = other.note, !notes.contains(note) { notes.append(note) }
        active = active || other.active
        if skill.summary.isEmpty { skill.summary = other.summary }
    }

    /// How a session is told to use it, with the Agents that take this word.
    public var calls: [(titles: [String], text: String)] {
        var order: [String] = []
        var by: [String: [String]] = [:]
        func add(_ harness: String, _ title: String, direct: Bool) {
            let text = BuiltinSkillBook.invocation(skill: skill.skillId, harness: harness, direct: direct, shadowed: false)
            if by[text] == nil { order.append(text) }
            by[text, default: []].append(title)
        }
        // Aeroric gives a direct Claude its own skills in a plugin, and a
        // session of an Agent configuration those limited to some projects; the
        // others are in its folder.
        let own = ["builtin", "learned", "pack"].contains(skill.source)
        for harness in harnesses {
            let title = SkillText.harness(harness)
            if harness == "claude", own {
                add(harness, "直连的 Claude", direct: true)
                add(harness, "Claude 预设", direct: skill.limited)
            } else {
                add(harness, title, direct: false)
            }
        }
        return order.map { (by[$0] ?? [], $0) }
    }

    public static func == (a: SkillCard, b: SkillCard) -> Bool {
        a.skill == b.skill && a.harnesses == b.harnesses && a.paths == b.paths && a.notes == b.notes && a.active == b.active
    }
}

/// 扩展 → 技能 — every skill an Agent can be given, as a wall of cards.
public struct SkillCatalogPage: View {
    @Bindable var book: SkillCatalogBook
    let projects: [(id: String, name: String)]
    @State var source: String?
    @State var picked: String?

    public init(book: SkillCatalogBook, projects: [(id: String, name: String)]) {
        self.init(book: book, projects: projects, picked: nil)
    }

    init(book: SkillCatalogBook, projects: [(id: String, name: String)], picked: String?) {
        self.book = book
        self.projects = projects
        _picked = State(initialValue: picked)
    }

    private struct Shelf: Identifiable {
        let source: String
        let cards: [SkillCard]
        var id: String { source }
    }

    public var body: some View {
        let project = ProjectScopePicker.known(book.projectID, in: projects)
        let shelves = book.groups.map { Shelf(source: $0.source, cards: SkillCard.merge($0.skills)) }
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: AeroricSpace.m) {
                CapsuleField(systemImage: "magnifyingglass", placeholder: "搜索技能", text: $book.query, height: 28)
                    .frame(maxWidth: 240)
                    .accessibilityIdentifier("skills.search")
                ProjectScopePicker(projectID: $book.projectID, projects: projects,
                                   help: "选一个项目，把它自己的技能目录和项目专属的记忆技能也算进来",
                                   identifier: "skills.project")
                Spacer()
                if book.loading { ProgressView().controlSize(.small) }
                NativeIconButton(systemImage: "arrow.clockwise", label: "刷新", identifier: "skills.refresh") {
                    Task { await book.load() }
                }
            }
            .padding(.horizontal, AeroricSpace.xl)
            .padding(.vertical, AeroricSpace.m)
            HairlineDivider()
            if book.skills.isEmpty && (book.loading || book.errorText != nil) {
                ExtensionWaiting(errorText: book.errorText) { Task { await book.load() } }
                    .background(WorkLook.laneFill)
            } else {
                wall(shelves)
            }
        }
        .task(id: project) {
            book.projectID = project
            await book.load()
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("skills.catalog")
    }

    private func wall(_ shelves: [Shelf]) -> some View {
        // A source that has nothing to show any more no longer filters.
        let only = shelves.contains { $0.source == source } ? source : nil
        return ExtensionBoard(picked: shown(shelves), column: ExtensionLook.wall,
                              error: book.errorText.map { .init(text: $0, identifier: "skills.error") { book.errorText = nil } },
                              identifier: "skills.wall") {
            if shelves.isEmpty {
                ExtensionStart(symbol: ExtensionsTab.skills.systemImage,
                               title: book.query.isEmpty ? "还没有技能" : "没有匹配的技能",
                               line: book.query.isEmpty ? "放进 Agent 技能目录里的，会列在这里。" : "换个词试试。") { EmptyView() }
            } else {
                if shelves.count > 1 { filter(shelves, only) }
                ForEach(shelves.filter { only == nil || $0.source == only }) { shelf in
                    ExtensionSection(title: SkillText.source(shelf.source), count: shelf.cards.count,
                                     info: [SkillText.sourceHelp(shelf.source)], identifier: "skills.shelf.\(shelf.source)") {
                        // A mark missing on one card among others would read as nobody's.
                        let marked = shelf.cards.contains { $0.harnesses.count < SkillCard.order.count }
                        ExtensionGrid { ForEach(shelf.cards) { card($0, marked: marked) } }
                    }
                }
            }
        } panel: { id in
            if let card = shelves.lazy.flatMap(\.cards).first(where: { $0.id == id }) {
                SkillPanel(card: card) { picked = nil }.id(id)
            }
        }
    }

    /// The one picked, while the search still shows it.
    private func shown(_ shelves: [Shelf]) -> Binding<String?> {
        Binding(get: { picked.flatMap { id in shelves.contains { $0.cards.contains { $0.id == id } } ? id : nil } },
                set: { picked = $0 })
    }

    private func filter(_ shelves: [Shelf], _ only: String?) -> some View {
        let all = shelves.reduce(0) { $0 + $1.cards.count }
        return ScrollView(.horizontal) {
            CapsuleSlider(selection: Binding(get: { only ?? "" }, set: { source = $0.isEmpty ? nil : $0 }),
                          groupTitle: "技能来源", mode: .titleOnly, identifier: "skills.source",
                          segments: [.init(value: "", title: "全部 \(all)")] + shelves.map {
                              .init(value: $0.source, title: "\(SkillText.shortSource($0.source)) \($0.cards.count)")
                          })
                          .fixedSize()
        }
        .scrollIndicators(.hidden)
        .scrollBounceBehavior(.basedOnSize)
    }

    private func card(_ card: SkillCard, marked: Bool) -> some View {
        ExtensionCard(label: card.skill.name, identifier: "skills.catalog.\(card.skill.source).\(card.skill.skillId)",
                      selected: picked == card.id, onOpen: { picked = picked == card.id ? nil : card.id }) {
            HStack(alignment: .top, spacing: AeroricSpace.l) {
                ExtensionTile(art: .of(card.skill.skillId), dimmed: !card.active)
                VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                    HStack(spacing: AeroricSpace.s) {
                        Text(card.skill.name)
                            .font(.system(size: AeroricType.body, weight: .semibold))
                            .foregroundStyle(card.active ? AeroricColor.text : AeroricColor.textTertiary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        if card.active && !card.notes.isEmpty {
                            Image(systemName: "info.circle")
                                .font(.system(size: AeroricType.caption))
                                .foregroundStyle(AeroricColor.textTertiary)
                                .help(card.notes.joined(separator: "\n"))
                                .accessibilityLabel(card.notes.joined(separator: "；"))
                        }
                        Spacer(minLength: 0)
                        if !card.active {
                            ExtensionTag(text: card.notes.first == "已关闭" ? "已关闭" : "用不上")
                                .help(card.notes.joined(separator: "\n"))
                        } else if card.harnesses.isEmpty {
                            Text("没有 Agent 用")
                                .font(.system(size: AeroricType.caption))
                                .foregroundStyle(AeroricColor.textSecondary)
                                .fixedSize()
                        } else if marked {
                            ForEach(card.harnesses, id: \.self) { harness in
                                HarnessLogo(harness: harness, agent: harness, size: 11)
                                    .help(SkillText.harness(harness))
                            }
                        }
                    }
                    Text(card.skill.summary.isEmpty ? "没有写说明" : card.skill.summary)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(card.skill.summary.isEmpty ? AeroricColor.textTertiary : AeroricColor.textSecondary)
                        .lineSpacing(1)
                        .lineLimit(2, reservesSpace: true)
                        .multilineTextAlignment(.leading)
                }
            }
        }
        .id(card.id)
    }
}

/// All there is to know of one skill.
struct SkillPanel: View {
    let card: SkillCard
    let onClose: () -> Void

    var body: some View {
        let skill = card.skill
        let agents = card.harnesses.map(SkillText.harness).joined(separator: "、")
        let about = [skill.name == skill.skillId ? "" : skill.skillId, SkillText.source(skill.source), agents]
        ExtensionPanel(title: skill.name, subtitle: about.filter { !$0.isEmpty }.joined(separator: " · "), onClose: onClose) {
            ExtensionTile(art: .of(skill.skillId), size: 48, dimmed: !card.active)
        } actions: {
            EmptyView()
        } content: {
            PanelText(skill.summary.isEmpty ? "没有写说明" : skill.summary, quiet: skill.summary.isEmpty)
            if !card.notes.isEmpty {
                VStack(alignment: .leading, spacing: AeroricSpace.s) {
                    ForEach(card.notes, id: \.self) { note in
                        Label(note, systemImage: card.active ? "info.circle" : "exclamationmark.triangle")
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(card.active ? AeroricColor.textSecondary : AeroricColor.warning)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            if card.active && !card.harnesses.isEmpty {
                PanelBlock(title: "在会话里这样叫它") {
                    ForEach(card.calls, id: \.text) { call in
                        SkillCall(titles: card.calls.count > 1 ? call.titles : [], text: call.text)
                    }
                }
            }
            if !card.paths.isEmpty {
                PanelBlock(title: card.paths.count > 1 ? "放在 \(card.paths.count) 个地方，SKILL.md 相同" : "放在") {
                    ForEach(Array(card.paths.enumerated()), id: \.offset) { index, path in
                        PanelPath(path: path, identifier: "skills.reveal.\(index)")
                    }
                }
            }
            if !skill.version.isEmpty {
                PanelBlock(title: "版本") { PanelText(skill.version, quiet: true).help("内容哈希 \(skill.contentHash)") }
            }
        }
    }
}

/// "/tdd", and under it who takes it when others take another word.
private struct SkillCall: View {
    let titles: [String]
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            PanelCode(text: text, identifier: "skills.call.\(text)")
            if !titles.isEmpty {
                Text(titles.joined(separator: "、"))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .padding(.leading, AeroricSpace.xs)
            }
        }
    }
}
