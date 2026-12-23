import AeroricClient
import AeroricProtocol
@testable import AeroricUI
import AppKit
import ObjectiveC
import SwiftUI
import XCTest

/// 2026-12-22: what an input method is composing, in the text fields that are
/// not the composer (`SteadyTextEditorTests`). Each test composes in the
/// field's real text view inside an offscreen window; `setMarkedText` stands
/// in for the input method.
@MainActor
final class InputMethodFieldTests: XCTestCase {
    private var window: NSWindow!
    private var restoreKeyWindow: (() -> Void)?
    private let here = NSRange(location: NSNotFound, length: 0)

    override func tearDown() async throws {
        restoreKeyWindow?()
        restoreKeyWindow = nil
        window?.close()
        window = nil
    }

    private func spin(_ seconds: Double = 0.1) { RunLoop.main.run(until: Date().addingTimeInterval(seconds)) }

    private func show(_ root: some View) {
        window?.close()
        window = NSWindow(contentRect: NSRect(x: -4000, y: -4000, width: 700, height: 700), styleMask: [.titled],
                          backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: root)
        spin(0.2)
    }

    private static func views(in view: NSView) -> [NSView] { [view] + view.subviews.flatMap(views) }

    private func editors(_ identifier: String?) -> [NSTextView] {
        Self.views(in: window.contentView!).compactMap { $0 as? NSTextView }
            .filter { $0.isEditable && (identifier == nil || $0.accessibilityIdentifier() == identifier) }
    }

    /// The box with this identifier, or the only multi-line one.
    private func editor(_ identifier: String? = nil) throws -> NSTextView {
        let box = try XCTUnwrap(editors(identifier).first)
        window.makeFirstResponder(box)
        return box
    }

    /// What the input method talks to in a `TextField`: the field's editor.
    private func fieldEditor() throws -> NSTextView {
        let field = try XCTUnwrap(Self.views(in: window.contentView!).lazy
            .compactMap { $0 as? NSTextField }.first { $0.isEditable })
        window.makeFirstResponder(field)
        return try XCTUnwrap(window.firstResponder as? NSTextView)
    }

    private func type(_ text: String, in view: NSTextView) {
        view.insertText(text, replacementRange: here)
    }

    private func compose(_ letters: String, in view: NSTextView) {
        view.setMarkedText(letters, selectedRange: NSRange(location: letters.count, length: 0), replacementRange: here)
    }

    /// A test process has no key window, which is where a button's
    /// `finishComposing()` looks.
    private func makeTheWindowKey() {
        let getter = class_getInstanceMethod(NSApplication.self, #selector(getter: NSApplication.keyWindow))!
        let answer: @convention(block) (AnyObject) -> NSWindow? = { [weak window] _ in window }
        let original = method_setImplementation(getter, imp_implementationWithBlock(answer))
        restoreKeyWindow = { method_setImplementation(getter, original) }
    }

    /// Presses the button holding this shortcut.
    private func press(_ key: String, _ modifiers: NSEvent.ModifierFlags = []) throws {
        let event = try XCTUnwrap(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: window.windowNumber,
            context: nil, characters: key, charactersIgnoringModifiers: key, isARepeat: false, keyCode: 0))
        XCTAssertTrue(window.performKeyEquivalent(with: event), "a button takes \(key.debugDescription)")
        spin(0.2)
    }

    // MARK: SwiftUI's own fields

    private final class Page: ObservableObject {
        @Published var text = ""
        @Published var redraws = 0
        @Published var hidden = false
    }

    private enum Kind: CaseIterable { case line, capsule, vertical, editor }
    /// `$page.text`, or a get/set pair made again by every redraw.
    private enum Binds: CaseIterable { case direct, closure }

    private struct Form: View {
        @ObservedObject var page: Page
        let kind: Kind
        let binds: Binds

        var body: some View {
            let text = page.text
            let binding = binds == .direct ? $page.text : Binding(get: { text }, set: { page.text = $0 })
            VStack {
                Text("\(page.redraws)")
                switch kind {
                case .line: TextField("写点什么", text: binding)
                case .capsule: CapsuleField(placeholder: "写点什么", text: binding)
                case .vertical: TextField("写点什么", text: binding, axis: .vertical).lineLimit(1...5)
                case .editor: TextEditor(text: binding)
                }
            }
            .frame(width: 400, height: CGFloat(200 + page.redraws))
        }
    }

