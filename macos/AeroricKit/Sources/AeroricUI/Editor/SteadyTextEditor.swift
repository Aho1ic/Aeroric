import AppKit
import SwiftUI

/// A plain multi-line text box that never disturbs an input method.
///
/// 2026-12-08: SwiftUI's `TextEditor` writes its binding back into the text
/// view whenever the page redraws. The pinyin being composed is in the view
/// but not in the binding, so that write wiped it and the candidate window
/// vanished: every time a second word was started within 150 ms of picking
/// the first one (the composer's hand-over delay), and whenever a streaming
/// session redrew the page. Here the view owns the text: the binding only
/// hears about finished words, and nothing is written into the view while
/// something is being composed.
public struct SteadyTextEditor: NSViewRepresentable {
    @Binding var text: String
    var fontSize: CGFloat
    var monospaced: Bool
    var isEditable: Bool
    /// Bumping this focuses the box.
    var focusRequest: Int
    var label: String
    var identifier: String
    /// Everything on screen, the composed letters included (sizing, placeholder).
    var onDisplay: (String) -> Void
    /// How many lines the text takes in the box, composed letters and soft
    /// wraps included; said only when it changes.
    var onLines: (Int) -> Void
    var onFocus: (Bool) -> Void
    /// ⌥↩; false lets it type a line break.
    var onOptionReturn: () -> Bool
    /// Esc; false leaves it to the text view.
    var onEscape: () -> Bool
    /// 2026-12-09: words that call Aeroric's own features (`$brainstorming`,
    /// `/aeroric:tdd`…), shown in one colour. Display only: the text is
    /// unchanged.
    var builtins: Set<String>
    /// Read as this view is made, so the page around it makes it again when
    /// the look changes.
    let look = AeroricPalette.shared.look
    @Environment(\.isEnabled) private var isEnabled

    public init(text: Binding<String>, fontSize: CGFloat = 13, monospaced: Bool = false, isEditable: Bool = true,
                focusRequest: Int = 0, label: String = "", identifier: String = "",
                onDisplay: @escaping (String) -> Void = { _ in }, onLines: @escaping (Int) -> Void = { _ in },
                onFocus: @escaping (Bool) -> Void = { _ in },
                onOptionReturn: @escaping () -> Bool = { false }, onEscape: @escaping () -> Bool = { false },
                builtins: Set<String> = []) {
        _text = text
        self.fontSize = fontSize
        self.monospaced = monospaced
        self.isEditable = isEditable
        self.focusRequest = focusRequest
        self.label = label
        self.identifier = identifier
        self.onDisplay = onDisplay
        self.onLines = onLines
        self.onFocus = onFocus
        self.onOptionReturn = onOptionReturn
        self.onEscape = onEscape
        self.builtins = builtins
    }

    /// Keep what is being composed as typed, before the text is read to send
    /// or save. The binding has the letters when this returns.
    @MainActor public static func finishComposing(in window: NSWindow? = NSApp?.keyWindow) {
        guard let view = window?.firstResponder as? SteadyTextView, view.hasMarkedText() else { return }
        view.inputContext?.discardMarkedText()
        view.unmarkText()
    }

    public func makeCoordinator() -> Coordinator { Coordinator(self) }

