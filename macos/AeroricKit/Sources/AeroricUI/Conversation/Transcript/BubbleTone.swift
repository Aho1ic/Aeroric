import AppKit
import SwiftUI

/// 2026-12-10: the colour of the person's own messages in a session (外观 ›
/// 我的消息颜色), after the user's references: one solid colour, raised off
/// the page. A few presets, each with a light and a dark colour, or one
/// colour of the person's own per theme. (A pair's `end` was the far end
/// of a gradient, dropped on the user's word the same day; the bubble
/// draws `start`.)
public enum BubbleTone: String, CaseIterable, Identifiable, Sendable {
    case sky
    case graphite
    case mint
    case peach
    case dusk
    case custom

    public static let storageKey = "appearance.bubbleTone"
    public static let customLightKey = "appearance.bubbleTone.light"
    public static let customDarkKey = "appearance.bubbleTone.dark"

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .sky: "晴空"
        case .graphite: "石墨"
        case .mint: "薄荷"
        case .peach: "蜜桃"
        case .dusk: "暮紫"
        case .custom: "自定义"
        }
    }

    /// The colour (`start`) and a close neighbour (`end`, kept for the
    /// readability check).
    public struct Pair: Equatable, Sendable {
        public let start: UInt32
        public let end: UInt32
    }

    public func preset(dark: Bool) -> Pair {
        switch (self, dark) {
        case (.sky, false), (.custom, false): Pair(start: 0xE0E5FB, end: 0xE6E1FA)
        case (.sky, true), (.custom, true): Pair(start: 0x23252E, end: 0x25242F)
        case (.graphite, false): Pair(start: 0xF1F3F6, end: 0xEBEDF1)
        case (.graphite, true): Pair(start: 0x212329, end: 0x24262C)
        case (.mint, false): Pair(start: 0xDCF2E9, end: 0xDDECF6)
        case (.mint, true): Pair(start: 0x1C2826, end: 0x1D2530)
        case (.peach, false): Pair(start: 0xFCE6DB, end: 0xF8E0EA)
        case (.peach, true): Pair(start: 0x2C2420, end: 0x2C2129)
        case (.dusk, false): Pair(start: 0xEAE1FB, end: 0xE0E5FB)
        case (.dusk, true): Pair(start: 0x272035, end: 0x222438)
        }
    }

    /// What this appearance draws; a custom colour that is missing or
    /// unreadable falls back to 晴空.
    public static func pair(raw: String, customLight: String, customDark: String, dark: Bool) -> Pair {
        let tone = BubbleTone(rawValue: raw) ?? .sky
        guard tone == .custom else { return tone.preset(dark: dark) }
        guard let base = hex(dark ? customDark : customLight) else { return BubbleTone.sky.preset(dark: dark) }
        return Pair(start: base, end: mix(base, dark ? 0.04 : -0.03))
    }

    // MARK: Hex

    public static func hex(_ text: String) -> UInt32? {
        var body = text.trimmingCharacters(in: .whitespaces)
        if body.hasPrefix("#") { body.removeFirst() }
        guard body.count == 6, let value = UInt32(body, radix: 16) else { return nil }
        return value
    }

    public static func string(_ hex: UInt32) -> String { String(format: "#%06X", hex & 0xFFFFFF) }

    public static func hex(of color: Color) -> UInt32? {
        guard let rgb = NSColor(color).usingColorSpace(.sRGB) else { return nil }
        func channel(_ value: CGFloat) -> UInt32 { UInt32((min(max(value, 0), 1) * 255).rounded()) }
        return channel(rgb.redComponent) << 16 | channel(rgb.greenComponent) << 8 | channel(rgb.blueComponent)
    }

    public static func color(_ hex: UInt32) -> Color {
        Color(.sRGB, red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255,
              blue: Double(hex & 0xFF) / 255)
    }

    /// `hex` moved `amount` of the way toward white (positive) or black
    /// (negative).
    public static func mix(_ hex: UInt32, _ amount: Double) -> UInt32 {
        let target: Double = amount >= 0 ? 255 : 0
        let fraction = min(abs(amount), 1)
        func channel(_ shift: UInt32) -> UInt32 {
            let value = Double((hex >> shift) & 0xFF)
            return UInt32((value + (target - value) * fraction).rounded()) << shift
        }
        return channel(16) | channel(8) | channel(0)
    }

    // MARK: Readability

    /// WCAG contrast ratio between two opaque colours.
    public static func contrast(_ a: UInt32, _ b: UInt32) -> Double {
        func luminance(_ hex: UInt32) -> Double {
            func linear(_ shift: UInt32) -> Double {
                let value = Double((hex >> shift) & 0xFF) / 255
                return value <= 0.03928 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
            }
            return 0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
        }
        let (x, y) = (luminance(a), luminance(b))
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }

    /// Whether the words (`AeroricColor.text` in the look in use) stay
    /// readable on both ends (4.5 : 1).
    public static func readable(_ pair: Pair, dark: Bool) -> Bool {
        readable(pair, dark: dark, look: AeroricPalette.shared.look, systemContrast: false)
    }

    static func readable(_ pair: Pair, dark: Bool, look: PaletteLook, systemContrast: Bool) -> Bool {
        guard case let .rgb(text) = AeroricPalette.swatch(.text, look, dark: dark, systemContrast: systemContrast)
        else { return true }
        return contrast(pair.start, text) >= 4.5 && contrast(pair.end, text) >= 4.5
    }
}

public extension View {
    /// The ground of the person's own message: the chosen colour, raised.
    func messageBubbleSurface(in shape: some InsettableShape) -> some View {
        modifier(MessageBubbleSurface(shape: shape))
    }
}

struct MessageBubbleSurface<S: InsettableShape>: ViewModifier {
    let shape: S
    @AppStorage(BubbleTone.storageKey) private var toneRaw = BubbleTone.sky.rawValue
    @AppStorage(BubbleTone.customLightKey) private var customLight = ""
    @AppStorage(BubbleTone.customDarkKey) private var customDark = ""
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    /// 2026-12-10, third pass (user): one solid colour, no light edge, and
    /// more depth — a soft inner shade along the bottom, a dark hairline
    /// rim, and two shadows (one close, one wide) lifting it off the page.
    func body(content: Content) -> some View {
        let dark = scheme == .dark
        let pair = BubbleTone.pair(raw: toneRaw, customLight: customLight, customDark: customDark, dark: dark)
        let fill = BubbleTone.color(pair.start)
        content
            .background {
                shape.fill(fill.shadow(.inner(color: .black.opacity(dark ? 0.32 : 0.07), radius: 3, x: 0, y: -2)))
            }
            .overlay {
                shape.inset(by: -0.5)
                    .strokeBorder(rim(dark: dark), lineWidth: contrast.isHigh ? 1 : 0.5)
                    .allowsHitTesting(false)
            }
            .shadow(color: .black.opacity(dark ? 0.38 : 0.08), radius: 2, y: 1.5)
            .shadow(color: .black.opacity(dark ? 0.5 : 0.12), radius: 18, y: 9)
    }

    private func rim(dark: Bool) -> Color {
        if contrast.isHigh { return dark ? .white.opacity(0.5) : .black.opacity(0.4) }
        return dark ? .black.opacity(0.55) : .black.opacity(0.06)
    }
}
