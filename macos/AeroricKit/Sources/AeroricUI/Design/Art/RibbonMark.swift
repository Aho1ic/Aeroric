import AppKit
import SwiftUI

// 2026-12-08: the app icon's three ribbons as live shapes. They all start
// from one point; the loader lets them part, curl into drops, circle each
// other, meet, and unfold into the mark again.

/// A colour pair that reads on both the light and the dark canvas.
public struct ArtTint: Equatable, Sendable {
    let top: UInt32
    let bottom: UInt32

    public static let sky = ArtTint(top: 0x7FDCFF, bottom: 0x1E86EE)
    public static let jade = ArtTint(top: 0x5FF0C2, bottom: 0x0AA67D)
    public static let iris = ArtTint(top: 0xD8C4FF, bottom: 0x8B6CF6)
    public static let coral = ArtTint(top: 0xFFC58A, bottom: 0xFF7A59)

    static func cg(_ hex: UInt32, _ alpha: CGFloat = 1) -> CGColor {
        CGColor(srgbRed: CGFloat(hex >> 16 & 0xFF) / 255, green: CGFloat(hex >> 8 & 0xFF) / 255,
                blue: CGFloat(hex & 0xFF) / 255, alpha: alpha)
    }

    var colors: [CGColor] { [Self.cg(top), Self.cg(bottom)] }
    public var gradient: LinearGradient {
        LinearGradient(colors: [Color(cgColor: Self.cg(top)), Color(cgColor: Self.cg(bottom))],
                       startPoint: .topLeading, endPoint: .bottomTrailing)
    }
    public var color: Color { Color(cgColor: Self.cg(bottom)) }
}

/// The icon's geometry (its SVG view box: 82,52 430×430).
enum RibbonGeometry {
    struct Ribbon {
        let tint: ArtTint
        /// Where its drop sits while the three circle, in degrees (y down).
        let station: CGFloat
        /// The start point, then three points per curve.
        let points: [CGPoint]
        var curves: Int { (points.count - 1) / 3 }
    }

    private static func ribbon(_ tint: ArtTint, _ station: CGFloat, _ numbers: [CGFloat]) -> Ribbon {
        let points = stride(from: 0, to: numbers.count, by: 2).map {
            CGPoint(x: (numbers[$0] - 82) / 430, y: (numbers[$0 + 1] - 52) / 430)
        }
        return Ribbon(tint: tint, station: station, points: points)
    }

    /// Back to front.
    static let ribbons = [
        ribbon(.sky, 270, [119, 412, 115, 364, 128, 315, 156, 266, 207, 177, 305, 122, 389, 112, 429, 107, 457, 113,
                           470, 132, 491, 161, 468, 194, 435, 199, 400, 205, 363, 202, 320, 215, 237, 237, 174, 275,
                           143, 343, 130, 371, 123, 396, 119, 412]),
        ribbon(.jade, 30, [119, 412, 137, 372, 166, 326, 206, 289, 252, 246, 322, 221, 368, 217, 398, 214, 420, 224,
                           429, 242, 441, 267, 426, 290, 403, 295, 381, 300, 339, 295, 313, 296, 229, 299, 158, 348,
                           119, 412]),
        ribbon(.iris, 150, [119, 412, 151, 364, 192, 325, 242, 306, 288, 289, 337, 292, 362, 310, 383, 324, 386, 348,
                            369, 369, 349, 393, 327, 388, 293, 380, 223, 365, 171, 365, 119, 412]),
    ]

    /// The mark sits a little low and left in its box; this centres it.
    static let centre = CGPoint(x: 0.5, y: 0.485)

    static func path(_ points: [CGPoint], size: CGFloat) -> CGPath {
        let at = { (p: CGPoint) in CGPoint(x: p.x * size, y: p.y * size) }
        let path = CGMutablePath()
        path.move(to: at(points[0]))
        for i in stride(from: 1, to: points.count - 2, by: 3) {
            path.addCurve(to: at(points[i + 2]), control1: at(points[i]), control2: at(points[i + 1]))
        }
        path.closeSubpath()
        return path
    }

    /// A circle drawn with as many curves as the ribbon, starting lower left
    /// and turning the same way, so the two morph without folding over.
    static func drop(_ ribbon: Ribbon, centre: CGPoint, radius: CGFloat) -> [CGPoint] {
        let step = 2 * CGFloat.pi / CGFloat(ribbon.curves)
        let pull = 4 / 3 * tan(step / 4) * radius
        func on(_ a: CGFloat) -> CGPoint { CGPoint(x: centre.x + cos(a) * radius, y: centre.y + sin(a) * radius) }
        func tangent(_ a: CGFloat, _ d: CGFloat) -> CGPoint {
            let p = on(a)
            return CGPoint(x: p.x - sin(a) * pull * d, y: p.y + cos(a) * pull * d)
        }
        var angle = CGFloat.pi * 0.75
        var points = [on(angle)]
        for _ in 0..<ribbon.curves {
            points += [tangent(angle, 1), tangent(angle + step, -1), on(angle + step)]
            angle += step
        }
        return points
    }

