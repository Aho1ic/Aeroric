import AeroricProtocol
import SwiftUI

/// 扩展 → Hook: every command that may run by itself in a session, by where
/// it is written. Read-only.
struct HooksTab: View {
    @Bindable var book: ExtensionsBook
    let projects: [(id: String, name: String)]
    @State var open: Set<String> = []

    private struct Trigger: Hashable { let project: String?, generation: Int }

    var body: some View {
        let project = ProjectScopePicker.known(book.projectID, in: projects)
        Group {
            if let groups = book.hooks {
                VStack(spacing: 0) {
                    if let error = book.hooksError {
                        CapsuleErrorLine(error, identifier: "extensions.hooks.error") { book.clearHooksError() }
                            .frame(maxWidth: NativePanelGeometry.mainShell.readingColumnWidth)
                            .padding(.horizontal, AeroricSpace.xxxl)
                            .padding(.top, AeroricSpace.m)
                    }
                    if groups.isEmpty {
                        PaneEmptyState(systemImage: ExtensionsTab.hooks.systemImage, title: "没有 Hook",
                                       hint: "写在 Claude 或 Codex 的设置、Claude Code 插件、项目或能力包里的 Hook，会列在这里。")
                    } else {
                        list(groups)
                    }
                }
            } else {
                ExtensionWaiting(errorText: book.hooksError) { Task { await book.loadHooks() } }
            }
        }
        .task(id: Trigger(project: project, generation: book.generation)) {
            book.projectID = project
            await book.loadHooks()
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.hooks")
    }

    private func list(_ groups: [LiveHookGroup]) -> some View {
        ExtensionColumn {
            ExtensionNote("到了某个时机会自己运行的命令，和哪些会话会运行它。这里只能看；自己添加 Hook 还没提供。")
                .padding(.bottom, AeroricSpace.l)
            ForEach(Array(groups.enumerated()), id: \.offset) { index, group in
                section(group, index: index)
                    .padding(.bottom, index == groups.count - 1 ? 0 : AeroricSpace.xxxl)
            }
        }
    }

    private func section(_ group: LiveHookGroup, index: Int) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ExtensionHeading(title: HookText.title(group),
                             count: group.hooks.isEmpty ? nil : group.hooks.count,
                             detail: group.path.map(homePath)) {
                if let path = group.path {
                    RevealButton(path: path, identifier: "extensions.hooks.reveal.\(index)")
                }
            }
            .padding(.bottom, AeroricSpace.xs)
            HairlineDivider()
            if let problem = group.problem {
                Label(problem, systemImage: "exclamationmark.triangle")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.warning)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .padding(.vertical, AeroricSpace.m)
            }
            ForEach(Array(group.hooks.enumerated()), id: \.offset) { at, hook in
                row(hook, id: "\(index).\(at)", key: "\(group.source) \(group.path ?? "") \(hook.event) \(hook.matcher ?? "") \(hook.command)")
                if at != group.hooks.count - 1 { HairlineDivider() }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.hooks.group.\(index)")
    }

    /// `key` is what the hook is, so another project's list does not open rows
    /// by their place.
    private func row(_ hook: LiveHook, id: String, key: String) -> some View {
        ExtensionRow(label: "\(HookText.event(hook.event)) \(hook.matcher ?? "")", identifier: "extensions.hook.\(id)",
                     open: Binding(get: { open.contains(key) },
                                   set: { if $0 { open.insert(key) } else { open.remove(key) } })) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.s) {
                    Text(HookText.event(hook.event))
                        .font(.system(size: AeroricType.body, weight: .medium))
                        .foregroundStyle(hook.enabled ? AeroricColor.text : AeroricColor.textTertiary)
                        .fixedSize()
                    if let matcher = hook.matcher, !matcher.isEmpty {
                        Text(matcher)
                            .font(AeroricType.mono(AeroricType.caption))
                            .foregroundStyle(hook.enabled ? AeroricColor.textSecondary : AeroricColor.textTertiary)
                            .truncationMode(.tail)
                    }
                }
                .lineLimit(1)
                Text(hook.command)
                    .font(AeroricType.mono(AeroricType.caption))
                    .foregroundStyle(hook.enabled ? AeroricColor.textSecondary : AeroricColor.textTertiary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            .help(hook.command)
        } trailing: {
            Text(hook.enabled ? HookText.runs(hook) : "已停用")
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(hook.enabled && hook.runs.contains(where: \.runs) ? AeroricColor.textSecondary : AeroricColor.textTertiary)
                .lineLimit(1)
                .fixedSize()
                .help(HookText.marks(hook).map(\.help).joined(separator: "\n"))
        } detail: {
            ExtensionFacts {
                ExtensionFact(label: "命令", value: hook.command, monospaced: true)
                ExtensionFact(label: "时机", value: hook.event, monospaced: true)
                if let matcher = hook.matcher, !matcher.isEmpty {
                    ExtensionFact(label: "只在匹配时", value: matcher, monospaced: true)
                }
                if let note = hook.note, !note.isEmpty { ExtensionFact(label: "说明", value: note) }
                ExtensionReasons(marks: HookText.marks(hook))
            }
        }
    }
}
