import AeroricProtocol
import SwiftUI

// What the four tabs of the 扩展 page are built from (2026-12-23): things as
// cards or capsule rows on a quiet ground, each with its own picture, and the
// rest of what there is to know in a panel at the side.

/// The measures of the page.
enum ExtensionLook {
    static let column: CGFloat = 1080
    /// The wall of skills is long: it uses a wide window.
    static let wall: CGFloat = 1640
    static let panel: CGFloat = 348
    static let cardRadius = WorkLook.cardRadius
    /// From this width on the panel stands beside the list, else over it.
    static let besideFrom: CGFloat = 940
}

/// What went wrong on a tab, said where scrolling does not hide it.
struct ExtensionError {
    let text: String
    let identifier: String
    let clear: () -> Void
}

/// A tab's list, and the panel for the one picked.
struct ExtensionBoard<Picked: Hashable, Content: View, Panel: View>: View {
    @Binding var picked: Picked?
    var column = ExtensionLook.column
    var error: ExtensionError?
    let identifier: String
    @ViewBuilder let content: () -> Content
    @ViewBuilder let panel: (Picked) -> Panel
    @State private var width: CGFloat = 0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// The list and the panel are one group in the middle of a wide window.
    private var beside: Bool { width >= ExtensionLook.besideFrom }
    private var margin: CGFloat {
        let group = column + 2 * AeroricSpace.xl + (picked != nil && beside ? ExtensionLook.panel + AeroricSpace.m : 0)
        return max(0, (width - group) / 2)
    }

    var body: some View {
        VStack(spacing: 0) {
            if let error {
                CapsuleErrorLine(error.text, identifier: error.identifier, onClose: error.clear)
                    .frame(maxWidth: column)
                    .padding(.horizontal, AeroricSpace.xl)
                    .padding(.top, AeroricSpace.l)
            }
            list
        }
        .overlay(alignment: .topTrailing) {
            if let picked {
                panel(picked)
                    .frame(width: min(ExtensionLook.panel, max(280, width - AeroricSpace.huge)))
                    .frame(maxHeight: .infinity, alignment: .top)
                    .background(WorkLook.cardFill, in: AeroricRadius.shape(ExtensionLook.cardRadius))
                    .clipShape(AeroricRadius.shape(ExtensionLook.cardRadius))
                    .aeroricElevation(beside ? .soft : .floating, in: AeroricRadius.shape(ExtensionLook.cardRadius))
                    .padding(AeroricSpace.l)
                    .padding(.trailing, beside ? margin : 0)
                    .transition(reduceMotion ? .opacity : .move(edge: .trailing).combined(with: .opacity))
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("\(identifier).detail")
            }
        }
        .animation(AeroricMotion.animation(AeroricMotion.standard, reduceMotion: reduceMotion), value: picked)
        .background(WorkLook.laneFill)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .onExitCommand { picked = nil }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }

    private var list: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: AeroricSpace.xxxl, content: content)
                    .frame(maxWidth: column, alignment: .leading)
                    .padding(.horizontal, AeroricSpace.xl)
                    .padding(.top, AeroricSpace.xl)
                    .padding(.bottom, AeroricSpace.huge)
                    .frame(maxWidth: .infinity)
            }
            .scrollIndicators(.hidden)
            .padding(.trailing, picked != nil && beside ? ExtensionLook.panel + AeroricSpace.m : 0)
            // The list is narrower or wider now, and its rows have moved: what
            // was picked stays in sight.
            .onChange(of: picked) { was, now in
                guard let id = now ?? was else { return }
                Task { @MainActor in proxy.scrollTo(id) }
            }
        }
    }
}

/// A group on a tab: its name, how many, the rules behind an ⓘ.
struct ExtensionSection<Trailing: View, Content: View>: View {
    let title: String
    var count: Int?
    var info: [String] = []
    let identifier: String
    @ViewBuilder let trailing: () -> Trailing
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            HStack(spacing: AeroricSpace.m) {
                Text(title)
                    .font(.system(size: AeroricType.headline, weight: .semibold))
                    .foregroundStyle(AeroricColor.text)
                    .fixedSize()
                    .accessibilityAddTraits(.isHeader)
                if let count {
                    Text("\(count)")
                        .font(.system(size: AeroricType.caption, weight: .medium).monospacedDigit())
                        .foregroundStyle(AeroricColor.textSecondary)
                        .padding(.horizontal, AeroricSpace.s)
                        .frame(minWidth: 20, minHeight: 18)
                        .background(AeroricColor.textSecondary.opacity(0.1), in: Capsule(style: .continuous))
                }
                if !info.isEmpty { SheetInfoButton(title: title, lines: info, identifier: "\(identifier).info") }
                Spacer(minLength: AeroricSpace.m)
                trailing()
            }
            .frame(minHeight: 24)
            .padding(.horizontal, AeroricSpace.xs)
            content()
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }
}