    /// The whole mark grown or shrunk about its root.
    static func stretched(_ ribbon: Ribbon, by scale: CGFloat) -> [CGPoint] {
        ribbon.points.map { CGPoint(x: centre.x + ($0.x - centre.x) * scale, y: centre.y + ($0.y - centre.y) * scale) }
    }

    /// Key shapes of one loop and when each is reached.
    static let times: [NSNumber] = [0, 0.14, 0.34, 0.60, 0.70, 0.86, 0.94, 1]
    static func keyShapes(_ ribbon: Ribbon) -> [[CGPoint]] {
        let a = ribbon.station * .pi / 180
        let apart = drop(ribbon, centre: CGPoint(x: centre.x + cos(a) * 0.27, y: centre.y + sin(a) * 0.27), radius: 0.145)
        let close = drop(ribbon, centre: CGPoint(x: centre.x + cos(a) * 0.07, y: centre.y + sin(a) * 0.07), radius: 0.19)
        return [ribbon.points, ribbon.points, apart, apart, close, stretched(ribbon, by: 1.08), ribbon.points, ribbon.points]
    }
}

/// The mark, still.
public struct RibbonMark: View {
    public init() {}
    public var body: some View {
        GeometryReader { box in
            let size = min(box.size.width, box.size.height)
            ForEach(Array(RibbonGeometry.ribbons.enumerated()), id: \.offset) { _, ribbon in
                Path(RibbonGeometry.path(ribbon.points, size: size)).fill(ribbon.tint.gradient).opacity(0.94)
            }
        }
        .aspectRatio(1, contentMode: .fit)
        .accessibilityHidden(true)
    }
}

/// The loading animation: the ribbons part into drops, circle, meet and
/// unfold again. Runs on the render server (see `LayerAnimations`); still
/// under Reduce Motion.
public struct RibbonLoader: View {
    let size: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    public init(size: CGFloat = 22) { self.size = size }

    public var body: some View {
        Group {
            if reduceMotion { RibbonMark() } else { RibbonLoaderLayer() }
        }
        .frame(width: size, height: size)
        .accessibilityElement()
        .accessibilityLabel("正在进行")
    }
}

private struct RibbonLoaderLayer: NSViewRepresentable {
    func makeNSView(context: Context) -> RibbonLoaderView { RibbonLoaderView(frame: .zero) }
    func updateNSView(_ view: RibbonLoaderView, context: Context) {}
}

final class RibbonLoaderView: NSView {
    static let loop: CFTimeInterval = 3.2
    private let stage = CALayer()
    private var parts: [(RibbonGeometry.Ribbon, CAGradientLayer, CAShapeLayer)] = []
    private var drawn: CGFloat = 0

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.addSublayer(stage)
        for ribbon in RibbonGeometry.ribbons {
            let fill = CAGradientLayer(), mask = CAShapeLayer()
            fill.colors = ribbon.tint.colors
            fill.startPoint = CGPoint(x: 0.2, y: 0.1)
            fill.endPoint = CGPoint(x: 0.8, y: 0.9)
            fill.opacity = 0.94
            fill.mask = mask
            stage.addSublayer(fill)
            parts.append((ribbon, fill, mask))
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func layout() {
        super.layout()
        let size = min(bounds.width, bounds.height)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        // Drops and the overshoot reach past the box a little.
        let box = CGRect(x: 0, y: 0, width: size, height: size)
        stage.anchorPoint = RibbonGeometry.centre
        stage.bounds = box
        stage.position = CGPoint(x: size * RibbonGeometry.centre.x, y: size * RibbonGeometry.centre.y)
        for (ribbon, fill, mask) in parts {
            fill.frame = box
            mask.frame = box
            mask.path = RibbonGeometry.path(ribbon.points, size: size)
        }
        CATransaction.commit()
        if size != drawn { drawn = size; animate() }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // AppKit drops layer animations when a view leaves its window.
        if window != nil { animate() }
    }

    private func animate() {
        guard window != nil, drawn > 0 else { return }
        let ease = CAMediaTimingFunction(controlPoints: 0.65, 0, 0.25, 1)
        for (ribbon, _, mask) in parts {
            let morph = CAKeyframeAnimation(keyPath: "path")
            morph.values = RibbonGeometry.keyShapes(ribbon).map { RibbonGeometry.path($0, size: drawn) }
            morph.keyTimes = RibbonGeometry.times
            morph.timingFunctions = Array(repeating: ease, count: RibbonGeometry.times.count - 1)
            mask.add(forever(morph), forKey: "morph")
        }
        // One turn while the drops are apart; a whole turn, so the loop closes.
        let turn = CAKeyframeAnimation(keyPath: "transform.rotation.z")
        turn.values = [0, 0, 2 * Double.pi, 2 * Double.pi]
        turn.keyTimes = [0, 0.2, 0.8, 1]
        turn.timingFunctions = [CAMediaTimingFunction(name: .linear), CAMediaTimingFunction(name: .easeInEaseOut),
                                CAMediaTimingFunction(name: .linear)]
        stage.add(forever(turn), forKey: "turn")
    }

    private func forever(_ animation: CAAnimation) -> CAAnimation {
        animation.duration = Self.loop
        animation.repeatCount = .infinity
        animation.isRemovedOnCompletion = false
        return animation
    }
}
