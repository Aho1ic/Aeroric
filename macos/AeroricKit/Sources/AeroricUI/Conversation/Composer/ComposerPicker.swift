import SwiftUI

/// Composer footer capsule that opens a popover list (icon + name + grey
/// description + check). Unavailable rows show their reason and can't be
/// picked; an empty list shows the menu's note instead of a fake default.
public struct ComposerPicker: View {
    let title: String
    let systemImage: String?
    /// Drawn instead of `systemImage` (2026-12-10).
    var mark: PickerMark?
    let menu: PickerMenu
    let identifier: String
    let onSelect: (String) -> Void
    var maxTitleWidth: CGFloat = 160
    @State private var presented = false
    @State private var hovered = false
    @Environment(\.isEnabled) private var isEnabled

    public init(title: String, systemImage: String? = nil, mark: PickerMark? = nil, menu: PickerMenu,
                identifier: String, maxTitleWidth: CGFloat = 160, onSelect: @escaping (String) -> Void) {
        self.mark = mark
        self.maxTitleWidth = maxTitleWidth
        self.title = title
        self.systemImage = systemImage
        self.menu = menu
        self.identifier = identifier
        self.onSelect = onSelect
    }

    public var body: some View {
        Button { presented.toggle() } label: {
            HStack(spacing: AeroricSpace.s) {
                if let mark {
                    PickerMarkView(mark: mark, size: 13).opacity(isEnabled ? 1 : 0.5)
                } else if let systemImage {
                    Image(systemName: systemImage).imageScale(.small)
                        .foregroundStyle(isEnabled ? AeroricHue.of(systemImage) : AeroricColor.textTertiary)
                }
                Text(title).lineLimit(1).truncationMode(.middle).frame(maxWidth: maxTitleWidth, alignment: .leading)
                Image(systemName: "chevron.down")
                    .font(.system(size: 8, weight: .semibold))
                    .foregroundStyle(AeroricColor.textTertiary)
            }
            .font(.system(size: AeroricType.secondary))
            .foregroundStyle(isEnabled ? AeroricColor.textSecondary : AeroricColor.textTertiary)
            .padding(.horizontal, AeroricSpace.m)
            .frame(height: 26)
            .background(Capsule(style: .continuous).fill(hovered || presented ? AeroricColor.hover : .clear))
            .contentShape(Capsule(style: .continuous))
            .fixedSize()
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 && isEnabled }
        .popover(isPresented: $presented, arrowEdge: .bottom) {
            PickerMenuList(menu: menu, identifier: identifier) { id in
                onSelect(id)
                presented = false
            }
        }
        .accessibilityLabel(title)
        .accessibilityIdentifier(identifier)
    }
}

/// Popover body. ↑/↓ move between enabled rows, ↩ picks, Esc closes (system).
struct PickerMenuList: View {
    let menu: PickerMenu
    let identifier: String
    let onSelect: (String) -> Void
    @State private var highlighted: String?
    @State private var edges = CutEdges()
    @FocusState private var focused: Bool

    /// The tallest the list grows before it scrolls.
    nonisolated static let maxHeight: CGFloat = 360
    /// How far the fade at a cut edge reaches.
    static let fade: CGFloat = 36

    /// 目检 1210i: a straight ramp still left a faint half row at the very
    /// edge. Fade fast, then keep the last third fully clear.
    static func fadeStops(cut: Bool) -> [Gradient.Stop] {
        guard cut else { return [.init(color: .black, location: 0), .init(color: .black, location: 1)] }
        return [.init(color: .black, location: 0), .init(color: .black.opacity(0.35), location: 0.35),
                .init(color: .clear, location: 0.68), .init(color: .clear, location: 1)]
    }

    private var enabledIDs: [String] {
        menu.sections.flatMap(\.options).filter(\.isEnabled).map(\.id)
    }

