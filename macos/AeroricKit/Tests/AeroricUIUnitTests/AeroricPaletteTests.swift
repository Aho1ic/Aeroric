import AppKit
@testable import AeroricUI
import SwiftUI
import XCTest

/// 2026-12-22: 外观 › 对比度 and 配色 (note `2026-12-22-appearance-contrast-and-presets`).
@MainActor
final class AeroricPaletteTests: XCTestCase {
    private typealias Swatch = AeroricColor.Swatch

    override func tearDown() async throws {
        AeroricPalette.shared.use(PaletteLook())
    }

    // MARK: Values

    /// Every role as it was before looks existed: light, dark, and the two
    /// values the system's 增强对比度 gave (nil: none).
    private static let before: [AeroricRole: (Swatch, Swatch, Swatch?, Swatch?)] = [
        .canvas: (.rgb(0xFFFFFF), .rgb(0x151517), nil, nil),
        .sidebar: (.rgb(0xF5F6F8), .rgb(0x1B1B1C), nil, nil),
        .layer1: (.rgb(0xF9FAFB), .rgb(0x232324), nil, nil),
        .layer2: (.rgb(0xF1F3F5), .rgb(0x2C2C2E), nil, nil),
        .layer3: (.rgb(0xE9ECEF), .rgb(0x353638), nil, nil),
        .text: (.rgb(0x0F1115), .rgb(0xC2C5CA), .rgb(0x000000), .rgb(0xFFFFFF)),
        .textSecondary: (.rgb(0x61666B), .rgb(0x94989E), .rgb(0x353638), .rgb(0xE9ECF2)),
        .textTertiary: (.rgb(0x8A8F96), .rgb(0x7A7F85), .rgb(0x43454A), .rgb(0xCFD3D6)),
        .separator1: (.black(0.04), .white(0.06), .black(0.20), .white(0.24)),
        .separator2: (.black(0.10), .white(0.12), .black(0.35), .white(0.40)),
        .separator3: (.black(0.12), .white(0.16), .black(0.45), .white(0.50)),
        .separator4: (.black(0.16), .white(0.20), .black(0.55), .white(0.60)),
        .hover: (.rgba(0x263148, 0.06), .white(0.08), .rgba(0x263148, 0.14), .white(0.16)),
        .pressed: (.rgba(0x263148, 0.10), .white(0.12), .rgba(0x263148, 0.20), .white(0.22)),
        .selection: (.rgba(0x4176E6, 0.12), .rgba(0x7AAAFF, 0.16), .rgba(0x4176E6, 0.24), .rgba(0x7AAAFF, 0.30)),
        .accent: (.rgb(0x4176E6), .rgb(0x7AAAFF), .rgb(0x2A5BC4), .rgb(0xA6C6FF)),
        // White, written at each use before it had a role.
        .onAccent: (.rgb(0xFFFFFF), .rgb(0xFFFFFF), nil, nil),
        .primary: (.rgb(0x17181B), .rgb(0xE9EBEE), nil, nil),
        .onPrimary: (.rgb(0xFFFFFF), .rgb(0x151517), nil, nil),
        .teal: (.rgb(0x16856F), .rgb(0x5CC9A7), nil, nil),
        .violet: (.rgb(0x7A5AD6), .rgb(0xA992F2), nil, nil),
        .success: (.rgb(0x16A34A), .rgb(0x22C55E), nil, nil),
        .warning: (.rgb(0xD97706), .rgb(0xF59E0B), nil, nil),
        .danger: (.rgb(0xEC1313), .rgb(0xF25A5A), nil, nil),
        .running: (.rgb(0x5B7BA8), .rgb(0x8FA9CF), nil, nil),
        .shadow: (.black(0.10), .black(0.45), nil, nil),
        .hueSky: (.rgb(0x1C7FE0), .rgb(0x62B8FF), nil, nil),
        .hueJade: (.rgb(0x0B8F6C), .rgb(0x4ADFB0), nil, nil),
        .hueIris: (.rgb(0x7A58EA), .rgb(0xB39DFF), nil, nil),
        .hueIndigo: (.rgb(0x4B5BE0), .rgb(0x93A2FF), nil, nil),
        .hueAmber: (.rgb(0xB86A00), .rgb(0xFFC14D), nil, nil),
        .hueCoral: (.rgb(0xD9502E), .rgb(0xFF9A7A), nil, nil),
        .hueRose: (.rgb(0xCF3F7C), .rgb(0xFF8FB8), nil, nil),
        .hueSlate: (.rgb(0x5B6B82), .rgb(0x9DB0C8), nil, nil),
        // (0.48, 0.35, 0.92) and (0.70, 0.62, 1), to the nearest of 255 steps.
        .builtinInk: (.rgb(0x7A59EB), .rgb(0xB29EFF), nil, nil),
        .boardLane: (.rgb(0xF5F6F8), .rgb(0x1C1C1E), nil, nil),
        .boardCard: (.rgb(0xFFFFFF), .rgb(0x262628), nil, nil),
        .boardDoneCard: (.rgb(0xFFFFFF), .rgb(0x222224), nil, nil),
        .boardQueuedCard: (.rgb(0xFFFFFF), .rgb(0x202022), nil, nil),
        .boardField: (.rgb(0xF5F6F8), .rgb(0x232324), nil, nil),
    ]

