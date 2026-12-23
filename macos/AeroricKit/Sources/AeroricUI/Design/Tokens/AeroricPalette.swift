import AppKit
import Observation
import SwiftUI

// 2026-12-22 (外观 › 对比度 / 配色): what each colour role is worth, in every
// look. Views keep reading `AeroricColor`; this file decides the value.

/// Every role `AeroricColor`, `AeroricHue` and `WorkLook` offer.
enum AeroricRole: Int, CaseIterable, Sendable {
    case canvas, sidebar, layer1, layer2, layer3
    case text, textSecondary, textTertiary
    case separator1, separator2, separator3, separator4
    case hover, pressed, selection
    case accent, onAccent, primary, onPrimary, teal, violet
    case success, warning, danger, running
    case shadow
    case hueSky, hueJade, hueIris, hueIndigo, hueAmber, hueCoral, hueRose, hueSlate
    case builtinInk
    case boardLane, boardCard, boardDoneCard, boardQueuedCard, boardField
}

/// 外观 › 对比度.
enum PaletteContrast: String, CaseIterable, Identifiable, Sendable {
    case standard, high
    var id: String { rawValue }
    var title: String { self == .high ? "高对比度" : "默认" }
}

/// 外观 › 浅色配色 / 深色配色, chosen for each theme on its own. A new preset
/// is a case here, its title and its table in `value(_:dark:)`.
enum PalettePreset: String, CaseIterable, Identifiable, Sendable {
    case standard, grey
    var id: String { rawValue }
    var title: String {
        switch self {
        case .standard: "默认"
        case .grey: "纯灰"
        }
    }
}

/// What the person chose, all of it.
struct PaletteLook: Hashable, Sendable {
    var contrast: PaletteContrast = .standard
    var light: PalettePreset = .standard
    var dark: PalettePreset = .standard
}

/// The look in use. `AeroricColor.text` and the rest read it, so a view that
/// drew a colour draws again when the look changes (as `AeroricTypeScale`
/// does for sizes).
@Observable
final class AeroricPalette: @unchecked Sendable {
    static let contrastKey = "appearance.contrast"
    static let lightKey = "appearance.palette.light"
    static let darkKey = "appearance.palette.dark"

    static let shared = AeroricPalette()

    private(set) var look: PaletteLook
    /// One `Color` per role, made once per look: made again on every read,
    /// no two would be equal and SwiftUI would redraw every view each time.
    private var colors: [Color]
    @ObservationIgnored private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let look = Self.stored(in: defaults)
        self.look = look
        colors = Self.table(look)
    }

    func color(_ role: AeroricRole) -> Color { colors[role.rawValue] }

    /// Take up what the settings page stored.
    func reload() { use(Self.stored(in: defaults)) }

    func use(_ next: PaletteLook) {
        guard next != look else { return }
        colors = Self.table(next)
        look = next
    }

    /// A missing or unknown value is the default look's.
    static func stored(in defaults: UserDefaults) -> PaletteLook {
        func read<Choice: RawRepresentable<String>>(_ key: String, _ fallback: Choice) -> Choice {
            defaults.string(forKey: key).flatMap(Choice.init(rawValue:)) ?? fallback
        }
        return PaletteLook(contrast: read(contrastKey, .standard), light: read(lightKey, .standard),
                           dark: read(darkKey, .standard))
    }

    private static func table(_ look: PaletteLook) -> [Color] {
        AeroricRole.allCases.map { role in
            AeroricColor.dynamic(light: swatch(role, look, dark: false, systemContrast: false),
                                 dark: swatch(role, look, dark: true, systemContrast: false),
                                 lightContrast: swatch(role, look, dark: false, systemContrast: true),
                                 darkContrast: swatch(role, look, dark: true, systemContrast: true))
        }
    }

    /// The value of a role. High contrast is on when either the system's 增强对比度
    /// or the app's choice says so: the app only ever adds to the system.
    static func swatch(_ role: AeroricRole, _ look: PaletteLook, dark: Bool,
                       systemContrast: Bool) -> AeroricColor.Swatch {
        if look.contrast == .high || systemContrast, let strong = role.highContrast(dark: dark) { return strong }
        let preset = dark ? look.dark : look.light
        return preset.value(role, dark: dark) ?? role.standard(dark: dark)
    }
}

extension ColorSchemeContrast {
    /// Whether to draw for high contrast: the system's setting or the app's.
    var isHigh: Bool { self == .increased || AeroricPalette.shared.look.contrast == .high }
}

// MARK: - Values