    /// Wider when rows carry a right-hand note, so the description keeps its full line.
    private var width: CGFloat {
        menu.sections.flatMap(\.options).contains { $0.trailing != nil } ? 380 : 280
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(menu.sections) { section in
                    if let title = section.title, !section.options.isEmpty {
                        Text(title)
                            .font(AeroricType.sectionLabel())
                            .foregroundStyle(AeroricColor.textTertiary)
                            .padding(.horizontal, AeroricSpace.m)
                            .padding(.top, AeroricSpace.s)
                            .padding(.bottom, 2)
                    }
                    ForEach(section.options) { option in row(option) }
                }
                if let note = menu.note {
                    // 1211 (user): a quiet footnote under the rows, not a row
                    // of its own.
                    Text(note)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .padding(.horizontal, AeroricSpace.m)
                        .padding(.top, 2)
                        .padding(.bottom, AeroricSpace.xs)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(AeroricSpace.xs)
            .background {
                GeometryReader { geometry in
                    Color.clear.preference(key: PickerContentFrame.self,
                                           value: geometry.frame(in: .named(Self.space)))
                }
            }
        }
        .coordinateSpace(name: Self.space)
        .modifier(PickerScrollEdges(edges: $edges))
        .scrollIndicators(.hidden)
        .frame(width: width)
        .frame(maxHeight: Self.maxHeight)
        .fixedSize(horizontal: false, vertical: true)
        // 1210f: a long list cut mid-row read as clipped. Where rows go on
        // past an edge, that edge fades, so the cut reads as "more here".
        .mask {
            VStack(spacing: 0) {
                LinearGradient(stops: Self.fadeStops(cut: edges.top).reversed().map { .init(color: $0.color, location: 1 - $0.location) },
                               startPoint: .top, endPoint: .bottom)
                    .frame(height: Self.fade)
                Color.black
                LinearGradient(stops: Self.fadeStops(cut: edges.bottom), startPoint: .top, endPoint: .bottom)
                    .frame(height: Self.fade)
            }
        }
        .focusable()
        .focusEffectDisabled()
        .focused($focused)
        .onAppear {
            highlighted = menu.sections.flatMap(\.options).first(where: \.selected)?.id ?? enabledIDs.first
            focused = true
        }
        .onKeyPress(.downArrow) { move(1) }
        .onKeyPress(.upArrow) { move(-1) }
        .onKeyPress(.return) {
            guard let highlighted else { return .ignored }
            onSelect(highlighted)
            return .handled
        }
        .accessibilityIdentifier("\(identifier).menu")
    }

    static let space = "picker.list"

    /// Which edges have rows past them, for a list `contentHeight` tall
    /// scrolled `offset` down in a view `visible` tall.
    nonisolated static func cutEdges(contentHeight: CGFloat, offset: CGFloat, visible: CGFloat) -> CutEdges {
        guard visible > 0, contentHeight > visible + 1 else { return CutEdges() }
        return CutEdges(top: offset > 1, bottom: offset + visible < contentHeight - 1)
    }

    private func move(_ step: Int) -> KeyPress.Result {
        let ids = enabledIDs
        guard !ids.isEmpty else { return .ignored }
        let index = highlighted.flatMap { ids.firstIndex(of: $0) } ?? (step > 0 ? -1 : ids.count)
        highlighted = ids[(index + step + ids.count) % ids.count]
        return .handled
    }