    public func makeNSView(context: Context) -> NSScrollView {
        let view = SteadyTextView(frame: .zero)
        // Line counting reads the layout manager, which moves a TextKit 2
        // view to TextKit 1; done here, never in the middle of composing.
        _ = view.layoutManager
        view.isRichText = false
        view.importsGraphics = false
        view.allowsUndo = true
        view.drawsBackground = false
        view.isVerticallyResizable = true
        view.isHorizontallyResizable = false
        view.autoresizingMask = [.width]
        view.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude)
        view.textContainerInset = .zero
        view.textContainer?.lineFragmentPadding = 5
        view.textContainer?.widthTracksTextView = true
        // The app-wide choice (`PlainTyping`) covers text views made in code too.
        view.isAutomaticQuoteSubstitutionEnabled = UserDefaults.standard.bool(forKey: "NSAutomaticQuoteSubstitutionEnabled")
        view.isAutomaticDashSubstitutionEnabled = UserDefaults.standard.bool(forKey: "NSAutomaticDashSubstitutionEnabled")
        view.delegate = context.coordinator
        view.string = text
        view.onDisplay = { [weak coordinator = context.coordinator] in coordinator?.displayed($0) }
        view.onFocus = { [weak coordinator = context.coordinator] in coordinator?.parent.onFocus($0) }
        view.onLines = { [weak coordinator = context.coordinator] in coordinator?.parent.onLines($0) }
        let scroll = NSScrollView(frame: .zero)
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = false
        scroll.hasHorizontalScroller = false
        scroll.documentView = view
        context.coordinator.view = view
        context.coordinator.synced = text
        context.coordinator.focusRequest = focusRequest
        apply(to: view)
        return scroll
    }

    public func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let view = scroll.documentView as? SteadyTextView else { return }
        context.coordinator.parent = self
        apply(to: view)
        context.coordinator.take(text)
        if context.coordinator.focusRequest != focusRequest {
            context.coordinator.focusRequest = focusRequest
            // After this update: the window may not hold the view yet.
            DispatchQueue.main.async { [weak view] in
                guard let view else { return }
                view.window?.makeFirstResponder(view)
            }
        }
    }

    private func apply(to view: SteadyTextView) {
        let font = monospaced ? NSFont.monospacedSystemFont(ofSize: fontSize, weight: .regular)
            : NSFont.systemFont(ofSize: fontSize)
        // Restyling the text while composing also ends the composition.
        if !view.hasMarkedText() {
            if view.font != font { view.font = font }
            let editable = isEditable && isEnabled
            if view.isEditable != editable { view.isEditable = editable }
        }
        view.look = look
        view.showLook()
        if view.builtins != builtins {
            view.builtins = builtins
            view.paintBuiltins()
        }
        if view.accessibilityLabel() != label { view.setAccessibilityLabel(label) }
        if view.accessibilityIdentifier() != identifier { view.setAccessibilityIdentifier(identifier) }
    }

    @MainActor
    public final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: SteadyTextEditor
        weak var view: SteadyTextView?
        /// The text the binding and the view last agreed on: the same value
        /// coming back is an echo, not a change from outside.
        var synced = ""
        var focusRequest = 0

        init(_ parent: SteadyTextEditor) { self.parent = parent }

        /// The binding's value on a redraw.
        func take(_ text: String) {
            guard let view, text != synced, !view.hasMarkedText() else { return }
            synced = text
            guard view.string != text else { return }
            view.string = text
            view.undoManager?.removeAllActions(withTarget: view)
            view.setSelectedRange(NSRange(location: (text as NSString).length, length: 0))
            view.scrollRangeToVisible(view.selectedRange())
            view.reportLines()
            view.paintBuiltins()
            let shown = text
            DispatchQueue.main.async { [weak self] in self?.parent.onDisplay(shown) }
        }

        /// The view's text changed, by typing, pasting or composing.
        func displayed(_ shown: String) {
            parent.onDisplay(shown)
            guard let view, !view.hasMarkedText() else { return }
            guard shown != synced else { return }
            synced = shown
            parent.text = shown
        }

        public func textView(_ textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            if selector == #selector(NSResponder.cancelOperation(_:)) { return parent.onEscape() }
            return selector == #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)) && parent.onOptionReturn()
        }
    }
}

/// Reports every change, the input method's steps included: `textDidChange`
/// alone does not cover those.
/// 2026-12-09: when someone last typed in a composer. A running session
/// refreshes its page less often meanwhile, so typing never waits behind it.
@MainActor public enum TypingClock {
    static var last = Date.distantPast
    public static var isTyping: Bool { Date().timeIntervalSince(last) < 1.2 }
    static func tick() { last = Date() }
}

final class SteadyTextView: NSTextView {
    var onDisplay: (String) -> Void = { _ in }
    var onFocus: (Bool) -> Void = { _ in }
    var onLines: (Int) -> Void = { _ in }
    private var reportedLines = 0
    private var countPending = false

    override func keyDown(with event: NSEvent) {
        TypingClock.tick()
        super.keyDown(with: event)
    }