extension AeroricRole {
    /// The default look.
    func standard(dark: Bool) -> AeroricColor.Swatch {
        switch self {
        case .canvas: dark ? .rgb(0x151517) : .rgb(0xFFFFFF)
        case .sidebar: dark ? .rgb(0x1B1B1C) : .rgb(0xF5F6F8)
        case .layer1: dark ? .rgb(0x232324) : .rgb(0xF9FAFB)
        case .layer2: dark ? .rgb(0x2C2C2E) : .rgb(0xF1F3F5)
        case .layer3: dark ? .rgb(0x353638) : .rgb(0xE9ECEF)
        // 2026-10-29: dark text dimmed twice at the owner's request (was F2F3F5 /
        // B8BCC2 / 8B9097, ~17:1 on the canvas, read as glaring): body 10.5:1,
        // secondary 6.3:1, tertiary 4.5:1 (the floor for small text).
        case .text: dark ? .rgb(0xC2C5CA) : .rgb(0x0F1115)
        case .textSecondary: dark ? .rgb(0x94989E) : .rgb(0x61666B)
        case .textTertiary: dark ? .rgb(0x7A7F85) : .rgb(0x8A8F96)
        case .separator1: dark ? .white(0.06) : .black(0.04)
        case .separator2: dark ? .white(0.12) : .black(0.10)
        case .separator3: dark ? .white(0.16) : .black(0.12)
        case .separator4: dark ? .white(0.20) : .black(0.16)
        case .hover: dark ? .white(0.08) : .rgba(0x263148, 0.06)
        case .pressed: dark ? .white(0.12) : .rgba(0x263148, 0.10)
        case .selection: dark ? .rgba(0x7AAAFF, 0.16) : .rgba(0x4176E6, 0.12)
        case .accent: dark ? .rgb(0x7AAAFF) : .rgb(0x4176E6)
        case .onAccent: .rgb(0xFFFFFF)
        case .primary: dark ? .rgb(0xE9EBEE) : .rgb(0x17181B)
        case .onPrimary: dark ? .rgb(0x151517) : .rgb(0xFFFFFF)
        case .teal: dark ? .rgb(0x5CC9A7) : .rgb(0x16856F)
        case .violet: dark ? .rgb(0xA992F2) : .rgb(0x7A5AD6)
        case .success: dark ? .rgb(0x22C55E) : .rgb(0x16A34A)
        case .warning: dark ? .rgb(0xF59E0B) : .rgb(0xD97706)
        case .danger: dark ? .rgb(0xF25A5A) : .rgb(0xEC1313)
        case .running: dark ? .rgb(0x8FA9CF) : .rgb(0x5B7BA8)
        case .shadow: dark ? .black(0.45) : .black(0.10)
        case .hueSky: dark ? .rgb(0x62B8FF) : .rgb(0x1C7FE0)
        case .hueJade: dark ? .rgb(0x4ADFB0) : .rgb(0x0B8F6C)
        case .hueIris: dark ? .rgb(0xB39DFF) : .rgb(0x7A58EA)
        case .hueIndigo: dark ? .rgb(0x93A2FF) : .rgb(0x4B5BE0)
        case .hueAmber: dark ? .rgb(0xFFC14D) : .rgb(0xB86A00)
        case .hueCoral: dark ? .rgb(0xFF9A7A) : .rgb(0xD9502E)
        case .hueRose: dark ? .rgb(0xFF8FB8) : .rgb(0xCF3F7C)
        case .hueSlate: dark ? .rgb(0x9DB0C8) : .rgb(0x5B6B82)
        case .builtinInk: dark ? .rgb(0xB29EFF) : .rgb(0x7A59EB)
        case .boardLane: dark ? .rgb(0x1C1C1E) : .rgb(0xF5F6F8)
        case .boardCard: dark ? .rgb(0x262628) : .rgb(0xFFFFFF)
        case .boardDoneCard: dark ? .rgb(0x222224) : .rgb(0xFFFFFF)
        case .boardQueuedCard: dark ? .rgb(0x202022) : .rgb(0xFFFFFF)
        case .boardField: dark ? .rgb(0x232324) : .rgb(0xF5F6F8)
        }
    }