    private func row(_ option: PickerOption) -> some View {
        // Flatter rows (2026-10-26 D): 24pt, or 36pt with a description line.
        HoverCapsuleRow(selected: highlighted == option.id && option.isEnabled,
                        height: option.detail == nil && option.disabledReason == nil ? 24 : 36,
                        horizontalPadding: AeroricSpace.m) {
            onSelect(option.id)
        } label: {
            HStack(spacing: AeroricSpace.s) {
                if let mark = option.mark {
                    PickerMarkView(mark: mark, size: 14).frame(width: 16)
                } else if let symbol = option.systemImage {
                    Image(systemName: symbol)
                        .font(.system(size: 12))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .frame(width: 16)
                }
                VStack(alignment: .leading, spacing: 0) {
                    Text(option.title)
                        .font(.system(size: AeroricType.secondary, weight: .medium))
                        .foregroundStyle(AeroricColor.text)
                        .lineLimit(1)
                    if let detail = option.disabledReason ?? option.detail {
                        Text(detail)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(option.isEnabled ? AeroricColor.textTertiary : AeroricColor.warning)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                }
                Spacer(minLength: AeroricSpace.s)
                if let trailing = option.trailing {
                    Text(trailing)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .lineLimit(1)
                        .fixedSize()
                }
                if option.selected {
                    Image(systemName: "checkmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(AeroricColor.accent)
                }
            }
            .opacity(option.isEnabled ? 1 : 0.6)
        }
        .disabled(!option.isEnabled)
        .onHover { if $0 && option.isEnabled { highlighted = option.id } }
        .accessibilityValue(option.selected ? "当前" : "")
        .accessibilityHint(option.disabledReason ?? "")
        .accessibilityIdentifier("\(identifier).option.\(option.id)")
    }
}

/// A `PickerMark` drawn at `size`.
struct PickerMarkView: View {
    let mark: PickerMark
    let size: CGFloat

    var body: some View {
        switch mark {
        case let .harness(harness):
            HarnessLogo(harness: harness, agent: nil, size: size)
        case .model:
            ModelMark(size: size)
        }
    }
}

/// The model mark (2026-12-10, user: a model icon with some design): a
/// four-pointed spark with curved sides and a small one beside it, filled
/// sky to iris like the app icon.
struct ModelMark: View {
    var size: CGFloat = 13

    var body: some View {
        ZStack(alignment: .topTrailing) {
            Spark()
                .fill(LinearGradient(colors: [AeroricHue.sky, AeroricHue.iris],
                                     startPoint: .topLeading, endPoint: .bottomTrailing))
                .frame(width: size * 0.82, height: size * 0.82)
                .frame(width: size, height: size, alignment: .bottomLeading)
            Spark()
                .fill(AeroricHue.iris.opacity(0.85))
                .frame(width: size * 0.34, height: size * 0.34)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    /// Four points joined by inward curves.
    struct Spark: Shape {
        func path(in rect: CGRect) -> Path {
            let c = CGPoint(x: rect.midX, y: rect.midY)
            let top = CGPoint(x: rect.midX, y: rect.minY)
            let right = CGPoint(x: rect.maxX, y: rect.midY)
            let bottom = CGPoint(x: rect.midX, y: rect.maxY)
            let left = CGPoint(x: rect.minX, y: rect.midY)
            let pull: CGFloat = 0.18
            func toward(_ p: CGPoint) -> CGPoint {
                CGPoint(x: c.x + (p.x - c.x) * pull, y: c.y + (p.y - c.y) * pull)
            }
            var path = Path()
            path.move(to: top)
            path.addQuadCurve(to: right, control: toward(CGPoint(x: rect.maxX, y: rect.minY)))
            path.addQuadCurve(to: bottom, control: toward(CGPoint(x: rect.maxX, y: rect.maxY)))
            path.addQuadCurve(to: left, control: toward(CGPoint(x: rect.minX, y: rect.maxY)))
            path.addQuadCurve(to: top, control: toward(CGPoint(x: rect.minX, y: rect.minY)))
            path.closeSubpath()
            return path
        }
    }
}

/// The picker list's frame in its scroll view, for the edge fades.
struct PickerContentFrame: PreferenceKey {
    static let defaultValue = CGRect.zero
    static func reduce(value: inout CGRect, nextValue: () -> CGRect) { value = nextValue() }
}

/// The edges of a scrolling list with rows past them.
struct CutEdges: Equatable, Sendable {
    var top = false
    var bottom = false
}

/// Keeps `edges` current as the list scrolls. 1210g: reading the list's
/// frame through a preference never fired inside the popover (no fade at
/// all), so macOS 15 and later read the scroll view's own geometry; 14 keeps
/// the preference.
private struct PickerScrollEdges: ViewModifier {
    @Binding var edges: CutEdges

    func body(content: Content) -> some View {
        if #available(macOS 15.0, *) {
            content.onScrollGeometryChange(for: CutEdges.self) { geometry in
                PickerMenuList.cutEdges(contentHeight: geometry.contentSize.height,
                                        offset: geometry.contentOffset.y + geometry.contentInsets.top,
                                        visible: geometry.containerSize.height)
            } action: { _, new in
                edges = new
            }
        } else {
            content.onPreferenceChange(PickerContentFrame.self) { frame in
                edges = PickerMenuList.cutEdges(contentHeight: frame.height, offset: -frame.minY,
                                                visible: PickerMenuList.maxHeight)
            }
        }
    }
}
