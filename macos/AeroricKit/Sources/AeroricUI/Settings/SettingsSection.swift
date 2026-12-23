import AeroricClient
import SwiftUI

/// Settings sections (P4-04 Action 3). Mirrors the React
/// `AppSettingsDialog` section set (`SECTION_ORDER`:
/// application / agents / about) so the native settings window starts from
/// the same information architecture.
public enum SettingsSection: String, CaseIterable, Identifiable, Hashable, Sendable {
    case application
    case agents
    case about

    public var id: String { rawValue }

    var titleKey: LocalizedStringKey {
        switch self {
        case .application: "通用"
        case .agents: "Agents"
        case .about: "关于"
        }
    }

    var systemImage: String {
        switch self {
        case .application: "gearshape"
        case .agents: "cpu"
        case .about: "info.circle"
        }
    }
}

/// Read model for the settings window. The app object conforms; the
/// settings surface never reaches into client types.
@MainActor
public protocol SettingsStateProviding: AnyObject {
    var environmentLabel: String { get }
    var protocolVersionText: String { get }
    var buildIdentifier: String { get }
    var applicationTag: String { get }
    /// Legacy custom Agent cleanup; nil hides the entry (previews, tests).
    var legacyCleanup: LegacyCleanupStore? { get }
    /// The app's interaction-mode owner; nil in previews and tests.
    /// Host connection phase for the 连接 pane; nil shows "未知".
    var connectionPhaseText: String? { get }
    /// Imported sessions (M4); nil or unavailable hides the 导入 pane.
    var settingsImportBook: ImportBook? { get }
    /// Keep-awake switch (A14); nil or unavailable hides it.
    var settingsKeepAwake: KeepAwakeStore? { get }
    /// Idle Agent release switch (A14b); nil or unavailable hides it.
    var settingsIdleRelease: IdleReleaseStore? { get }
    /// 2026-11-14 宿主重启后自动继续; nil or unavailable hides the row.
    var settingsResumeAfterRestart: ResumeAfterRestartStore? { get }
    /// Q-R6 reference library; nil or unavailable hides the pane.
    var settingsReferences: ReferenceLibraryStore? { get }
    /// 2026-11-13 Smart Friend; nil or unavailable hides the card.
    var settingsExpert: ExpertStore? { get }
    /// A13: fetch the host's redacted diagnostics report; nil hides the entry.
    var settingsDiagnosticsExporter: (@MainActor () async throws -> DiagnosticsClient.Report)? { get }
    /// G: bring the main window to the Agent configuration page; nil hides the button.
    var settingsOpenAgentConfig: (@MainActor () -> Void)? { get }
    /// 1124: bring the main window to one of its pages (记忆, 扩展); nil shows 即将支持.
    var settingsOpenPage: (@MainActor (SettingsMainPage) -> Void)? { get }
    /// 1124: phone pairing, devices and the remote audit; nil hides the page.
    var settingsRemote: RemoteStore? { get }
    /// 2026-11-24 存储: measure the data folder (`storage.usage`); nil hides the page.
    var settingsStorageUsage: (@MainActor () async throws -> StorageUsage)? { get }
    /// 2026-11-24 Git 与工作副本 (`gitSettings.*`, `copies.list`); nil says 未连接宿主.
    var settingsGitClient: GitSettingsClient? { get }
    /// 2026-12-08 浏览器与电脑, and each configuration's model.
    var settingsToolActions: (any ToolActions)? { get }
    var settingsProjects: [SettingsProject] { get }
    var settingsConfigurations: [SessionConfiguration] { get }
}

/// Main-window pages a settings row can send the person to.
public enum SettingsMainPage: Sendable {
    case memory
    case extensions(ExtensionsTab)
}

public extension SettingsStateProviding {
    var legacyCleanup: LegacyCleanupStore? { nil }
    var connectionPhaseText: String? { nil }
    var settingsImportBook: ImportBook? { nil }
    var settingsKeepAwake: KeepAwakeStore? { nil }
    var settingsIdleRelease: IdleReleaseStore? { nil }
    var settingsResumeAfterRestart: ResumeAfterRestartStore? { nil }
    var settingsReferences: ReferenceLibraryStore? { nil }
    var settingsExpert: ExpertStore? { nil }
    var settingsDiagnosticsExporter: (@MainActor () async throws -> DiagnosticsClient.Report)? { nil }
    var settingsOpenAgentConfig: (@MainActor () -> Void)? { nil }
    var settingsOpenPage: (@MainActor (SettingsMainPage) -> Void)? { nil }
    var settingsRemote: RemoteStore? { nil }
    var settingsStorageUsage: (@MainActor () async throws -> StorageUsage)? { nil }
    var settingsGitClient: GitSettingsClient? { nil }
    var settingsToolActions: (any ToolActions)? { nil }
    var settingsProjects: [SettingsProject] { [] }
    var settingsConfigurations: [SessionConfiguration] { [] }
}
