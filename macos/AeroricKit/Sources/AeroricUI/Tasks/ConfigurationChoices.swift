import Foundation
import Observation

/// 2026-12-08: the model, effort and permission last used with each Agent
/// configuration, kept apart from the harness (the same connection opened in
/// Codex or in Claude Code remembers one choice), and what the person fixed
/// for it in Settings. Picking a configuration fills these in.
public struct ConfigurationChoice: Codable, Equatable, Sendable {
    /// Last used on the new-session page.
    public var model: String?
    public var effort: String?
    /// Fixed in Settings; wins over the last used.
    public var fixedModel: String?
    public var fixedEffort: String?
    public init() {}

    /// What to try first, in order.
    var models: [String] { [fixedModel, model].compactMap { $0 } }
    var efforts: [String] { [fixedEffort, effort].compactMap { $0 } }
}

@MainActor @Observable
public final class ConfigurationChoices {
    public static let shared = ConfigurationChoices()
    static let storageKey = "newSession.configurationChoices"
    public private(set) var choices: [String: ConfigurationChoice]
    /// The permission last chosen for each agent: a grant to one agent is
    /// never handed to another that was not asked about.
    public private(set) var permissions: [String: String]
    @ObservationIgnored private let defaults: UserDefaults

    private struct Stored: Codable {
        var choices: [String: ConfigurationChoice] = [:]
        var permissions: [String: String] = [:]
    }

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let stored = defaults.data(forKey: Self.storageKey)
            .flatMap { try? JSONDecoder().decode(Stored.self, from: $0) } ?? Stored()
        choices = stored.choices
        permissions = stored.permissions
    }

    /// One key for a configuration in every harness: a saved connection by
    /// its hash, a preset by its name, a CLI's own login by its harness
    /// (those are different accounts).
    public nonisolated static func key(_ configuration: SessionConfiguration) -> String {
        let via = NewSessionLayout.connectionPrefix
        if configuration.id.hasPrefix(via) {
            let rest = configuration.id.dropFirst(via.count)
            if let dash = rest.firstIndex(of: "-") { return "via" + rest[dash...] }
        }
        if NewSessionLayout.isAgentConfig(configuration) {
            return "preset-" + NewSessionDraft.baseTitle(configuration.title)
        }
        return "login-\(configuration.harness)"
    }

    public func choice(for configuration: SessionConfiguration) -> ConfigurationChoice {
        choices[Self.key(configuration)] ?? ConfigurationChoice()
    }

    /// The person chose on the new-session page.
    public func note(_ draft: NewSessionDraft, in configurations: [SessionConfiguration]) {
        guard let configuration = configurations.first(where: {
            $0.id == draft.configurationID && $0.harness == draft.selectedHarness
        }) else { return }
        var next = choice(for: configuration)
        if let model = draft.task.model { next.model = model }
        if let effort = draft.task.effort { next.effort = effort }
        let permission = draft.permissionAgent == draft.task.agent ? draft.task.permissionMode : ""
        guard next != choice(for: configuration) || (!permission.isEmpty && permissions[draft.task.agent] != permission)
        else { return }
        choices[Self.key(configuration)] = next
        if !permission.isEmpty { permissions[draft.task.agent] = permission }
        save()
    }

    /// Settings: always start with this model / effort; nil follows the last used.
    public func fix(model: String?, for configuration: SessionConfiguration) {
        choices[Self.key(configuration), default: ConfigurationChoice()].fixedModel = model
        save()
    }

    public func fix(effort: String?, for configuration: SessionConfiguration) {
        choices[Self.key(configuration), default: ConfigurationChoice()].fixedEffort = effort
        save()
    }

    private func save() {
        guard let data = try? JSONEncoder().encode(Stored(choices: choices, permissions: permissions)) else { return }
        defaults.set(data, forKey: Self.storageKey)
    }
}

extension NewSessionDraft {
    /// Pick a configuration with its remembered model and effort, ready to send.
    @MainActor
    public mutating func pick(_ configuration: SessionConfiguration, choices: ConfigurationChoices) {
        guard isEditable else { return }
        selectHarness(configuration.harness)
        apply(configuration)
        let choice = choices.choice(for: configuration)
        if let model = choice.models.first(where: configuration.options.models.contains) { task.model = model }
        if let effort = choice.efforts.first(where: configuration.options.efforts.contains) { task.effort = effort }
        complete(configuration, choices: choices)
    }

    /// Fill only what would keep the send button grey: a model or effort the
    /// configuration does not offer (or none where one is required), and a
    /// permission for this agent — the one last chosen for it, else asking
    /// first. A valid choice is never replaced.
    @MainActor
    public mutating func complete(_ configuration: SessionConfiguration, choices: ConfigurationChoices) {
        guard isEditable else { return }
        let options = configuration.options
        let choice = choices.choice(for: configuration)
        let modelMissing = task.model.map { !options.models.contains($0) } ?? configuration.requiresModel
        if modelMissing {
            let known = choice.models + [configuration.model].compactMap { $0 }
            task.model = known.first(where: options.models.contains) ?? (configuration.requiresModel ? options.models.first : nil)
        }
        if let effort = task.effort, !options.efforts.contains(effort) {
            task.effort = choice.efforts.first(where: options.efforts.contains)
                ?? configuration.effort.flatMap { options.efforts.contains($0) ? $0 : nil }
        } else if task.effort == nil {
            // Review 1210b: back from a harness without efforts (Claude Code)
            // the effort was empty, though this configuration remembers one.
            task.effort = choice.efforts.first(where: options.efforts.contains)
        }
        let permitted = options.permissionModes.contains(task.permissionMode)
            && (permissionAgent == task.agent || !configuration.requiresPermissionIdentity)
        if !permitted, let mode = [choices.permissions[task.agent], "ask"].compactMap({ $0 })
            .first(where: options.permissionModes.contains)
            ?? options.permissionModes.first(where: { $0 != "full_access" }) {
            selectPermission(mode)
        }
    }
}