    /// The next word is started in the same turn as the pick, before the
    /// redraw the pick causes.
    private func checkPickThenType(_ kind: Kind, _ binds: Binds) throws {
        let page = Page()
        show(Form(page: page, kind: kind, binds: binds))
        let view = try kind == .editor ? editor() : fieldEditor()
        compose("ni", in: view)
        spin()
        type("你", in: view)
        compose("h", in: view)
        for _ in 0..<3 { spin(0.03); page.redraws += 1 }
        spin()
        XCTAssertTrue(view.hasMarkedText(), "\(kind) \(binds): the composition survives the pick")
        XCTAssertEqual(view.string, "你h", "\(kind) \(binds)")
        compose("hao", in: view)
        type("好", in: view)
        spin()
        XCTAssertEqual(page.text, "你好", "\(kind) \(binds)")
    }

    private func checkRedraws(_ kind: Kind, _ binds: Binds) throws {
        let page = Page()
        show(Form(page: page, kind: kind, binds: binds))
        let view = try kind == .editor ? editor() : fieldEditor()
        type("你", in: view)
        spin(0.2)
        compose("hao", in: view)
        for _ in 0..<5 { page.redraws += 1; spin(0.03) }
        XCTAssertTrue(view.hasMarkedText(), "\(kind) \(binds): the composition survives redraws")
        XCTAssertEqual(view.string, "你hao", "\(kind) \(binds)")
        XCTAssertEqual(page.text, "你", "\(kind) \(binds): letters being composed are not text yet")
    }

    /// `TextField` keeps a composition, one line or several: this is why the
    /// app's fields stay SwiftUI's. If this fails on a new macOS, they need
    /// what `SteadyTextEditor` does.
    func testTextFieldsKeepACompositionWhenTheNextWordStartsAtOnce() throws {
        for kind in [Kind.line, .capsule, .vertical] {
            for binds in Binds.allCases { try checkPickThenType(kind, binds) }
        }
    }

    func testTextFieldsKeepACompositionWhileThePageRedraws() throws {
        for kind in [Kind.line, .capsule, .vertical] {
            for binds in Binds.allCases { try checkRedraws(kind, binds) }
        }
    }

    /// The same steps do catch the bug: `TextEditor` loses both. Not strict,
    /// so a macOS that mends it passes too.
    func testTheseStepsCatchTextEditor() throws {
        XCTExpectFailure("TextEditor 会清掉正在组的字", options: .nonStrict())
        try checkPickThenType(.editor, .direct)
        try checkRedraws(.editor, .closure)
    }

    // MARK: 扩展 › MCP 服务器 › 填写

    private struct ServerPage: View {
        @ObservedObject var page: Page
        var body: some View {
            VStack {
                Text("\(page.redraws)")
                ServerForm(draft: PackServerDraft(), onCancel: {}, onSave: { _ in nil })
            }
            .frame(height: CGFloat(600 + page.redraws))
        }
    }

    func testTheServerFormsBoxesKeepAComposition() throws {
        for box in ["extensions.servers.form.args", "extensions.servers.form.env"] {
            let page = Page()
            show(ServerPage(page: page))
            let view = try editor(box)
            type("你", in: view)
            compose("h", in: view)
            spin()
            XCTAssertTrue(view.hasMarkedText(), "\(box): the composition survives the pick")
            XCTAssertEqual(view.string, "你h", box)
            for _ in 0..<5 { page.redraws += 1; spin(0.03) }
            XCTAssertTrue(view.hasMarkedText(), "\(box): and redraws of the page behind it")
            XCTAssertEqual(view.string, "你h", box)
        }
    }

    // MARK: Saving while composing

    private struct Box: View {
        @ObservedObject var page: Page
        var body: some View { SteadyTextEditor(text: $page.text) }
    }

    func testFinishingACompositionHandsOverItsLetters() throws {
        let page = Page()
        show(Box(page: page))
        let view = try editor()
        type("你", in: view)
        compose("hao", in: view)
        SteadyTextEditor.finishComposing(in: nil)
        XCTAssertEqual(page.text, "你", "no window, nothing to finish")
        SteadyTextEditor.finishComposing(in: window)
        XCTAssertEqual(page.text, "你hao", "readable at once, by the button that asked")
        XCTAssertFalse(view.hasMarkedText())
        SteadyTextEditor.finishComposing(in: window)
        XCTAssertEqual(page.text, "你hao", "once")
    }

