import SwiftUI

/// 2026-12-08: a section of the right sidebar or the session card: its own
/// icon, a short title, a count, and a body that folds. Which ones are open
/// is remembered.
struct PanelFold<Content: View>: View {
    let glyph: AeroricGlyph
    let title: String
    var badge: String?
    var badgeTint: Color?
    @AppStorage private var open: Bool
    @ViewBuilder let content: () -> Content
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(_ glyph: AeroricGlyph, _ title: String, key: String, startsOpen: Bool = true, badge: String? = nil,
         badgeTint: Color? = nil, @ViewBuilder content: @escaping () -> Content) {
        self.glyph = glyph
        self.title = title
        self.badge = badge
        self.badgeTint = badgeTint
        self.content = content
        _open = AppStorage(wrappedValue: startsOpen, "panel.open.\(key)")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            Button {
                withAnimation(AeroricMotion.animation(AeroricMotion.standard, reduceMotion: reduceMotion)) { open.toggle() }
            } label: {
                HStack(spacing: AeroricSpace.m) {
                    GlyphTile(glyph, size: 22)
                    Text(title)
                        .font(.system(size: AeroricType.secondary, weight: .semibold))
                        .foregroundStyle(AeroricColor.text)
                        .lineLimit(1)
                    if let badge {
                        Text(badge)
                            .font(.system(size: AeroricType.caption, weight: .semibold).monospacedDigit())
                            .foregroundStyle(badgeTint ?? glyph.tint)
                            .padding(.horizontal, 6)
                            .frame(height: 16)
                            .background((badgeTint ?? glyph.tint).opacity(0.14), in: Capsule(style: .continuous))
                            .fixedSize()
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .rotationEffect(.degrees(open ? 90 : 0))
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(title)\(badge.map { "，\($0)" } ?? "")，\(open ? "已展开" : "已收起")")
            if open { content().environment(\.inPanelFold, true) }
        }
        .padding(AeroricSpace.l)
        .background(AeroricColor.layer1, in: AeroricRadius.shape(AeroricRadius.l))
        .overlay { AeroricRadius.shape(AeroricRadius.l).strokeBorder(AeroricColor.separator1, lineWidth: 1) }
    }
}

private struct InPanelFoldKey: EnvironmentKey { static let defaultValue = false }

extension EnvironmentValues {
    /// Inside a `PanelFold`, whose header already names the section.
    var inPanelFold: Bool {
        get { self[InPanelFoldKey.self] }
        set { self[InPanelFoldKey.self] = newValue }
    }
}

/// A section's own title, left out under a fold that already says it.
struct PanelLead: View {
    let title: String
    @Environment(\.inPanelFold) private var inPanelFold
    var body: some View { if !inPanelFold { CheckpointSectionLabel(title: title) } }
}
