import SwiftUI
import SwiftTerm

/// P5-01 Action 2：`NSViewRepresentable` 只创建 renderer 并挂 coordinator——
/// **不用会自行 spawn 进程的 SwiftTerm 视图变体**，进程由宿主管理，这里
/// 只有一个渲染器视图。
public struct NativeTerminalView: NSViewRepresentable {
    public let coordinator: TerminalCoordinator
    /// 建视图时读一次：外观设置一变，外层重建它，`updateNSView` 才会跟上。
    private let look: PaletteLook
    @Environment(\.colorSchemeContrast) private var contrast

    public init(coordinator: TerminalCoordinator) {
        self.coordinator = coordinator
        look = AeroricPalette.shared.look
    }

    private var highContrast: Bool { look.contrast == .high || contrast == .increased }

    public func makeNSView(context: Context) -> TerminalView {
        let view = coordinator.renderer
        Self.applyFont(size: AeroricTypeScale.shared.terminalSize, to: view)
        Self.hideScroller(in: view)
        coordinator.applyContrast(high: highContrast)
        return view
    }

    public func updateNSView(_ nsView: TerminalView, context: Context) {
        // 字节/输入全走 coordinator；这里只跟随终端字号档位（M3）和对比度。
        Self.applyFont(size: AeroricTypeScale.shared.terminalSize, to: nsView)
        Self.hideScroller(in: nsView)
        coordinator.applyContrast(high: highContrast)
    }

    /// Owner preference (2026-10-29): no scroll bars. SwiftTerm draws its own
    /// `NSScroller` as a direct subview; wheel and trackpad scrolling stay.
    static func hideScroller(in view: TerminalView) {
        for case let scroller as NSScroller in view.subviews where !scroller.isHidden {
            scroller.isHidden = true
        }
    }

    /// JetBrains Mono when the app bundle registered it, else the system mono.
    static func applyFont(size: CGFloat, to view: TerminalView) {
        guard view.font.pointSize != size else { return }
        view.font = NSFont(name: "JetBrainsMono-Regular", size: size)
            ?? NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
    }
}