    override func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        TypingClock.tick()
        super.setMarkedText(string, selectedRange: selectedRange, replacementRange: replacementRange)
        onDisplay(self.string)
        reportLines()
    }

    override func unmarkText() {
        super.unmarkText()
        onDisplay(string)
        reportLines()
        showLook()
        paintBuiltins()
    }

    override func didChangeText() {
        super.didChangeText()
        onDisplay(string)
        reportLines()
        showLook()
        paintBuiltins()
    }

    /// The look the text should have, and the one it was last given.
    var look: PaletteLook?
    private var shownLook: PaletteLook?

    /// Colours the text for `look`, once. Never while composing, which a
    /// restyle would end: then the end of the composition does it.
    func showLook() {
        guard let look, look != shownLook, !hasMarkedText() else { return }
        shownLook = look
        textColor = NSColor(AeroricColor.text)
        paintBuiltins()
    }

    var builtins: Set<String> = []
    static var builtinInk: NSColor { NSColor(AeroricPalette.shared.color(.builtinInk)) }

    /// Where the built-in words are: `$` or `/` followed by a skill name's
    /// characters (letters, digits, `-`, `_`, `:`), not glued to a word
    /// before it, and the whole of it one of `builtins`. Chinese text puts
    /// no space after `，`, so a word ends where those characters end.
    static func builtinRanges(in text: String, builtins: Set<String>) -> [NSRange] {
        guard !builtins.isEmpty else { return [] }
        let string = text as NSString
        let count = string.length
        func nameUnit(_ unit: unichar) -> Bool {
            (unit >= 0x30 && unit <= 0x39) || (unit >= 0x41 && unit <= 0x5A) || (unit >= 0x61 && unit <= 0x7A)
                || unit == 0x2D || unit == 0x5F || unit == 0x3A
        }
        var ranges: [NSRange] = []
        var i = 0
        while i < count {
            let unit = string.character(at: i)
            let opens = unit == 0x24 || unit == 0x2F
            let glued = i > 0 && { let before = string.character(at: i - 1); return nameUnit(before) || before == 0x24 || before == 0x2F }()
            guard opens, !glued else { i += 1; continue }
            var end = i + 1
            while end < count, nameUnit(string.character(at: end)) { end += 1 }
            var range = NSRange(location: i, length: end - i)
            // A name never ends in `:` (`/aeroric:` alone, or `$tdd:`).
            while range.length > 1, string.character(at: range.location + range.length - 1) == 0x3A { range.length -= 1 }
            if builtins.contains(string.substring(with: range)) { ranges.append(range) }
            i = max(end, i + 1)
        }
        return ranges
    }

    /// Colours them with temporary attributes, which leave the text and an
    /// input method's composition alone. Colour only: a background drawn
    /// this way ignores transparency and covered the words.
    func paintBuiltins() {
        guard let layoutManager, !hasMarkedText() else { return }
        let all = NSRange(location: 0, length: (string as NSString).length)
        layoutManager.removeTemporaryAttribute(.foregroundColor, forCharacterRange: all)
        for range in Self.builtinRanges(in: string, builtins: builtins) {
            layoutManager.addTemporaryAttributes([.foregroundColor: Self.builtinInk], forCharacterRange: range)
        }
    }

    override func setFrameSize(_ newSize: NSSize) {
        let width = frame.width
        super.setFrameSize(newSize)
        if newSize.width != width { reportLines() }
    }

    /// 2026-12-09: the box sizes itself from this count, so a keystroke that
    /// keeps the line count redraws nothing around it (each pinyin letter
    /// used to redraw the whole composer). Counted after this event, once.
    func reportLines() {
        guard !countPending else { return }
        countPending = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            countPending = false
            guard let lines = lineCount(), lines != reportedLines else { return }
            reportedLines = lines
            onLines(lines)
        }
    }

    func lineCount() -> Int? {
        guard let layoutManager, let textContainer, textContainer.size.width > 40 else { return nil }
        layoutManager.ensureLayout(for: textContainer)
        var count = 0
        layoutManager.enumerateLineFragments(forGlyphRange: NSRange(location: 0, length: layoutManager.numberOfGlyphs)) {
            _, _, _, _, _ in count += 1
        }
        if layoutManager.extraLineFragmentTextContainer != nil { count += 1 }
        return max(count, 1)
    }

    override func becomeFirstResponder() -> Bool {
        let taken = super.becomeFirstResponder()
        if taken { report(true) }
        return taken
    }

    override func resignFirstResponder() -> Bool {
        let given = super.resignFirstResponder()
        if given { report(false) }
        return given
    }

    private func report(_ focused: Bool) {
        DispatchQueue.main.async { [weak self] in self?.onFocus(focused) }
    }
}