    /// The roles whose high-contrast value was raised on purpose.
    private static let raised: Set<AeroricRole> = [
        .textTertiary, .separator2, .separator3, .selection, .accent, .onAccent, .teal, .violet,
        .success, .warning, .danger, .running, .builtinInk,
        .hueSky, .hueJade, .hueIris, .hueIndigo, .hueAmber, .hueCoral, .hueRose, .hueSlate,
    ]

    private func value(_ role: AeroricRole, _ look: PaletteLook = .init(), dark: Bool, system: Bool = false) -> Swatch {
        AeroricPalette.swatch(role, look, dark: dark, systemContrast: system)
    }

    func testTheDefaultLookIsWhatItAlwaysWas() {
        for role in AeroricRole.allCases {
            guard let old = Self.before[role] else { XCTFail("\(role) is not pinned"); continue }
            XCTAssertEqual(value(role, dark: false), old.0, "\(role) light")
            XCTAssertEqual(value(role, dark: true), old.1, "\(role) dark")
            guard !Self.raised.contains(role) else { continue }
            XCTAssertEqual(value(role, dark: false, system: true), old.2 ?? old.0, "\(role) light, system contrast")
            XCTAssertEqual(value(role, dark: true, system: true), old.3 ?? old.1, "\(role) dark, system contrast")
        }
    }

    /// The table reaches the screen: what a role draws under each of the
    /// system's appearances is its value here.
    func testARoleDrawsItsValue() throws {
        for (name, dark) in [(NSAppearance.Name.aqua, false), (.darkAqua, true)] {
            for role in AeroricRole.allCases {
                XCTAssertEqual(try drawn(AeroricPalette.shared.color(role), name), channels(value(role, dark: dark)),
                               "\(role) \(name.rawValue)")
            }
        }
        AeroricPalette.shared.use(PaletteLook(contrast: .high, light: .grey, dark: .grey))
        XCTAssertEqual(try drawn(AeroricColor.canvas, .darkAqua), [0x1F, 0x1F, 0x1F, 255])
        XCTAssertEqual(try drawn(AeroricColor.text, .aqua), [0, 0, 0, 255])
        XCTAssertEqual(try drawn(AeroricHue.indigo, .darkAqua), channels(value(.hueIndigo, dark: true, system: true)))
        XCTAssertEqual(try drawn(WorkLook.laneFill, .darkAqua), [0x23, 0x23, 0x23, 255])
    }