extension ExtensionSection where Trailing == EmptyView {
    init(title: String, count: Int? = nil, info: [String] = [], identifier: String,
         @ViewBuilder content: @escaping () -> Content) {
        self.init(title: title, count: count, info: info, identifier: identifier, trailing: { EmptyView() }, content: content)
    }
}

/// Cards side by side, as many as there is room for.
struct ExtensionGrid<Content: View>: View {
    var minimum: CGFloat = 270
    @ViewBuilder let content: () -> Content

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: minimum), spacing: AeroricSpace.l, alignment: .top)],
                  alignment: .leading, spacing: AeroricSpace.l, content: content)
    }
}

/// The surface of a card or a capsule row: solid, a hair of an edge, and a
/// little nearer under the pointer.
struct ExtensionSurface: ViewModifier {
    let shape: AnyInsettableShape
    var selected = false
    var hovered = false
    var dashed = false
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        let edge = selected ? AeroricColor.accent.opacity(0.7)
            : contrast.isHigh ? AeroricColor.separator4 : hovered ? AeroricColor.separator3 : AeroricColor.separator1
        content
            .background(dashed ? Color.clear : WorkLook.cardFill, in: shape)
            .overlay {
                shape.strokeBorder(dashed ? AeroricColor.separator3 : edge,
                                   style: StrokeStyle(lineWidth: selected ? 1.5 : 1, dash: dashed ? [5, 4] : []))
                    .allowsHitTesting(false)
            }
            .shadow(color: AeroricColor.shadow.opacity(hovered && !dashed ? 0.45 : 0), radius: 10, y: 4)
            .contentShape(shape)
    }
}

/// SwiftUI has no type-erased insettable shape.
struct AnyInsettableShape: InsettableShape {
    private let draw: @Sendable (CGRect, CGFloat) -> Path
    private var inset: CGFloat = 0

    init(_ shape: some InsettableShape) { draw = { rect, inset in shape.inset(by: inset).path(in: rect) } }

    func path(in rect: CGRect) -> Path { draw(rect, inset) }

    func inset(by amount: CGFloat) -> AnyInsettableShape {
        var copy = self
        copy.inset += amount
        return copy
    }
}

/// A card that opens the panel.
struct ExtensionCard<Content: View>: View {
    let label: String
    let identifier: String
    let selected: Bool
    var dashed = false
    let onOpen: () -> Void
    @ViewBuilder let content: () -> Content
    @State private var hovered = false

    var body: some View {
        content()
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .padding(AeroricSpace.l)
            .modifier(ExtensionSurface(shape: .init(AeroricRadius.shape(ExtensionLook.cardRadius)),
                                       selected: selected, hovered: hovered, dashed: dashed))
            .opensPanel(label: label, identifier: identifier, selected: selected, hovered: $hovered, onOpen: onOpen)
    }
}

/// The same as a capsule row.
struct ExtensionCapsule<Content: View>: View {
    let label: String
    let identifier: String
    let selected: Bool
    let onOpen: () -> Void
    @ViewBuilder let content: () -> Content
    @State private var hovered = false

    var body: some View {
        content()
            .padding(.leading, AeroricSpace.m)
            .padding(.trailing, AeroricSpace.xl)
            .frame(maxWidth: .infinity, minHeight: 54)
            .modifier(ExtensionSurface(shape: .init(Capsule(style: .continuous)), selected: selected, hovered: hovered))
            .opensPanel(label: label, identifier: identifier, selected: selected, hovered: $hovered, onOpen: onOpen)
    }
}

private extension View {
    /// Not a `Button`: a card can hold a switch and buttons of its own.
    func opensPanel(label: String, identifier: String, selected: Bool, hovered: Binding<Bool>,
                    onOpen: @escaping () -> Void) -> some View {
        onTapGesture(perform: onOpen)
            .onHover { hovered.wrappedValue = $0 }
            .focusable()
            .focusEffectDisabled(false)
            .onKeyPress(keys: [.return, .space]) { _ in
                onOpen()
                return .handled
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(label)
            .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction { onOpen() }
            .accessibilityIdentifier(identifier)
    }
}

/// Who gets it: each Agent's mark, crossed out for one that does not, with a
/// ring when only some of its sessions do.
struct AgentLogos: View {
    enum Share { case all, some, none }

    let marks: [AgentMark]
    var size: CGFloat = 13
    @Environment(\.colorSchemeContrast) private var contrast

    /// "Claude 预设" and "Claude" are two sessions of one Agent.
    static func harness(_ title: String) -> String { title.split(separator: " ").first.map { $0.lowercased() } ?? "" }

