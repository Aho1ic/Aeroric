import AppKit
import SwiftUI

// 2026-11-12 (perf): looping indicators run as Core Animation on the render
// server. A `TimelineView(.animation)` re-laid out the whole window every
// frame — one running dot in the sidebar kept the main thread ~96% busy and
// the App at ~60% CPU while nothing else happened.

/// A soft band, half the view wide, that sweeps left to right every 1.6 s
/// (its leading edge from -50% to +100% of the width).
struct ShimmerBand: NSViewRepresentable {
    let color: Color

    func makeNSView(context: Context) -> ShimmerBandView {
        let view = ShimmerBandView()
        view.color = NSColor(color)
        return view
    }

    func updateNSView(_ view: ShimmerBandView, context: Context) {
        view.color = NSColor(color)
    }
}

final class ShimmerBandView: NSView {
    private let band = CAGradientLayer()
    private var sweptWidth: CGFloat = -1
    var color: NSColor = .clear { didSet { applyColor() } }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.masksToBounds = true
        band.startPoint = CGPoint(x: 0, y: 0.5)
        band.endPoint = CGPoint(x: 1, y: 0.5)
        layer?.addSublayer(band)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override var isFlipped: Bool { true }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        band.frame = CGRect(x: 0, y: 0, width: bounds.width * 0.5, height: bounds.height)
        CATransaction.commit()
        if bounds.width != sweptWidth { restartSweep() }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil { restartSweep() }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyColor()
    }

    private func restartSweep() {
        guard window != nil, bounds.width > 0 else { return }
        sweptWidth = bounds.width
        let sweep = CABasicAnimation(keyPath: "transform.translation.x")
        sweep.fromValue = -0.5 * bounds.width
        sweep.toValue = bounds.width
        sweep.duration = 1.6
        sweep.repeatCount = .infinity
        sweep.isRemovedOnCompletion = false
        band.add(sweep, forKey: "sweep")
    }

    private func applyColor() {
        var resolved: CGColor = color.cgColor
        effectiveAppearance.performAsCurrentDrawingAppearance { resolved = color.cgColor }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        band.colors = [resolved.copy(alpha: 0) ?? resolved, resolved, resolved.copy(alpha: 0) ?? resolved]
        CATransaction.commit()
    }
}