    private func channels(_ swatch: Swatch) -> [Int] { channels(swatch.nsColor) }

    private func channels(_ color: NSColor) -> [Int] {
        [color.redComponent, color.greenComponent, color.blueComponent, color.alphaComponent].map { Int(($0 * 255).rounded()) }
    }

    private func drawn(_ color: Color, _ name: NSAppearance.Name) throws -> [Int] {
        var out: NSColor?
        try XCTUnwrap(NSAppearance(named: name)).performAsCurrentDrawingAppearance {
            out = NSColor(color).usingColorSpace(.sRGB)
        }
        return channels(try XCTUnwrap(out))
    }

    // MARK: Contrast

    private func rgb(_ swatch: Swatch, over ground: UInt32 = 0xFFFFFF) -> UInt32 {
        let (hex, alpha): (UInt32, CGFloat) = switch swatch {
        case let .rgb(hex): (hex, 1)
        case let .rgba(hex, alpha): (hex, alpha)
        case let .white(alpha): (0xFFFFFF, alpha)
        case let .black(alpha): (0x000000, alpha)
        }
        return [16, 8, 0].reduce(0) { out, shift in
            func channel(_ value: UInt32) -> CGFloat { CGFloat((value >> UInt32(shift)) & 0xFF) }
            return out | UInt32((channel(hex) * alpha + channel(ground) * (1 - alpha)).rounded()) << UInt32(shift)
        }
    }

    private static let words: [AeroricRole] = [.text, .textSecondary, .textTertiary]
    private static let inks: [AeroricRole] = [
        .accent, .success, .warning, .danger, .running, .teal, .violet, .builtinInk,
        .hueSky, .hueJade, .hueIris, .hueIndigo, .hueAmber, .hueCoral, .hueRose, .hueSlate,
    ]
    /// Where a page puts words, and where a selected row can sit.
    private static let grounds: [AeroricRole] = [
        .canvas, .sidebar, .layer1, .layer2, .boardLane, .boardCard, .boardDoneCard, .boardQueuedCard, .boardField,
    ]

    private func looks(_ contrast: PaletteContrast) -> [PaletteLook] {
        PalettePreset.allCases.map { PaletteLook(contrast: contrast, light: $0, dark: $0) }
    }

    /// Every preset, both themes, on the bare ground and on a row that is
    /// selected, under the pointer or pressed.
    func testHighContrastReachesItsFloors() {
        for look in looks(.high) {
            for dark in [false, true] {
                for ground in Self.grounds {
                    let bare = rgb(value(ground, look, dark: dark))
                    func filled(_ role: AeroricRole) -> UInt32 { rgb(value(role, look, dark: dark), over: bare) }
                    // Under the pointer the fill has to show: lower floors.
                    for (name, under, floors) in [("", bare, (7.0, 4.5)), (" selected", filled(.selection), (7.0, 4.5)),
                                                  (" hovered", filled(.hover), (4.5, 3.0)),
                                                  (" pressed", filled(.pressed), (4.5, 3.0))] {
                        for (roles, floor) in [(Self.words, floors.0), (Self.inks, floors.1)] {
                            for role in roles {
                                let ratio = BubbleTone.contrast(rgb(value(role, look, dark: dark)), under)
                                XCTAssertGreaterThanOrEqual(ratio, floor, "\(role) on \(ground)\(name), \(look), dark \(dark)")
                            }
                        }
                    }
                    for line in [AeroricRole.separator2, .separator3, .separator4] {
                        let drawn = rgb(value(line, look, dark: dark), over: bare)
                        XCTAssertGreaterThanOrEqual(BubbleTone.contrast(drawn, bare), 3, "\(line) on \(ground), \(look), dark \(dark)")
                    }
                    // A status chip: the ink on a 16 % tint of itself.
                    for role in Self.inks {
                        let ink = rgb(value(role, look, dark: dark))
                        let chip = rgb(.rgba(ink, 0.16), over: bare)
                        XCTAssertGreaterThanOrEqual(BubbleTone.contrast(ink, chip), 4.5, "\(role) chip on \(ground), \(look), dark \(dark)")
                    }
                }
                XCTAssertGreaterThanOrEqual(BubbleTone.contrast(rgb(value(.onAccent, look, dark: dark)),
                                                                rgb(value(.accent, look, dark: dark))), 4.5)
                for hue in [AeroricRole.hueSky, .hueIris] {
                    XCTAssertGreaterThanOrEqual(BubbleTone.contrast(rgb(value(.onAccent, look, dark: dark)),
                                                                    rgb(value(hue, look, dark: dark))), 4.5, "white on 讨论")
                }
            }
        }
    }

