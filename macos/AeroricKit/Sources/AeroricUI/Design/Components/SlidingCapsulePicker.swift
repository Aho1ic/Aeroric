import SwiftUI

/// A capsule picker whose selection is a pill that slides from the old
/// choice to the new one (2026-10-27, user request; codeg `agent-selector`'s
/// "sliding droplet"). Optionally only the selected choice shows its title
/// and the others collapse to their icon, the title opening as the pill
/// arrives.
///
/// ADR-001 asks adjacent exclusive selectors to use the system segmented
/// control; the user explicitly asked for this motion, which
/// `NSSegmentedControl` cannot draw. Semantics stay those of a segmented
/// control: one accessibility group, each choice a button with the selected
/// trait, ←/→ move the selection while it is focused, Reduce Motion skips the
/// slide.
public struct SlidingCapsulePicker<Option: Hashable>: View {
    public enum TitleMode: Sendable {
        case always
        /// Icons only, except the selected choice (the harness slider).
        case selectedOnly
    }

    public enum Size: Sendable {
        case regular
        /// The new-session scenario tabs.
        case large
    }

    public struct Segment: Identifiable {
        public let value: Option
        public let title: String
        public let systemImage: String?
        /// An asset-catalog image; wins over `systemImage`.
        public let asset: String?
        /// One of Aeroric's own icons, in colour; wins over `systemImage`.
        public let glyph: AeroricGlyph?
        public let isEnabled: Bool
        public let help: String?
        public var id: Option { value }

        public init(value: Option, title: String, systemImage: String? = nil, asset: String? = nil,
                    glyph: AeroricGlyph? = nil, isEnabled: Bool = true, help: String? = nil) {
            self.glyph = glyph
            self.value = value
            self.title = title
            self.systemImage = systemImage
            self.asset = asset
            self.isEnabled = isEnabled
            self.help = help
        }
    }

