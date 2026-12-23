import AppKit
import SwiftUI

/// The single colour vocabulary of the redesign (overhaul M1).
///
/// Roles, not hues: each one is a dynamic `NSColor` resolved per appearance
/// (light, dark, and both increased-contrast variants), so a view never
/// branches on the colour scheme. The values are in `AeroricPalette`, which
/// follows 外观 › 对比度 and 配色; they start from the cool neutral scale the
/// user picked (DeepSeek Harness light/dark relation). This is the only colour
/// vocabulary; the old `SessionPalette` / `Color.ds*` forwarders were removed.
///
/// Read a colour in `body`: one kept in a `static let`, or read only inside a
/// `Canvas` closure, does not follow a change of look.
public enum AeroricColor {
    private static func role(_ role: AeroricRole) -> Color { AeroricPalette.shared.color(role) }

    // MARK: Surfaces

    /// Opaque reading area: conversation, code, diff, terminal surroundings.
    public static var canvas: Color { role(.canvas) }
    /// Tint laid over the sidebar glass; also the sidebar fill when
    /// transparency is reduced.
    public static var sidebar: Color { role(.sidebar) }
    /// First raised layer: cards, inspector content, inputs at rest.
    public static var layer1: Color { role(.layer1) }
    /// Second layer: chips, hover-level fills inside cards.
    public static var layer2: Color { role(.layer2) }
    /// Third layer: pressed chips, popover rows.
    public static var layer3: Color { role(.layer3) }

    // MARK: Text

    public static var text: Color { role(.text) }
    public static var textSecondary: Color { role(.textSecondary) }
    public static var textTertiary: Color { role(.textTertiary) }

    // MARK: Lines (alpha ladder, never solid greys)

    public static var separator1: Color { role(.separator1) }
    public static var separator2: Color { role(.separator2) }
    public static var separator3: Color { role(.separator3) }
    public static var separator4: Color { role(.separator4) }

    // MARK: Interaction

    /// Capsule hover fill (codeg rows, ghost buttons).
    public static var hover: Color { role(.hover) }
    public static var pressed: Color { role(.pressed) }
    /// Selected row / open-menu capsule: accent-tinted, one step stronger than hover.
    public static var selection: Color { role(.selection) }
    /// Focus, links, selected glyphs. Decoration only — primary buttons use `primary`.
    public static var accent: Color { role(.accent) }
    /// Words and marks on an `accent` fill (a picked day) or on a gradient of hues.
    public static var onAccent: Color { role(.onAccent) }
    /// Primary button fill: near-black in light, near-white in dark.
    public static var primary: Color { role(.primary) }
    public static var onPrimary: Color { role(.onPrimary) }
    /// Decorative hues for capability / category marks (never status). Tints
    /// are `.opacity(0.12)` of these.
    public static var teal: Color { role(.teal) }
    public static var violet: Color { role(.violet) }

    // MARK: Status (fixed meaning across the app)

    public static var success: Color { role(.success) }
    public static var warning: Color { role(.warning) }
    public static var danger: Color { role(.danger) }
    /// Running / in progress: a calm blue-grey, not the accent.
    public static var running: Color { role(.running) }

    // MARK: Elevation

    public static var shadow: Color { role(.shadow) }

    // MARK: Resolution

    public enum Swatch: Equatable, Sendable {
        case rgb(UInt32)
        case rgba(UInt32, CGFloat)
        case white(CGFloat)
        case black(CGFloat)

        var nsColor: NSColor {
            switch self {
            case let .rgb(hex): return Self.color(hex, alpha: 1)
            case let .rgba(hex, alpha): return Self.color(hex, alpha: alpha)
            case let .white(alpha): return NSColor(srgbRed: 1, green: 1, blue: 1, alpha: alpha)
            case let .black(alpha): return NSColor(srgbRed: 0, green: 0, blue: 0, alpha: alpha)
            }
        }

        private static func color(_ hex: UInt32, alpha: CGFloat) -> NSColor {
            NSColor(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255,
                    green: CGFloat((hex >> 8) & 0xFF) / 255,
                    blue: CGFloat(hex & 0xFF) / 255, alpha: alpha)
        }
    }

    static let appearances: [NSAppearance.Name] = [
        .aqua, .darkAqua, .accessibilityHighContrastAqua, .accessibilityHighContrastDarkAqua,
    ]

    /// The four appearances a role answers for. Takes the matched appearance
    /// name (the system supplies the high-contrast names when Increase
    /// Contrast is on); a role without contrast values falls back.
    static func swatch(for match: NSAppearance.Name?, light: Swatch, dark: Swatch,
                       lightContrast: Swatch?, darkContrast: Swatch?) -> Swatch {
        switch match {
        case .accessibilityHighContrastDarkAqua: return darkContrast ?? dark
        case .accessibilityHighContrastAqua: return lightContrast ?? light
        case .darkAqua: return dark
        default: return light
        }
    }

    public static func dynamic(light: Swatch, dark: Swatch,
                               lightContrast: Swatch? = nil, darkContrast: Swatch? = nil) -> Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            swatch(for: appearance.bestMatch(from: appearances), light: light, dark: dark,
                   lightContrast: lightContrast, darkContrast: darkContrast).nsColor
        })
    }
}