    /// 纯灰 is as clear as the default look on every surface (its light chip
    /// grey is a shade darker, which costs the shared inks less than 1 %), and
    /// its own words reach 4.5:1 on the page itself.
    func testGreyIsNeverHarderToReadThanTheDefault() {
        let grey = PaletteLook(light: .grey, dark: .grey)
        for dark in [false, true] {
            func ratio(_ role: AeroricRole, _ ground: AeroricRole, _ look: PaletteLook) -> Double {
                BubbleTone.contrast(rgb(value(role, look, dark: dark)), rgb(value(ground, look, dark: dark)))
            }
            XCTAssertGreaterThanOrEqual(ratio(.text, .canvas, grey), 10)
            XCTAssertGreaterThanOrEqual(ratio(.textSecondary, .canvas, grey), 6)
            XCTAssertGreaterThanOrEqual(ratio(.textTertiary, .canvas, grey), 4.5)
            XCTAssertGreaterThanOrEqual(ratio(.onAccent, .accent, grey), 4.5)
            XCTAssertGreaterThanOrEqual(ratio(.onPrimary, .primary, grey), 4.5)
            let grounds: [AeroricRole] = [.canvas, .sidebar, .layer1, .layer2]
            for role in Self.inks + [.textSecondary, .textTertiary] {
                let worst = grounds.map { ratio(role, $0, grey) }.min()!
                let today = grounds.map { ratio(role, $0, .init()) }.min()!
                // Its accent is its own, held to the floor for text instead.
                XCTAssertGreaterThanOrEqual(worst, role == .accent ? 4.5 : today * 0.99, "\(role), dark \(dark)")
            }
        }
    }

    /// The app's choice can only add to the system's 增强对比度.
    func testTheAppNeverWeakensTheSystemSetting() {
        for role in AeroricRole.allCases {
            for dark in [false, true] {
                let strong = value(role, PaletteLook(contrast: .high), dark: dark, system: true)
                XCTAssertEqual(value(role, dark: dark, system: true), strong, "\(role)")
                XCTAssertEqual(value(role, PaletteLook(contrast: .high), dark: dark), strong, "\(role)")
            }
        }
        XCTAssertTrue(ColorSchemeContrast.increased.isHigh)
        XCTAssertFalse(ColorSchemeContrast.standard.isHigh)
        AeroricPalette.shared.use(PaletteLook(contrast: .high))
        XCTAssertTrue(ColorSchemeContrast.standard.isHigh)
        XCTAssertTrue(ColorSchemeContrast.increased.isHigh)
    }

    func testAMessageStaysReadableOnEveryPresetBubble() {
        for look in looks(.standard) + looks(.high) {
            for tone in BubbleTone.allCases {
                for dark in [false, true] {
                    XCTAssertTrue(BubbleTone.readable(tone.preset(dark: dark), dark: dark, look: look, systemContrast: false),
                                  "\(tone), \(look), dark \(dark)")
                }
            }
        }
    }