    /// High contrast, one set for every preset; nil keeps the preset's value
    /// (surfaces, shadow, the primary button). On every surface and on a
    /// selected row: the three text tiers 7:1, the other inks 4.5:1; lines 2–4
    /// are 3:1. Hover and pressed are the exception, kept strong enough to be
    /// seen: on them the tiers are 4.5:1 and the inks 3:1
    /// (`AeroricPaletteTests`).
    func highContrast(dark: Bool) -> AeroricColor.Swatch? {
        switch self {
        case .text: dark ? .rgb(0xFFFFFF) : .rgb(0x000000)
        case .textSecondary: dark ? .rgb(0xE9ECF2) : .rgb(0x353638)
        case .textTertiary: dark ? .rgb(0xD9DDE0) : .rgb(0x3C3E43)
        case .separator1: dark ? .white(0.24) : .black(0.20)
        case .separator2: dark ? .white(0.40) : .black(0.44)
        case .separator3: dark ? .white(0.50) : .black(0.48)
        case .separator4: dark ? .white(0.60) : .black(0.55)
        case .hover: dark ? .white(0.16) : .rgba(0x263148, 0.14)
        case .pressed: dark ? .white(0.22) : .rgba(0x263148, 0.20)
        // Dark: a deeper blue than the accent, so the words on it keep 7:1.
        case .selection: dark ? .rgba(0x4176E6, 0.32) : .rgba(0x4176E6, 0.24)
        case .accent: dark ? .rgb(0xA6C6FF) : .rgb(0x204DAE)
        case .onAccent: dark ? .rgb(0x151517) : .rgb(0xFFFFFF)
        case .teal: dark ? .rgb(0x86E3C6) : .rgb(0x0B5E4E)
        case .violet: dark ? .rgb(0xCABBFA) : .rgb(0x5A3BB8)
        case .success: dark ? .rgb(0x5BE08A) : .rgb(0x0A642A)
        case .warning: dark ? .rgb(0xFFC250) : .rgb(0x8A4600)
        case .danger: dark ? .rgb(0xFF9B9B) : .rgb(0xB00D0D)
        case .running: dark ? .rgb(0xB9CDEB) : .rgb(0x3B5A86)
        case .hueSky: dark ? .rgb(0x9BD3FF) : .rgb(0x0F56A3)
        case .hueJade: dark ? .rgb(0x7DEBC8) : .rgb(0x0B5E48)
        case .hueIris, .builtinInk: dark ? .rgb(0xCDBFFF) : .rgb(0x5A3BC0)
        case .hueIndigo: dark ? .rgb(0xBAC4FF) : .rgb(0x3643B8)
        case .hueAmber: dark ? .rgb(0xFFD07A) : .rgb(0x7D4700)
        case .hueCoral: dark ? .rgb(0xFFB59D) : .rgb(0x9E2F12)
        case .hueRose: dark ? .rgb(0xFFB3CF) : .rgb(0x9A2257)
        case .hueSlate: dark ? .rgb(0xC3D1E3) : .rgb(0x3F4C61)
        case .canvas, .sidebar, .layer1, .layer2, .layer3, .primary, .onPrimary, .shadow,
             .boardLane, .boardCard, .boardDoneCard, .boardQueuedCard, .boardField: nil
        }
    }
}

extension PalettePreset {
    /// What this preset says about a role; nil is the default look's value.
    /// Lines, hover, shadow, status and the hues are the same in every preset.
    func value(_ role: AeroricRole, dark: Bool) -> AeroricColor.Swatch? {
        switch self {
        case .standard: nil
        case .grey: Self.grey(role, dark: dark)
        }
    }

    /// 纯灰, from VS Code's Light Modern and Dark Modern. Ours, not theirs:
    /// both hint greys, the light secondary text, dark `layer1` and the board.
    private static func grey(_ role: AeroricRole, dark: Bool) -> AeroricColor.Swatch? {
        switch role {
        case .canvas: dark ? .rgb(0x1F1F1F) : .rgb(0xFFFFFF)
        case .sidebar: dark ? .rgb(0x181818) : .rgb(0xF8F8F8)
        case .layer1: dark ? .rgb(0x252525) : .rgb(0xF8F8F8)
        case .layer2: dark ? .rgb(0x2B2B2B) : .rgb(0xF2F2F2)
        case .layer3: dark ? .rgb(0x313131) : .rgb(0xE5E5E5)
        case .text: dark ? .rgb(0xCCCCCC) : .rgb(0x3B3B3B)
        case .textSecondary: dark ? .rgb(0x9D9D9D) : .rgb(0x616161)
        case .textTertiary: dark ? .rgb(0x8C8C8C) : .rgb(0x6E6E6E)
        case .selection: dark ? .rgba(0x4DAAFC, 0.16) : .rgba(0x005FB8, 0.12)
        case .accent: dark ? .rgb(0x4DAAFC) : .rgb(0x005FB8)
        case .onAccent: dark ? .rgb(0x1F1F1F) : .rgb(0xFFFFFF)
        case .primary: dark ? .rgb(0xE5E5E5) : .rgb(0x1F1F1F)
        case .onPrimary: dark ? .rgb(0x1F1F1F) : .rgb(0xFFFFFF)
        case .boardLane: dark ? .rgb(0x232323) : .rgb(0xF8F8F8)
        case .boardCard: dark ? .rgb(0x2B2B2B) : .rgb(0xFFFFFF)
        case .boardDoneCard: dark ? .rgb(0x282828) : .rgb(0xFFFFFF)
        case .boardQueuedCard: dark ? .rgb(0x262626) : .rgb(0xFFFFFF)
        case .boardField: dark ? .rgb(0x252525) : .rgb(0xF8F8F8)
        default: nil
        }
    }
}