    @Binding private var selection: Option
    private let segments: [Segment]
    private let groupTitle: String
    private let titleMode: TitleMode
    private let size: Size
    private let identifier: String?
    private let fill: Bool
    private let recessed: Bool
    @Namespace private var thumb
    /// What the pill shows. Changed inside `withAnimation` before the binding
    /// is written, so it slides whatever stores the value: a write through
    /// `@AppStorage` lands outside the animation transaction and the pill
    /// used to jump (外观 / 材质 / 字体, 2026-10-29).
    @State private var shown: Option?
    @FocusState private var focused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isEnabled) private var isEnabled

    /// Slide timing: a soft spring (≈ codeg's 300 ms ease-in-out).
    static var slide: Animation { .spring(response: 0.34, dampingFraction: 0.82) }

    public init(selection: Binding<Option>, groupTitle: String, titleMode: TitleMode = .always,
                size: Size = .regular, identifier: String? = nil, fill: Bool = false,
                recessed: Bool = false, segments: [Segment]) {
        _selection = selection
        self.segments = segments
        self.groupTitle = groupTitle
        self.titleMode = titleMode
        self.size = size
        self.identifier = identifier
        self.fill = fill
        self.recessed = recessed
    }

    // Regular is the approved harness slider (2026-10-27); large is a touch bigger.
    private var height: CGFloat { size == .large ? 32 : 28 }
    private var iconSide: CGFloat { size == .large ? 17 : 16 }
    private var fontSize: CGFloat { size == .large ? AeroricType.body + 1 : AeroricType.body }

    /// Pure: whether `segment` shows its title for `selection`. A segment
    /// without an image always keeps its title so it is never blank.
    static func showsTitle(_ segment: Segment, selection: Option, mode: TitleMode) -> Bool {
        let hasImage = segment.asset != nil || segment.glyph != nil || segment.systemImage != nil
        return mode == .always || !hasImage || segment.value == selection
    }

    /// Pure: the enabled neighbour `step` places away (←/→), or nil.
    static func neighbour(of selection: Option, step: Int, in segments: [Segment]) -> Option? {
        guard let start = segments.firstIndex(where: { $0.value == selection }) else { return nil }
        var index = start + step
        while segments.indices.contains(index) {
            if segments[index].isEnabled { return segments[index].value }
            index += step
        }
        return nil
    }

    public var body: some View {
        HStack(spacing: 2) {
            ForEach(segments) { segment in
                button(segment)
            }
        }
        .padding(3)
        // `recessed` (the aux tab strip, 2026-11-05): a track sunk below a
        // deeper panel ground and a raised pill, instead of a bright track.
        .background(recessed ? AeroricColor.canvas.opacity(0.7) : AeroricColor.layer2.opacity(0.7),
                    in: Capsule(style: .continuous))
        .overlay {
            Capsule(style: .continuous)
                .strokeBorder(AeroricColor.separator1.opacity(recessed ? 0.5 : 1), lineWidth: 1)
        }
        .focusable()
        .focused($focused)
        .focusEffectDisabled()
        .onKeyPress(.leftArrow) { move(-1) }
        .onKeyPress(.rightArrow) { move(1) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(groupTitle)
        .accessibilityIdentifier(identifier ?? "")
        .opacity(isEnabled ? 1 : 0.5)
        // A change from elsewhere (another window, a reset) slides too.
        .onChange(of: selection) { _, value in
            guard value != shown else { return }
            if reduceMotion { shown = value } else { withAnimation(Self.slide) { shown = value } }
        }
    }

    private func move(_ step: Int) -> KeyPress.Result {
        guard let next = Self.neighbour(of: current, step: step, in: segments) else { return .ignored }
        choose(next)
        return .handled
    }

    private var current: Option { shown ?? selection }

    private func choose(_ value: Option) {
        guard value != current else { return }
        if reduceMotion {
            shown = value
        } else {
            withAnimation(Self.slide) { shown = value }
        }
        selection = value
    }

    private func button(_ segment: Segment) -> some View {
        let selected = segment.value == current
        let titled = Self.showsTitle(segment, selection: current, mode: titleMode)
        return Button { choose(segment.value) } label: {
            HStack(spacing: AeroricSpace.s) {
                if let asset = segment.asset {
                    Image(asset).resizable().scaledToFit().frame(width: iconSide, height: iconSide)
                } else if let glyph = segment.glyph {
                    GlyphIcon(glyph, size: iconSide + 2)
                } else if let symbol = segment.systemImage {
                    Image(systemName: symbol).font(.system(size: iconSide - 3, weight: .medium))
                }
                if titled {
                    Text(segment.title)
                        .font(.system(size: fontSize, weight: selected ? .semibold : .medium))
                        .lineLimit(1)
                        .fixedSize()
                        .transition(.opacity.combined(with: .scale(scale: 0.85, anchor: .leading)))
                }
            }
            .foregroundStyle(selected ? AeroricColor.text : AeroricColor.textSecondary)
            .padding(.horizontal, titled ? AeroricSpace.l : AeroricSpace.m + 1)
            // `fill`: the segments share the offered width (the aux tab strip).
            .frame(maxWidth: fill ? .infinity : nil)
            .frame(height: height)
            .background {
                if selected {
                    Capsule(style: .continuous)
                        .fill(recessed ? AeroricColor.layer2 : AeroricColor.canvas)
                        .overlay { Capsule(style: .continuous).strokeBorder(AeroricColor.separator2, lineWidth: 1) }
                        .shadow(color: AeroricColor.shadow, radius: 3, y: 1)
                        .matchedGeometryEffect(id: "thumb", in: thumb)
                }
            }
            .contentShape(Capsule(style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(!segment.isEnabled)
        .opacity(segment.isEnabled ? 1 : 0.45)
        .help(segment.help ?? segment.title)
        .accessibilityLabel(segment.title)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