    /// The motto's colours belong to it: no look changes them.
    func testTheMottoKeepsItsColours() throws {
        let pinned: [([Int], [Int])] = [([0x3D, 0x73, 0xE6, 255], [0x5B, 0x8D, 0xEF, 255]),
                                        ([0x3F, 0xA8, 0x66, 255], [0x6C, 0xC4, 0x8A, 255]),
                                        ([0xF0, 0x8A, 0x2E, 255], [0xF5, 0xA6, 0x5B, 255])]
        XCTAssertEqual(PropelMotto.text, "Propel ideas forward.")
        for look in [PaletteLook(), PaletteLook(contrast: .high, light: .grey, dark: .grey)] {
            AeroricPalette.shared.use(look)
            XCTAssertEqual(PropelMotto.colors.count, pinned.count)
            for (color, pair) in zip(PropelMotto.colors, pinned) {
                XCTAssertEqual(try drawn(color, .aqua), pair.0)
                XCTAssertEqual(try drawn(color, .darkAqua), pair.1)
            }
        }
    }

    // MARK: The choice

    func testTheChoiceIsStoredAndTakenUp() throws {
        let name = "palette-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let palette = AeroricPalette(defaults: defaults)
        XCTAssertEqual(palette.look, PaletteLook())
        defaults.set("high", forKey: AeroricPalette.contrastKey)
        defaults.set("grey", forKey: AeroricPalette.darkKey)
        defaults.set("sepia", forKey: AeroricPalette.lightKey)
        XCTAssertEqual(palette.look, PaletteLook(), "not before it is asked to")
        palette.reload()
        XCTAssertEqual(palette.look, PaletteLook(contrast: .high, light: .standard, dark: .grey),
                       "an unknown preset is the default one")
        XCTAssertEqual(AeroricPalette(defaults: defaults).look, palette.look, "and at the next launch")
    }

    /// Equal while the look stays (or every view would redraw each time),
    /// different and announced when it changes.
    func testAColourIsSteadyUntilTheLookChanges() {
        let before = AeroricColor.text
        XCTAssertEqual(before, AeroricColor.text)
        final class Flag: @unchecked Sendable { var told = false }
        let flag = Flag()
        withObservationTracking { _ = AeroricColor.text } onChange: { flag.told = true }
        AeroricPalette.shared.use(PaletteLook())
        XCTAssertFalse(flag.told, "the same look again is no change")
        AeroricPalette.shared.use(PaletteLook(contrast: .high))
        XCTAssertTrue(flag.told)
        XCTAssertNotEqual(before, AeroricColor.text)
    }

    func testSettingsSearchFindsTheNewRows() {
        let all = SettingsPane.allCases
        XCTAssertEqual(SettingsIndex.search("对比度", in: all).map(\.anchor), ["对比度"])
        XCTAssertEqual(SettingsIndex.search("纯灰", in: all).map(\.anchor), ["浅色配色", "深色配色"])
        XCTAssertEqual(SettingsIndex.search("看不清", in: all).map(\.pane), [.appearance])
    }
}

/// The parts drawn by AppKit follow a change of look while they are shown.
@MainActor
final class PaletteLiveSwitchTests: XCTestCase {
    private var window: NSWindow!

    override func tearDown() async throws {
        AeroricPalette.shared.use(PaletteLook())
        window?.close()
        window = nil
    }

    private func spin(_ seconds: Double = 0.1) { RunLoop.main.run(until: Date().addingTimeInterval(seconds)) }

    private func show(_ root: some View) {
        window = NSWindow(contentRect: NSRect(x: -4000, y: -4000, width: 500, height: 300), styleMask: [.titled],
                          backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .aqua)
        window.contentView = NSHostingView(rootView: root)
        spin(0.2)
    }

    private static func views(in view: NSView) -> [NSView] { [view] + view.subviews.flatMap(views) }

    private func textView() throws -> NSTextView {
        try XCTUnwrap(Self.views(in: window.contentView!).lazy.compactMap { $0 as? NSTextView }.first)
    }

