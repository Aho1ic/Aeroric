import SwiftUI

/// Send button state. `.running` turns it into Stop (ends the task: D3).
public enum ComposerSendState: Equatable, Sendable {
    case ready
    case blocked(String)
    case running
    /// E11: stop was asked; the agent has not stopped yet.
    case stopping
}

/// Shared input card for the new-session home and the session page:
/// auto-growing editor (up to 12 lines), attachment references, a footer of
/// caller-supplied capsules and the send / stop button. ⌘↩ sends.
public struct ComposerCard<Footer: View>: View {
    @Binding var text: String
    @Binding var attachments: [String]
    let placeholder: String
    let minLines: Int
    let isEditable: Bool
    let acceptsAttachments: Bool
    let sendState: ComposerSendState
    let identifierPrefix: String
    let focusRequest: Int
    let onSend: () -> Void
    let onStop: () -> Void
    /// R1-2b: during a turn, "这轮结束后再发" beside send (⌥↩); nil hides it.
    let onSendAfterTurn: (() -> Void)?
    /// R1-3a: how a steer differs for this family ("Claude 会作为下一轮发出").
    let steerNote: String?
    /// Words that call Aeroric's built-in features, shown in one colour.
    let builtins: Set<String>
    let footer: () -> Footer
    @State private var focused = false
    /// Whether the box shows nothing, letters being composed included.
    @State private var blank: Bool?
    /// The lines the box's text takes (`SteadyTextEditor.onLines`).
    @State private var lines: Int?
    @Environment(\.colorSchemeContrast) private var contrast
    /// 1123: what was typed and not handed to `text` yet. Typing with an
    /// input method lagged on the new-session page: every keystroke (each
    /// composing step too) went through the window's whole state and saved
    /// every draft. The editor edits this copy; `text` gets it once typing
    /// pauses, and before anything reads it to send.
    ///
    /// 2026-12-09: 150 ms was too short. A word picked, the hand-over redrew
    /// the window (every session in the sidebar, or the whole transcript)
    /// while the next word was being typed, and its candidates showed about
    /// a second late. Now it waits for a pause, leaving the box, or a change
    /// the page shows at once (`handsOverNow`); and what it redraws is the
    /// composer's own page (`NewSessionDraftStore`, `ComposerScope`).
    @State private var typed: String?
    @State private var push: Task<Void, Never>?
    /// The last value handed over, so its own echo is not taken for an
    /// outside change.
    @State private var pushed: String?
    /// With the draft out of the window's state (2026-12-09) a hand-over
    /// redraws only the page around the box; a short pause is enough.
    static var pushDelay: Duration { .milliseconds(600) }

    /// What the page around the box reads at once: empty or not (the send
    /// button, stop), and a `/` command, `@` task or `#` role being typed
    /// (their suggestion lists).
    static func handsOverNow(from old: String, to new: String) -> Bool {
        func blank(_ text: String) -> Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        func suggests(_ text: String) -> Bool {
            if text.hasPrefix("/") { return true }
            guard let end = text.last, !end.isWhitespace,
                  let word = text.split(whereSeparator: { $0.isWhitespace }).last else { return false }
            return word.hasPrefix("@") || word.hasPrefix("#")
        }
        return blank(old) != blank(new) || suggests(old) || suggests(new)
    }

    private var shown: String { typed ?? text }

    private var editing: Binding<String> {
        Binding(get: { typed ?? text }, set: { value in
            typed = value
            push?.cancel()
            if Self.handsOverNow(from: text, to: value) {
                flush()
                return
            }
            push = Task { @MainActor in
                try? await Task.sleep(for: Self.pushDelay)
                guard !Task.isCancelled else { return }
                flush()
            }
        })
    }

    /// Hand what was typed to `text` now.
    private func flush() {
        push?.cancel()
        push = nil
        guard let value = typed else { return }
        typed = nil
        if text != value {
            pushed = value
            text = value
        }
    }

    private func send() {
        SteadyTextEditor.finishComposing()
        flush()
        onSend()
    }

    private func sendAfterTurn(_ action: @escaping () -> Void) -> () -> Void {
        { SteadyTextEditor.finishComposing(); flush(); action() }
    }

    public static var maxLines: Int { 12 }