    private struct OneFile: ProjectResourceReading {
        func directory(projectID: String, path: String) async throws -> [FilesClient.FileEntry] { [] }
        func changes(projectPath: String) async throws -> [ResourceGitChange] { [] }
        func branches(projectPath: String) async throws -> [ResourceGitBranch] { [] }
        func diff(projectPath: String, path: String, staged: Bool) async throws -> String { "" }
        func text(projectID: String, path: String) async throws -> String { "第一行\n" }
    }

    /// ⌘S writes the file: what is on screen is what must land on disk.
    func testSavingAFileKeepsTheLettersBeingComposed() async throws {
        let book = ProjectResourceBook()
        let target = ResourcePreviewTarget(projectID: "p", path: "记录.md", kind: .file)
        book.select(target)
        await book.loadPreview(target, projectPath: "/fixture", reader: OneFile())
        var written: [String] = []
        show(CentralResourcePreview(book: book, target: target, projectName: "x", projectAvailable: true,
                                    onRetry: {}, onOpenFile: {}, onSave: { written.append($0) }))
        makeTheWindowKey()
        let view = try editor("preview.editor")
        view.setSelectedRange(NSRange(location: (view.string as NSString).length, length: 0))
        type("你", in: view)
        spin()
        compose("hao", in: view)
        try press("s", .command)
        XCTAssertEqual(written, ["第一行\n你hao"])
        XCTAssertEqual(book.scene("p").drafts[target], "第一行\n你hao", "the tab holds what was written")
        XCTAssertEqual(view.string, "第一行\n你hao")
    }

    /// Closing a file tab (`TaskWorkspaceView.closeTab`) finishes the word,
    /// then asks whether the tab is dirty: a first word still being composed
    /// has to count, or the tab closes without a question.
    func testAFirstWordBeingComposedCountsAsAChangeOnceFinished() async throws {
        let book = ProjectResourceBook()
        let target = ResourcePreviewTarget(projectID: "p", path: "记录.md", kind: .file)
        book.select(target)
        await book.loadPreview(target, projectPath: "/fixture", reader: OneFile())
        show(CentralResourcePreview(book: book, target: target, projectName: "x", projectAvailable: true,
                                    onRetry: {}, onOpenFile: {}, onSave: { _ in }))
        let view = try editor("preview.editor")
        view.setSelectedRange(NSRange(location: (view.string as NSString).length, length: 0))
        compose("hao", in: view)
        spin()
        XCTAssertFalse(book.isDirty(target))
        SteadyTextEditor.finishComposing(in: window)
        XCTAssertTrue(book.isDirty(target))
        XCTAssertEqual(book.scene("p").drafts[target], "第一行\nhao")
    }

    func testAnsweringAQuestionKeepsTheLettersBeingComposed() throws {
        var answers: [String?] = []
        show(LiveQuestionCard(question: LivePendingQuestion(id: "q", style: "editor", title: "怎么做？"),
                              submitting: false, onAnswer: { value, _, _ in answers.append(value) }))
        makeTheWindowKey()
        let view = try editor()
        type("你", in: view)
        spin()
        compose("hao", in: view)
        try press("\r")
        XCTAssertEqual(answers, ["你hao"])
    }

    func testSavingASkillKeepsTheLettersBeingComposed() throws {
        var saved: [String?] = []
        show(SkillEditSheet(proposal: LiveSkillProposal(id: "s", name: "learned-x", body: "步骤"),
                            onSave: { saved.append($0.body) }, onCancel: {}))
        makeTheWindowKey()
        let view = try editor("memory.skill.body")
        compose("hao", in: view)
        try press("\r")
        XCTAssertEqual(saved, ["步骤hao"])
    }

    private final class Todos: TodoService {
        var saved: [LiveTodo] = []
        func list() async throws -> [LiveTodo] { saved }
        func save(_ todo: LiveTodo) async throws -> LiveTodo { saved.append(todo); return todo }
        func delete(id: String) async throws {}
        func assign(id: String, to runner: LiveTodoRunner) async throws -> (LiveTodo, String) { (saved[0], "t") }
        func decide(id: String, decision: String) async throws -> LiveTodo { saved[0] }
        func check(id: String) async throws -> LiveTodo { saved[0] }
    }

    func testSavingATodoKeepsTheLettersBeingComposed() throws {
        let service = Todos()
        show(TodoEditorSheet(store: TodoStore(service: service), todo: LiveTodo(id: "t", projectId: "p", title: "加测试"),
                             projects: [("p", "x")], onClose: {}))
        makeTheWindowKey()
        let view = try editor("todo.edit.notes")
        compose("hao", in: view)
        try press("\r")
        XCTAssertEqual(service.saved.map(\.notes), ["hao"])
    }