    /// One entry for each Agent.
    static func agents(_ marks: [AgentMark]) -> [(harness: String, share: Share, help: String)] {
        var order: [String] = []
        var found: [String: [AgentMark]] = [:]
        for mark in marks {
            let harness = harness(mark.title)
            if found[harness] == nil { order.append(harness) }
            found[harness, default: []].append(mark)
        }
        return order.map { harness in
            let marks = found[harness] ?? []
            let ready = marks.filter(\.ready).count
            return (harness, ready == marks.count ? .all : ready == 0 ? .none : .some, marks.map(\.help).joined(separator: "\n"))
        }
    }

    var body: some View {
        HStack(spacing: AeroricSpace.m) {
            ForEach(Self.agents(marks), id: \.harness) { agent in
                HarnessLogo(harness: agent.harness, agent: agent.harness, size: size)
                    .opacity(agent.share == .none ? (contrast.isHigh ? 0.7 : 0.45) : 1)
                    .overlay {
                        if agent.share == .none {
                            Capsule().fill(AeroricColor.textTertiary).frame(width: size + 4, height: 1.25)
                                .rotationEffect(.degrees(-45))
                        }
                    }
                    .overlay(alignment: .bottomTrailing) {
                        if agent.share == .some {
                            Circle().strokeBorder(AeroricColor.warning, lineWidth: 1.5)
                                .background(WorkLook.cardFill, in: Circle())
                                .frame(width: 6, height: 6)
                                .offset(x: 3, y: 2)
                        }
                    }
                    .help(agent.help)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(SkillText.harness(agent.harness) + Self.said(agent.share))
                    .accessibilityHint(agent.help)
            }
        }
        .fixedSize()
    }

    private static func said(_ share: Share) -> String {
        switch share {
        case .all: " 能用"
        case .some: " 有的会话能用"
        case .none: " 用不上"
        }
    }
}

/// A short state in a tinted capsule.
struct ExtensionTag: View {
    enum Tone { case good, warning, quiet, busy }
    let text: String
    var tone = Tone.quiet
    var symbol: String?

    private var tint: Color {
        switch tone {
        case .good: AeroricColor.success
        case .warning: AeroricColor.warning
        case .busy: AeroricColor.running
        case .quiet: AeroricColor.textSecondary
        }
    }

    var body: some View {
        HStack(spacing: AeroricSpace.xs) {
            if let symbol { Image(systemName: symbol).imageScale(.small) }
            Text(text).monospacedDigit()
        }
        .font(.system(size: AeroricType.caption, weight: .medium))
        .foregroundStyle(tint)
        .lineLimit(1)
        .padding(.horizontal, AeroricSpace.m)
        .frame(height: 20)
        .background(tint.opacity(tone == .quiet ? 0.1 : 0.13), in: Capsule(style: .continuous))
        .fixedSize()
    }
}

/// How much of one kind something brings: a symbol and a number.
struct ExtensionCount: View {
    let symbol: String
    let count: Int
    let what: String

    var body: some View {
        HStack(spacing: AeroricSpace.xs) {
            Image(systemName: symbol).font(.system(size: AeroricType.caption - 1, weight: .medium))
            Text("\(what) \(count)").monospacedDigit()
        }
        .font(.system(size: AeroricType.caption))
        .foregroundStyle(AeroricColor.textSecondary)
        .lineLimit(1)
        .fixedSize()
        .accessibilityElement(children: .combine)
    }

    static func symbol(_ kind: String) -> String {
        switch kind {
        case "skill": "sparkles"
        case "mcpServer": "point.3.connected.trianglepath.dotted"
        case "command": "command"
        case "role": "person"
        case "hook": "bolt"
        default: "circle.dashed"
        }
    }
}

/// A tab with nothing on it yet: what it is for in one line, and a way to start.
struct ExtensionStart<Actions: View>: View {
    let symbol: String
    let title: String
    let line: String
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        VStack(spacing: AeroricSpace.l) {
            Image(systemName: symbol)
                .font(.system(size: 24, weight: .regular))
                .foregroundStyle(AeroricColor.textSecondary)
                .frame(width: 56, height: 56)
                .background(WorkLook.cardFill, in: AeroricRadius.shape(16))
                .aeroricElevation(.soft, in: AeroricRadius.shape(16))
                .accessibilityHidden(true)
            VStack(spacing: AeroricSpace.s) {
                Text(title)
                    .font(.system(size: AeroricType.title, weight: .semibold))
                    .foregroundStyle(AeroricColor.text)
                Text(line)
                    .font(.system(size: AeroricType.body))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            actions()
        }
        .frame(maxWidth: 460)
        .frame(maxWidth: .infinity)
        .padding(.vertical, AeroricSpace.huge)
    }
}
