import AppKit
import SwiftUI
import AeroricProtocol

/// Inline approval (Q10): allow once / always allow in this session / deny
/// with an optional reason. Removed only when the host resolves it.
struct LiveApprovalCard: View {
    let request: LivePendingPermission
    let phase: LiveApprovalMachine.Phase
    let enabled: Bool
    /// e.g. "omp · bash", shown at the top right.
    var agentLabel: String? = nil
    /// 浏览器站点授权卡的第四个选项“总是允许这个站点”。
    var onAlways: (() -> Void)? = nil
    /// 浏览器对外动作卡：动作前的截图，批之前看得见要点的是什么。
    var preview: NSImage? = nil
    let onDecide: (LiveDecision) -> Void
    let onBeginDeny: () -> Void
    let onReason: (String) -> Void
    let onCancelDeny: () -> Void

    private var title: String {
        switch request.kind {
        case "command": "需要你批准运行命令"
        case "fileChange": "需要你批准修改文件"
        case "permissions": "需要你批准额外权限"
        case "Bash", "bash", "eval": "需要你批准运行命令"
        case "Edit", "MultiEdit", "Write", "NotebookEdit", "edit", "write", "ast_edit", "apply_patch": "需要你批准修改文件"
        case LiveBrowserApproval.siteKind: "浏览器要访问一个站点"
        case LiveBrowserApproval.commitKind: "浏览器要做一个对外动作"
        default: "需要你批准：\(request.kind)"
        }
    }

    private var submitting: Bool {
        switch phase {
        case .submitting, .settledElsewhere: true
        default: false
        }
    }

    /// A2: why the answer is not settled yet, said before what to do.
    private var note: (text: String, danger: Bool)? {
        switch phase {
        case let .failed(_, message):
            // The host's own reason already says it was not sent.
            ((message.hasPrefix("审批没送出去") ? message : "没送出去：\(message)") + "。可以再答一次", true)
        case let .unknown(_, message): ("\(message)。不会自动重发；再答一次也不会答两次", true)
        case let .settledElsewhere(message): (message, false)
        default: nil
        }
    }

    var body: some View {
        let shape = AeroricRadius.shape(AeroricRadius.l)
        VStack(alignment: .leading, spacing: 0) {
            Rectangle().fill(AeroricColor.warning).frame(height: 3)
            VStack(alignment: .leading, spacing: AeroricSpace.m) {
                HStack(spacing: AeroricSpace.m) {
                    Image(systemName: "exclamationmark.shield.fill").foregroundStyle(AeroricColor.warning)
                    Text(title).font(.system(size: AeroricType.body, weight: .semibold))
                    if let subagent = request.subagent {
                        // 2026-11-07: a Codex subagent of this session asks.
                        // Multi-agent v1 names none; the host then sends "子代理".
                        Text(subagent == "子代理" ? subagent : "子代理 · \(subagent)")
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.accent)
                            .padding(.horizontal, AeroricSpace.m)
                            .padding(.vertical, 2)
                            .background(Capsule().fill(AeroricColor.accent.opacity(0.14)))
                            .accessibilityIdentifier("session.live.approval.subagent")
                    }
                    if let agentLabel {
                        Spacer()
                        Text(agentLabel).font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
                    }
                }
                Text(request.summary)
                    .font(AeroricType.mono(AeroricType.code))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .textSelection(.enabled)
                    .accessibilityIdentifier("session.live.approval.summary")
                if let preview {
                    Image(nsImage: preview).resizable().aspectRatio(contentMode: .fit)
                        .frame(maxHeight: 220)
                        .clipShape(AeroricRadius.shape(AeroricRadius.m))
                        .accessibilityIdentifier("session.live.approval.preview")
                }
                if request.kind == LiveBrowserApproval.commitKind {
                    Text(request.options.contains(LiveBrowserApproval.macOnly)
                         ? "付款类：只能在 Mac 上批准。这一步不看会话的权限模式，每次都要你确认。"
                         : "对外动作每次都要你确认，不看会话的权限模式。")
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                }
                if case let .denying(reason) = phase {
                    TextField("拒绝理由（可空，会告诉 Agent）", text: Binding(get: { reason }, set: onReason))
                        .textFieldStyle(.capsule)
                        .onSubmit { onDecide(.deny) }
                        .accessibilityIdentifier("session.live.approval.reason")
                }
                if let note {
                    Text(note.text)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(note.danger ? AeroricColor.danger : AeroricColor.textTertiary)
                        .accessibilityIdentifier("session.live.approval.note")
                }
                buttons
            }
            .padding(AeroricSpace.l)
        }
        .background(AeroricColor.layer1)
        .clipShape(shape)
        .overlay { shape.strokeBorder(AeroricColor.separator2, lineWidth: 1) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("session.live.approval.\(request.id)")
    }

    @ViewBuilder private var buttons: some View {
        HStack(spacing: AeroricSpace.m) {
            if case .submitting = phase {
                Text("已提交，等待 Agent 确认…")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
            }
            Spacer()
            if case .denying = phase {
                Button("取消") { onCancelDeny() }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                Button("确认拒绝") { onDecide(.deny) }
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                    .accessibilityIdentifier("session.live.approval.deny-confirm")
            } else {
                Button("拒绝") { onBeginDeny() }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                    .accessibilityIdentifier("session.live.approval.deny")
                if let onAlways {
                    Button("总是允许这个站点") { onAlways() }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                        .help("记进项目设置，以后的会话访问这个站点不再问；可以在浏览器面板里撤销")
                        .accessibilityIdentifier("session.live.approval.allow-always")
                }
                if request.options.contains(LiveDecision.allowForSession.rawValue) {
                    Button(LiveBrowserApproval.isBrowser(request.kind) ? "本任务允许" : "本会话总是允许") { onDecide(.allowForSession) }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost))
                        .accessibilityIdentifier("session.live.approval.allow-session")
                }
                Button("批准一次") { onDecide(.allowOnce) }
                    .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("session.live.approval.allow-once")
            }
        }
        .disabled(!enabled || submitting)
    }
}
