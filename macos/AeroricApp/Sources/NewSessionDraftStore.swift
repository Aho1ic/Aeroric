import AeroricUI
import AppKit
import Observation
import SwiftUI

/// 2026-12-09: the window's new-session pages, outside the workspace view.
///
/// The book used to be the workspace view's `@State`, saved through an
/// `@AppStorage` it also held, so every handed-over word redrew the whole
/// window (sidebar, every session row) and re-encoded the saved pages. Here
/// only `NewSessionPageScope` reads the book; saving waits for a pause and is
/// done before the app quits.
@Observable @MainActor
final class NewSessionDraftStore {
    var book = NewSessionDraftBook() {
        didSet { scheduleSave() }
    }

    @ObservationIgnored private var restored = false
    @ObservationIgnored private var saving: Task<Void, Never>?
    @ObservationIgnored private var saved = Data()
    @ObservationIgnored private var quitting: NSObjectProtocol?
    static let key = "aeroric.newSession.memos"
    static let saveDelay: Duration = .milliseconds(800)

    init() {
        quitting = NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.saveNow() }
        }
    }

    /// Bring back the pages kept across restarts, once.
    func restoreOnce() {
        guard !restored else { return }
        restored = true
        saved = UserDefaults.standard.data(forKey: Self.key) ?? Data()
        if let memos = try? JSONDecoder().decode(NewSessionMemos.self, from: saved) {
            book.restore(memos)
        }
    }

    private func scheduleSave() {
        guard restored else { return }
        saving?.cancel()
        saving = Task { @MainActor [weak self] in
            try? await Task.sleep(for: Self.saveDelay)
            guard !Task.isCancelled else { return }
            self?.saveNow()
        }
    }

    func saveNow() {
        saving?.cancel()
        saving = nil
        guard restored, let data = try? JSONEncoder().encode(book.memos), data != saved else { return }
        saved = data
        UserDefaults.standard.set(data, forKey: Self.key)
    }
}

/// Evaluates one new-session page in its own view, so reading the book
/// (the prompt being typed included) redraws this page only.
struct NewSessionPageScope<Content: View>: View {
    let store: NewSessionDraftStore
    let scope: SessionDraftScope
    @ViewBuilder let content: (Binding<NewSessionDraft>, NewSessionDraft) -> Content

    var body: some View {
        let store = store, scope = scope
        content(Binding(get: { store.book[scope] ?? NewSessionDraft.placeholder },
                        set: { value in store.book.edit(scope) { $0 = value } }),
                store.book[scope] ?? NewSessionDraft.placeholder)
    }
}