    public init(text: Binding<String>, attachments: Binding<[String]> = .constant([]), placeholder: String,
                minLines: Int = 1, isEditable: Bool = true, acceptsAttachments: Bool = false,
                sendState: ComposerSendState, identifierPrefix: String, focusRequest: Int = 0,
                onSend: @escaping () -> Void, onStop: @escaping () -> Void = {},
                onSendAfterTurn: (() -> Void)? = nil, steerNote: String? = nil, builtins: Set<String> = [],
                @ViewBuilder footer: @escaping () -> Footer) {
        _text = text
        _attachments = attachments
        self.placeholder = placeholder
        self.minLines = minLines
        self.isEditable = isEditable
        self.acceptsAttachments = acceptsAttachments
        self.sendState = sendState
        self.identifierPrefix = identifierPrefix
        self.focusRequest = focusRequest
        self.onSend = onSend
        self.onStop = onStop
        self.onSendAfterTurn = onSendAfterTurn
        self.steerNote = steerNote
        self.builtins = builtins
        self.footer = footer
    }

    private var font: Font { .system(size: 14) }

    public var body: some View {
        let shape = AeroricRadius.shape(AeroricRadius.xl)
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            editor
            if !attachments.isEmpty { attachmentChips }
            HStack(alignment: .center, spacing: AeroricSpace.xs) {
                footer()
                Spacer(minLength: AeroricSpace.s)
                sendButton
            }
        }
        .padding(.horizontal, AeroricSpace.l)
        .padding(.top, AeroricSpace.l)
        // 2026-10-27: the Agent / 模型 / 权限 row sits close to the bottom edge.
        .padding(.bottom, AeroricSpace.xs)
        .glassSurface(.floatingCard, in: shape)
        .overlay {
            shape.strokeBorder(focused ? AeroricColor.accent.opacity(0.55) : .clear,
                               lineWidth: contrast == .increased ? 1.5 : 1)
                .allowsHitTesting(false)
        }
        .aeroricElevation(.floating, in: shape)
        .dropDestination(for: URL.self) { urls, _ in
            guard acceptsAttachments, isEditable else { return false }
            return SessionAttachmentReferences.append(urls, to: &attachments)
        }
        // Set from outside (sent and cleared, a command picked): that wins.
        .onChange(of: text) { _, new in
            guard typed != nil, new != pushed else { return }
            push?.cancel()
            push = nil
            typed = nil
        }
        .onDisappear(perform: flush)
    }

    /// The hidden Text sizes the card (wrapping, 12-line cap); the editor
    /// overlays it and scrolls once the text is longer than that.
    private var editor: some View {
        let empty = blank ?? shown.isEmpty
        let counted = lines ?? shown.split(separator: "\n", omittingEmptySubsequences: false).count
        let rows = min(max(counted, minLines, 1), Self.maxLines)
        // Blank lines in the box's font: as tall as the text would be.
        return Text(String(repeating: "\n", count: rows - 1) + " ")
            .font(font)
            .lineLimit(Self.maxLines)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 5)
            .opacity(0)
            .accessibilityHidden(true)
            .overlay(alignment: .topLeading) {
                ZStack(alignment: .topLeading) {
                    if empty {
                        Text(placeholder)
                            .font(font)
                            .foregroundStyle(AeroricColor.textTertiary)
                            .padding(.horizontal, 5)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    }
                    // 2026-12-08: not `TextEditor`, which wiped what an
                    // input method was composing (see `SteadyTextEditor`).
                    SteadyTextEditor(
                        text: editing, fontSize: 14, isEditable: isEditable, focusRequest: focusRequest,
                        label: placeholder, identifier: "\(identifierPrefix).prompt",
                        onDisplay: { shown in
                            if blank != shown.isEmpty { blank = shown.isEmpty }
                        },
                        onLines: { if lines != $0 { lines = $0 } },
                        onFocus: { inside in
                            focused = inside
                            if !inside { flush() }
                        },
                        // CU 2026-11-03: the text view took ⌥↩ as a line break
                        // before the menu's shortcut saw it.
                        onOptionReturn: {
                            guard let onSendAfterTurn, canSend else { return false }
                            sendAfterTurn(onSendAfterTurn)()
                            return true
                        },
                        builtins: builtins)
                }
            }
    }

    private var attachmentChips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: AeroricSpace.s) {
                ForEach(attachments, id: \.self) { path in
                    HStack(spacing: AeroricSpace.xs) {
                        Image(systemName: "doc")
                        Text(URL(fileURLWithPath: path).lastPathComponent).lineLimit(1)
                        Button {
                            attachments.removeAll { $0 == path }
                        } label: {
                            Image(systemName: "xmark").font(.system(size: 9, weight: .semibold))
                        }
                        .buttonStyle(.plain)
                        .disabled(!isEditable)
                        .accessibilityLabel("移除资料引用")
                        .accessibilityIdentifier("\(identifierPrefix).remove-reference.\(path)")
                    }
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .padding(.horizontal, AeroricSpace.m)
                    .frame(height: 24)
                    .background(AeroricColor.layer2, in: Capsule(style: .continuous))
                }
            }
        }
        .scrollIndicators(.hidden)
    }

    @ViewBuilder private var sendButton: some View {
        switch sendState {
        case .running:
            Button(action: onStop) {
                Image(systemName: "stop.fill")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(AeroricColor.onPrimary)
                    .frame(width: 30, height: 30)
                    .background(AeroricColor.primary, in: Circle())
            }
            .buttonStyle(.plain)
            .help("停止任务（结束当前运行）")
            .accessibilityLabel("停止任务")
            .accessibilityIdentifier("\(identifierPrefix).stop")
        case .stopping:
            ProgressView()
                .controlSize(.small)
                .frame(width: 30, height: 30)
                .help("正在停止：等 Agent 停下这一轮")
                .accessibilityLabel("正在停止")
                .accessibilityIdentifier("\(identifierPrefix).stopping")
        case .ready, .blocked:
            let ready = sendState == .ready && isEditable
                && !shown.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            Button(action: send) {
                PaperPlane()
                    .stroke(ready ? AeroricColor.onPrimary : AeroricColor.textTertiary,
                            style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
                    .frame(width: 14, height: 14)
                    .offset(x: -0.5, y: 0.5)
                    .frame(width: 30, height: 30)
                    .background(ready ? AeroricColor.primary : AeroricColor.layer3, in: Circle())
            }
            .buttonStyle(.plain)
            .keyboardShortcut(.return, modifiers: .command)
            .disabled(!ready)
            .help(blockedReason ?? "发送 ⌘↩")
            .accessibilityLabel("发送")
            .accessibilityIdentifier("\(identifierPrefix).submit")
            if ready, let onSendAfterTurn { sendMode(sendAfterTurn(onSendAfterTurn)) }
        }
    }

    /// R1-2b: steer now (the send button) or wait for this turn to end.
    private func sendMode(_ afterTurn: @escaping () -> Void) -> some View {
        Menu {
            Button(steerNote.map { "立即插话（\($0)）  ⌘↩" } ?? "立即插话  ⌘↩", action: send)
            Button("这轮结束后再发  ⌥↩", action: afterTurn)
        } label: {
            Image(systemName: "chevron.down")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(AeroricColor.textSecondary)
                .frame(width: 18, height: 30)
                .contentShape(Rectangle())
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("立即插话，或等这轮结束后再发（⌥↩）")
        .accessibilityLabel("发送方式")
        .accessibilityIdentifier("\(identifierPrefix).send-mode")
        .background {
            Button("", action: afterTurn)
                .keyboardShortcut(.return, modifiers: .option)
                .opacity(0)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }

    private var canSend: Bool {
        sendState == .ready && isEditable && !shown.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var blockedReason: String? {
        if case let .blocked(reason) = sendState { return reason }
        return nil
    }
}

/// The send glyph (2026-10-28, user's reference): an outlined paper plane
/// pointing up-right with a notch at its tail, drawn on a 24-unit grid
/// (3,11 → 22,2 → 13,21 → 11,13 → back).
struct PaperPlane: Shape {
    func path(in rect: CGRect) -> Path {
        let unit = min(rect.width, rect.height) / 24
        let point = { (x: CGFloat, y: CGFloat) in CGPoint(x: rect.minX + x * unit, y: rect.minY + y * unit) }
        var path = Path()
        path.move(to: point(3, 11))
        path.addLine(to: point(22, 2))
        path.addLine(to: point(13, 21))
        path.addLine(to: point(11, 13))
        path.closeSubpath()
        return path
    }
}

