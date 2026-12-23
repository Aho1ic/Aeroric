import AeroricClient
import AeroricProtocol
import Foundation
import Observation

/// Installing a plugin, or updating one: where from, what is in it, and the
/// word to go ahead. Nothing of it is used before that.
@MainActor @Observable
public final class PluginInstall: Identifiable {
    public enum Step: Equatable {
        /// Asking for an address.
        case address
        case reading(since: Date)
        /// Several plugins in one repository.
        case choosing(LivePluginPreview)
        case looking(LivePluginPreview)
        case installing(LivePluginPreview)
        case done
    }

    public private(set) var step: Step
    public var address = "" { didSet { if address != oldValue { errorText = nil } } }
    public var reference = ""
    public var scope = PackScopeDraft()
    public private(set) var errorText: String?
    /// The host refused to install what was shown, and may have let go of it:
    /// it has to be looked at again.
    public private(set) var stale = false
    /// Set when it began with a folder or an installed plugin.
    public let given: LivePluginSource?

    @ObservationIgnored private let readSource: @Sendable (LivePluginSource, String) async throws -> LivePluginPreview
    @ObservationIgnored private let installIt: @Sendable (LivePluginPreview, LivePackScope?) async throws -> Void
    @ObservationIgnored private let cancelRun: @Sendable (String) async -> Void
    @ObservationIgnored private let onInstalled: @MainActor () async -> Void
    /// The reading asked for last; an answer to another is dropped.
    @ObservationIgnored private var run: String?
    /// Those whose answers led here, the one shown last: the host holds what
    /// they found until told.
    @ObservationIgnored private var held: [String] = []
    @ObservationIgnored private var last: LivePluginSource?
    /// What there was to choose from.
    private var several: LivePluginPreview?

    public init(source: LivePluginSource? = nil,
                preview: @escaping @Sendable (LivePluginSource, String) async throws -> LivePluginPreview,
                install: @escaping @Sendable (LivePluginPreview, LivePackScope?) async throws -> Void,
                cancel: @escaping @Sendable (String) async -> Void = { _ in },
                onInstalled: @escaping @MainActor () async -> Void = {}) {
        given = source
        step = .address
        readSource = preview
        installIt = install
        cancelRun = cancel
        self.onInstalled = onInstalled
    }

    public var updating: Bool { if case .update? = given { true } else { false } }

    /// The address as it was typed; nil while there is none.
    var source: LivePluginSource? {
        if let given { return given }
        let url = address.trimmingCharacters(in: .whitespacesAndNewlines)
        let reference = reference.trimmingCharacters(in: .whitespacesAndNewlines)
        return url.isEmpty ? nil : .git(url: url, reference: reference.isEmpty ? nil : reference, subdir: nil)
    }

    private var busy: Bool {
        switch step {
        case .reading, .installing: true
        default: false
        }
    }

    public func read() async {
        guard let source, !busy else { return }
        several = nil
        await read(source)
    }

    /// One of the plugins the source holds.
    public func choose(_ choice: LivePluginPreview.Choice) async {
        guard case let .choosing(found) = step else { return }
        several = found
        switch source {
        case let .git(url, reference, _)?: await read(.git(url: url, reference: reference, subdir: choice.subdir))
        case let .folder(path, _)?: await read(.folder(path, subdir: choice.subdir))
        default: break
        }
    }

    /// The same source once more, after the host refused what was shown.
    public func lookAgain() async {
        guard let last, !busy else { return }
        await read(last)
    }

    private func read(_ source: LivePluginSource) async {
        let before = step
        // A list stays: the one chosen of it is not downloaded again.
        if case .looking = before { letGoOfLast() }
        let mine = UUID().uuidString
        run = mine
        last = source
        errorText = nil
        step = .reading(since: Date())
        let read: Result<LivePluginPreview, Error>
        do { read = .success(try await readSource(source, mine)) } catch { read = .failure(error) }
        guard run == mine else { return }
        run = nil
        switch read {
        case let .success(found):
            stale = false
            held.append(mine)
            step = found.choices.isEmpty ? .looking(found) : .choosing(found)
        case let .failure(error):
            step = before
            errorText = AgentConfigStore.describe(error)
        }
    }

    /// Where 返回 leads: to the plugins there were to choose from, or to the address.
    private var earlier: Step? {
        switch step {
        case .looking where several != nil: several.map(Step.choosing)
        case .looking, .choosing: given == nil ? .address : nil
        default: nil
        }
    }

    public var canGoBack: Bool { earlier != nil }

    public func back() {
        guard let earlier else { return }
        letGoOfLast()
        errorText = nil
        stale = false
        step = earlier
    }

    /// Stops a reading, here and on the host.
    public func stop() {
        guard case .reading = step else { return }
        if let run { held.append(run) }
        run = nil
        letGoOfLast()
        step = several.map(Step.choosing) ?? .address
    }

    /// The sheet is gone: nothing of what was looked at is kept.
    public func leave() {
        if case .installing = step { return }
        if let run { held.append(run) }
        run = nil
        while !held.isEmpty { letGoOfLast() }
    }

    private func letGoOfLast() {
        guard let last = held.popLast() else { return }
        let cancelRun = cancelRun
        Task { await cancelRun(last) }
    }

    public func install() async {
        guard case let .looking(preview) = step, !stale, preview.problem == nil, scope.problem == nil else { return }
        step = .installing(preview)
        errorText = nil
        do {
            try await installIt(preview, updating ? nil : scope.change)
            held.removeLast(min(1, held.count))
            await onInstalled()
            step = .done
        } catch {
            // An answer that came too late may still have installed it.
            await onInstalled()
            stale = true
            step = .looking(preview)
            errorText = AgentConfigStore.describe(error)
        }
    }
}