    private final class Rules: ScheduleService {
        var saved: [LiveScheduleRule] = []
        func list() async throws -> [LiveScheduleRule] { saved }
        func save(_ rule: LiveScheduleRule) async throws -> LiveScheduleRule { saved.append(rule); return rule }
        func delete(id: String) async throws {}
        func runNow(id: String) async throws -> LiveScheduleRun { LiveScheduleRun(id: "r", ruleId: id, outcome: "x") }
        func runs(id: String) async throws -> [LiveScheduleRun] { [] }
    }

    func testSavingAScheduleKeepsTheLettersBeingComposed() throws {
        let service = Rules()
        show(ScheduleEditorSheet(store: ScheduleStore(service: service),
                                 rule: LiveScheduleRule(id: "s", name: "早上", projectId: "p", agent: "codex"),
                                 projects: [("p", "x")], agents: [], onClose: {}))
        makeTheWindowKey()
        let view = try editor("schedule.edit.prompt")
        compose("hao", in: view)
        try press("\r")
        XCTAssertEqual(service.saved.map(\.prompt), ["hao"])
    }

    // MARK: Canvas note

    /// Two notes as `CanvasPage` holds them (the page itself, on a change of
    /// board, is in `CanvasBookTests`); ⌘1 clicks an empty spot, ⌘2
    /// opens the other note.
    private struct Notes: View {
        @ObservedObject var page: Page
        @State var editing: String? = "a"
        @FocusState private var focused: Bool
        let onCommit: (String) -> Void

        var body: some View {
            VStack {
                if !page.hidden { note("a") }
                note("b")
                Button("空白处") { editing = nil; focused = true }.keyboardShortcut("1")
                Button("另一张") { editing = "b" }.keyboardShortcut("2")
            }
            .focusable()
            .focused($focused)
        }

        private func note(_ id: String) -> some View {
            NoteNodeView(node: .init(id: id, boardId: "x", kind: .note, content: "旧", x: 0, y: 0, width: 200, height: 100),
                         selected: false, editing: editing == id) { text in
                if editing == id { editing = nil }
                onCommit("\(id):\(text)")
            }
            .frame(width: 200, height: CGFloat(100 + page.redraws))
        }
    }

    private func leaveTheNote(_ leave: (NSTextView, Page) throws -> Void) throws -> [String] {
        var commits: [String] = []
        let page = Page()
        show(Notes(page: page) { commits.append($0) })
        makeTheWindowKey()
        let view = try editor("canvas.note.editor")
        XCTAssertEqual(view.string, "旧")
        type("你", in: view)
        compose("h", in: view)
        for _ in 0..<5 { page.redraws += 1; spin(0.03) }
        XCTAssertTrue(view.hasMarkedText(), "the composition survives redraws of the canvas")
        XCTAssertEqual(view.string, "旧你h")
        try leave(view, page)
        spin(0.3)
        return commits
    }

    func testEscapeSavesTheNoteOnce() throws {
        let commits = try leaveTheNote { view, _ in view.doCommand(by: #selector(NSResponder.cancelOperation(_:))) }
        XCTAssertEqual(commits, ["a:旧你h"])
        XCTAssertTrue(editors("canvas.note.editor").isEmpty, "editing is over")
    }

    func testLosingFocusSavesTheNoteOnce() throws {
        let commits = try leaveTheNote { _, _ in window.makeFirstResponder(nil) }
        XCTAssertEqual(commits, ["a:旧你h"])
    }

    func testClickingAnEmptySpotSavesTheNoteOnce() throws {
        let commits = try leaveTheNote { _, _ in try press("1", .command) }
        XCTAssertEqual(commits, ["a:旧你h"])
    }

    func testOpeningAnotherNoteSavesThisOneAndStaysOpen() throws {
        let commits = try leaveTheNote { _, _ in try press("2", .command) }
        XCTAssertEqual(commits, ["a:旧你h"])
        XCTAssertEqual(editors("canvas.note.editor").map(\.string), ["旧"], "the other note is being edited")
    }

    /// Scrolled out of sight, the canvas drops the card.
    func testANoteLeavingTheCanvasIsSavedOnce() throws {
        let commits = try leaveTheNote { _, page in page.hidden = true }
        XCTAssertEqual(commits, ["a:旧你h"])
    }
}