    private func hex(_ color: Any?) throws -> UInt32 {
        let color = try XCTUnwrap(color as? NSColor)
        var out: UInt32?
        window.effectiveAppearance.performAsCurrentDrawingAppearance { out = BubbleTone.hex(of: Color(nsColor: color)) }
        return try XCTUnwrap(out)
    }

    private struct MessagePage: View {
        var body: some View { SelectableMarkdown(text: "看 [说明](https://example.com) 和 `tdd`", size: 15) }
    }

    func testAMessageOnScreenIsBuiltAgain() throws {
        show(MessagePage())
        let view = try textView()
        let storage = try XCTUnwrap(view.textStorage)
        XCTAssertEqual(try hex(storage.attribute(.foregroundColor, at: 0, effectiveRange: nil)), 0x0F1115)
        XCTAssertEqual(try hex(view.linkTextAttributes?[.foregroundColor]), 0x4176E6)
        AeroricPalette.shared.use(PaletteLook(contrast: .high))
        spin()
        XCTAssertEqual(try hex(storage.attribute(.foregroundColor, at: 0, effectiveRange: nil)), 0x000000)
        XCTAssertEqual(try hex(storage.attribute(.foregroundColor, at: storage.length - 1, effectiveRange: nil)), 0x3643B8)
        XCTAssertEqual(try hex(view.linkTextAttributes?[.foregroundColor]), 0x204DAE)
        AeroricPalette.shared.use(PaletteLook(light: .grey))
        spin()
        XCTAssertEqual(try hex(storage.attribute(.foregroundColor, at: 0, effectiveRange: nil)), 0x3B3B3B)
    }

    private final class Draft: ObservableObject { @Published var text = "" }
    private struct ComposerPage: View {
        @ObservedObject var draft: Draft
        var body: some View {
            SteadyTextEditor(text: $draft.text, builtins: ["$tdd"]).frame(width: 300, height: 100)
        }
    }

    /// A restyle ends a composition, so it waits for the word to be picked.
    func testTheComposerIsNotRestyledWhileComposing() throws {
        let draft = Draft()
        show(ComposerPage(draft: draft))
        let view = try textView()
        window.makeFirstResponder(view)
        let here = NSRange(location: NSNotFound, length: 0)
        view.insertText("用 $tdd ", replacementRange: here)
        view.setMarkedText("ni", selectedRange: NSRange(location: 2, length: 0), replacementRange: here)
        AeroricPalette.shared.use(PaletteLook(contrast: .high))
        spin()
        XCTAssertTrue(view.hasMarkedText())
        XCTAssertEqual(view.string, "用 $tdd ni")
        XCTAssertEqual(try hex(view.textColor), 0x0F1115, "still the old look")
        view.insertText("你", replacementRange: here)
        spin()
        XCTAssertEqual(draft.text, "用 $tdd 你")
        XCTAssertEqual(try hex(view.textColor), 0x000000)
        XCTAssertEqual(try hex(view.textStorage?.attribute(.foregroundColor, at: 7, effectiveRange: nil)), 0x000000)
        let ink = view.layoutManager?.temporaryAttribute(.foregroundColor, atCharacterIndex: 3, effectiveRange: nil)
        XCTAssertEqual(try hex(ink), 0x5A3BC0, "the built-in word too")
    }

    private struct RealComposerPage: View {
        @ObservedObject var draft: Draft
        let settings: UserDefaults
        var body: some View {
            ComposerCard(text: $draft.text, placeholder: "写点什么", sendState: .ready, identifierPrefix: "t",
                         onSend: {}, footer: { EmptyView() })
                .frame(width: 400)
                .defaultAppStorage(settings)
        }
    }

    /// The box as a session shows it, inside its glass card. High contrast and
    /// 材质 change how the card is drawn, not the box in it: made again, it
    /// would lose the word being composed and the focus.
    func testTheComposerCardKeepsItsBoxWhenItsSurfaceChanges() throws {
        let name = "surface-\(UUID().uuidString)"
        let settings = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { settings.removePersistentDomain(forName: name) }
        let draft = Draft()
        show(RealComposerPage(draft: draft, settings: settings))
        let view = try textView()
        window.makeFirstResponder(view)
        let here = NSRange(location: NSNotFound, length: 0)
        view.insertText("你", replacementRange: here)
        view.setMarkedText("hao", selectedRange: NSRange(location: 3, length: 0), replacementRange: here)
        let steps: [(String, () -> Void)] = [
            ("高对比度", { AeroricPalette.shared.use(PaletteLook(contrast: .high)) }),
            ("默认", { AeroricPalette.shared.use(PaletteLook()) }),
            ("经典", { settings.set(SurfacePreference.classic.rawValue, forKey: "settings.surfacePreference") }),
            ("玻璃", { settings.set(SurfacePreference.glass.rawValue, forKey: "settings.surfacePreference") }),
        ]
        for (step, change) in steps {
            change()
            spin(0.3)
            XCTAssertTrue(try textView() === view, "\(step): the same box")
            XCTAssertTrue(view.hasMarkedText(), "\(step): still composing")
            XCTAssertEqual(view.string, "你hao", step)
            XCTAssertTrue(window.firstResponder === view, "\(step): still focused")
        }
        view.insertText("好", replacementRange: here)
        SteadyTextEditor.finishComposing(in: window)
        window.makeFirstResponder(nil)
        spin()
        XCTAssertEqual(draft.text, "你好")
    }

    func testTheComposerFollowsAtOnceOtherwise() throws {
        show(ComposerPage(draft: Draft()))
        let view = try textView()
        XCTAssertEqual(try hex(view.textColor), 0x0F1115)
        AeroricPalette.shared.use(PaletteLook(light: .grey))
        spin()
        XCTAssertEqual(try hex(view.textColor), 0x3B3B3B)
    }

    private struct TerminalPage: View {
        let coordinator: TerminalCoordinator
        var body: some View { NativeTerminalView(coordinator: coordinator).frame(width: 300, height: 100) }
    }

    /// White words on the terminal's black in high contrast; its own grey
    /// otherwise; and a colour the program chose is left alone.
    func testTheTerminalChangesOnlyOnARealSwitch() throws {
        let coordinator = TerminalCoordinator(taskID: "t", generation: 1, store: TerminalStore())
        let terminal = coordinator.renderer.getTerminal()
        let plain = terminal.foregroundColor
        show(TerminalPage(coordinator: coordinator))
        XCTAssertEqual(terminal.foregroundColor, plain, "the default look sets nothing")
        AeroricPalette.shared.use(PaletteLook(contrast: .high))
        spin()
        XCTAssertEqual([terminal.foregroundColor.red, terminal.foregroundColor.green, terminal.foregroundColor.blue],
                       [65535, 65535, 65535])
        // OSC 10: the program picks its own colour; a new page around the
        // same terminal does not take it back.
        terminal.feed(text: "\u{1B}]10;#336699\u{07}")
        let chosen = terminal.foregroundColor
        XCTAssertNotEqual(chosen.red, 65535)
        window.contentView = NSHostingView(rootView: TerminalPage(coordinator: coordinator))
        spin()
        XCTAssertEqual(terminal.foregroundColor, chosen)
        AeroricPalette.shared.use(PaletteLook())
        spin()
        XCTAssertEqual(terminal.foregroundColor, chosen)
    }

    func testTheTerminalGetsItsOwnGreyBack() {
        let coordinator = TerminalCoordinator(taskID: "t", generation: 1, store: TerminalStore())
        let plain = coordinator.renderer.getTerminal().foregroundColor
        coordinator.applyContrast(high: true)
        XCTAssertNotEqual(coordinator.renderer.getTerminal().foregroundColor, plain)
        coordinator.applyContrast(high: false)
        XCTAssertEqual(coordinator.renderer.getTerminal().foregroundColor, plain)
    }
}
