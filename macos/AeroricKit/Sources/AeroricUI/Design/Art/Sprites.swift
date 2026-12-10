import AppKit
import SwiftUI

// 2026-12-08: Aeroric's own characters, one per harness; the face says how
// the session is doing. 2026-12-09, second redraw (the user found the
// weather spirits ugly, and pointed at Dimo, OpenMausBot and Lexora): one
// soft geometric shape each in a saturated gradient, no outfits, a face of
// white pill eyes and a small mouth — readable at 20 pt, lively at 80.
// Drawn here as paths on a 100×100 grid, y down.

public enum SpriteKind: String, CaseIterable, Sendable {
    /// 方糖, a jade rounded square (Codex).
    case cube
    /// 花卷, a coral six-petal bloom (Claude Code).
    case bloom
    /// 棉花糖, a sky-blue cloud (DSH).
    case cloud
    /// 饭团, a violet rounded triangle with a band of nori (omp).
    case onigiri

    public init(agent: String?) {
        switch agent?.lowercased() {
        case "codex": self = .cube
        case let name? where name.hasPrefix("claude"): self = .bloom
        case "omp": self = .onigiri
        default: self = .cloud
        }
    }

    public var name: String {
        switch self {
        case .cube: "方糖"
        case .bloom: "花卷"
        case .cloud: "棉花糖"
        case .onigiri: "饭团"
        }
    }

    /// Its shape, in words.
    public var form: String {
        switch self {
        case .cube: "圆角方块"
        case .bloom: "六瓣花"
        case .cloud: "一朵云"
        case .onigiri: "三角饭团"
        }
    }

    /// Its colour in text and backgrounds.
    public var tint: ArtTint {
        switch self {
        case .cube: .jade
        case .bloom: .coral
        case .cloud: .sky
        case .onigiri: .iris
        }
    }

    /// The body.
    var fur: ArtTint {
        switch self {
        case .cube: ArtTint(top: 0x62EDBB, bottom: 0x0C9E73)
        case .bloom: ArtTint(top: 0xFFB27C, bottom: 0xF0573A)
        case .cloud: ArtTint(top: 0x93CFFF, bottom: 0x2C78E8)
        case .onigiri: ArtTint(top: 0xCBADFF, bottom: 0x774CE6)
        }
    }

    /// Deep shade: the inside of an open mouth, the lower body's shadow.
    var shade: UInt32 {
        switch self {
        case .cube: 0x064F3A
        case .bloom: 0x7A2412
        case .cloud: 0x0F3A80
        case .onigiri: 0x35207F
        }
    }

    /// Where the face sits, and how big it is.
    var face: (x: CGFloat, y: CGFloat, scale: CGFloat) {
        switch self {
        case .cube: (50, 53, 1)
        case .bloom: (50, 53, 0.95)
        case .cloud: (50, 62, 0.95)
        case .onigiri: (50, 55, 0.8)
        }
    }
}

public enum SpriteMood: String, CaseIterable, Sendable {
    case calm, thinking, happy, worried, asking, sleepy

    public init(_ activity: ActivityKind) {
        switch activity {
        case .running: self = .thinking
        case .waiting: self = .asking
        case .done: self = .happy
        case .failed: self = .worried
        case .idle: self = .calm
        }
    }

    /// What a session is doing, without the views' own type.
    public enum ActivityKind: Sendable { case idle, running, waiting, done, failed }
}

/// One painted shape of a sprite.
struct SpritePart {
    enum Paint { case gradient(ArtTint), fill(UInt32, CGFloat), stroke(UInt32, CGFloat) }
    let path: CGPath
    let paint: Paint
    /// Eyes blink, the marks around it sway; the rest only floats.
    var role: Role = .body
    enum Role { case body, eyes, crown }
}

enum SpriteArt {
    static let white: UInt32 = 0xFFFFFF

    private static func shape(_ build: (CGMutablePath) -> Void) -> CGPath {
        let path = CGMutablePath()
        build(path)
        return path
    }

    private static func oval(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, turn: CGFloat = 0) -> CGPath {
        var spin = CGAffineTransform(translationX: x, y: y).rotated(by: turn * .pi / 180).translatedBy(x: -x, y: -y)
        return CGPath(ellipseIn: CGRect(x: x - w / 2, y: y - h / 2, width: w, height: h), transform: &spin)
    }

    private static func pill(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) -> CGPath {
        CGPath(roundedRect: CGRect(x: x - w / 2, y: y - h / 2, width: w, height: h),
               cornerWidth: w / 2, cornerHeight: min(w, h) / 2, transform: nil)
    }

    private static func line(_ a: CGPoint, _ c: CGPoint, _ b: CGPoint) -> CGPath {
        shape { $0.move(to: a); $0.addQuadCurve(to: b, control: c) }
    }

    private static func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x, y: y) }

    /// A closed curve through `count` points of `radius(angle)` about a centre.
    private static func polar(_ cx: CGFloat, _ cy: CGFloat, count: Int = 240, _ radius: (CGFloat) -> CGPoint) -> CGPath {
        shape { path in
            for i in 0..<count {
                let t = CGFloat(i) / CGFloat(count) * 2 * .pi
                let r = radius(t)
                let point = p(cx + r.x, cy + r.y)
                if i == 0 { path.move(to: point) } else { path.addLine(to: point) }
            }
            path.closeSubpath()
        }
    }

    /// Each harness's silhouette.
    static func body(_ kind: SpriteKind) -> CGPath {
        switch kind {
        case .cube:
            // A squircle (|x|⁴ + |y|⁴ = 1), a little wider than tall.
            return polar(50, 54) { t in
                let c = cos(t), s = sin(t)
                return CGPoint(x: 37 * copysign(sqrt(abs(c)), c), y: 34 * copysign(sqrt(abs(s)), s))
            }
        case .bloom:
            // Six round petals: |cos 3θ| bulges, soft dips between them.
            return polar(50, 54, count: 360) { t in
                let petal = pow(abs(cos(3 * t + .pi / 2)), 0.7)
                let r = 30 + 7 * petal
                return CGPoint(x: r * cos(t), y: r * sin(t))
            }
        case .cloud:
            return shape {
                $0.addPath(CGPath(roundedRect: CGRect(x: 12, y: 50, width: 76, height: 37),
                                  cornerWidth: 18.5, cornerHeight: 18.5, transform: nil))
                $0.addPath(oval(35, 52, 36, 36))
                $0.addPath(oval(60, 44, 44, 44))
                $0.addPath(oval(77, 60, 22, 22))
            }
        case .onigiri:
            return shape {
                let a = p(50, 13), b = p(90, 86), c = p(10, 86)
                $0.move(to: p(30, 49.5))
                $0.addArc(tangent1End: a, tangent2End: b, radius: 17)
                $0.addArc(tangent1End: b, tangent2End: c, radius: 15)
                $0.addArc(tangent1End: c, tangent2End: a, radius: 15)
                $0.closeSubpath()
            }
        }
    }

    /// Light from the top left, a little shade at the bottom, details.
    private static func finish(_ kind: SpriteKind) -> [SpritePart] {
        var parts: [SpritePart] = []
        switch kind {
        case .cube:
            parts.append(.init(path: oval(33, 31, 20, 9, turn: -16), paint: .fill(white, 0.45)))
        case .bloom:
            parts.append(.init(path: oval(35, 32, 17, 8, turn: -28), paint: .fill(white, 0.45)))
        case .cloud:
            parts.append(.init(path: oval(52, 32, 22, 8, turn: -10), paint: .fill(white, 0.45)))
            parts.append(.init(path: oval(28, 46, 9, 5, turn: -30), paint: .fill(white, 0.35)))
        case .onigiri:
            parts.append(.init(path: oval(42, 38, 9, 5, turn: -58), paint: .fill(white, 0.45)))
            // The nori.
            parts.append(.init(path: CGPath(roundedRect: CGRect(x: 35, y: 69, width: 30, height: 20),
                                            cornerWidth: 5, cornerHeight: 5, transform: nil),
                               paint: .gradient(ArtTint(top: 0x3E3470, bottom: 0x231B47))))
            parts.append(.init(path: shape { $0.move(to: p(39, 72)); $0.addLine(to: p(61, 72)) },
                               paint: .stroke(0x6E62B0, 1.4)))
        }
        return parts
    }

    /// The face, drawn about (50, 50) and moved to where `kind` has it.
    private static func face(_ kind: SpriteKind, _ mood: SpriteMood) -> [SpritePart] {
        let place = kind.face
        var move = CGAffineTransform(translationX: place.x, y: place.y)
            .scaledBy(x: place.scale, y: place.scale).translatedBy(x: -50, y: -50)
        func moved(_ part: SpritePart) -> SpritePart {
            var paint = part.paint
            if case let .stroke(hex, width) = paint { paint = .stroke(hex, width * place.scale) }
            return SpritePart(path: part.path.copy(using: &move) ?? part.path, paint: paint, role: part.role)
        }
        return (cheeks() + eyes(mood) + mouth(kind, mood)).map(moved)
    }

    private static func cheeks() -> [SpritePart] {
        [.init(path: oval(28, 60, 10, 5.5), paint: .fill(0xFF7AAA, 0.62)),
         .init(path: oval(72, 60, 10, 5.5), paint: .fill(0xFF7AAA, 0.62))]
    }

    private static func eyes(_ mood: SpriteMood) -> [SpritePart] {
        func open(_ dx: CGFloat, _ dy: CGFloat, _ w: CGFloat = 9.5, _ h: CGFloat = 16) -> [SpritePart] {
            [.init(path: pill(39 + dx, 47 + dy, w, h), paint: .fill(white, 1), role: .eyes),
             .init(path: pill(61 + dx, 47 + dy, w, h), paint: .fill(white, 1), role: .eyes)]
        }
        switch mood {
        case .calm: return open(0, 0)
        case .thinking: return open(2.5, -3, 9, 14)
        case .asking: return open(0, -1, 11.5, 17.5)
        case .worried:
            return open(0, 2, 9, 12) + [
                .init(path: line(p(32, 37), p(37, 34.5), p(44, 36.5)), paint: .stroke(white, 3)),
                .init(path: line(p(68, 37), p(63, 34.5), p(56, 36.5)), paint: .stroke(white, 3))]
        case .happy:
            return [.init(path: line(p(33, 50), p(39, 40), p(45, 50)), paint: .stroke(white, 4.6)),
                    .init(path: line(p(55, 50), p(61, 40), p(67, 50)), paint: .stroke(white, 4.6))]
        case .sleepy:
            return [.init(path: line(p(33, 47), p(39, 52), p(45, 47)), paint: .stroke(white, 4)),
                    .init(path: line(p(55, 47), p(61, 52), p(67, 47)), paint: .stroke(white, 4))]
        }
    }

    private static func mouth(_ kind: SpriteKind, _ mood: SpriteMood) -> [SpritePart] {
        switch mood {
        case .happy, .asking:
            let open = shape {
                $0.move(to: p(43.5, 58)); $0.addQuadCurve(to: p(56.5, 58), control: p(50, 59.5))
                $0.addQuadCurve(to: p(43.5, 58), control: p(50, 71)); $0.closeSubpath()
            }
            return [.init(path: open, paint: .fill(kind.shade, 1)),
                    .init(path: oval(50, 64.2, 6.5, 3.4), paint: .fill(0xFF8CA4, 1))]
        case .worried:
            return [.init(path: shape {
                $0.move(to: p(43, 63)); $0.addQuadCurve(to: p(48, 60), control: p(45.5, 59.5))
                $0.addQuadCurve(to: p(52, 60), control: p(50, 62)); $0.addQuadCurve(to: p(57, 63), control: p(54.5, 59.5))
            }, paint: .stroke(white, 3))]
        case .thinking: return [.init(path: oval(52.5, 61, 5.5, 5.5), paint: .stroke(white, 2.8))]
        case .sleepy: return [.init(path: oval(50, 61, 4.6, 5.4), paint: .fill(kind.shade, 0.9))]
        case .calm: return [.init(path: line(p(44.5, 58.5), p(50, 64), p(55.5, 58.5)), paint: .stroke(white, 3.2))]
        }
    }

    /// What the mood adds around it.
    private static func extras(_ kind: SpriteKind, _ mood: SpriteMood) -> [SpritePart] {
        let gold = ArtTint(top: 0xFFF0A0, bottom: 0xFFBE2E)
        switch mood {
        case .thinking:
            return [.init(path: oval(84, 26, 5, 5), paint: .gradient(kind.fur), role: .crown),
                    .init(path: oval(91, 16, 7.5, 7.5), paint: .gradient(kind.fur), role: .crown)]
        case .happy:
            return [.init(path: spark(88, 20, 7), paint: .gradient(gold), role: .crown),
                    .init(path: spark(12, 28, 4.5), paint: .gradient(gold), role: .crown)]
        case .worried:
            return [.init(path: shape {
                $0.move(to: p(84, 22)); $0.addCurve(to: p(84, 35), control1: p(90, 29), control2: p(90, 35))
                $0.addCurve(to: p(84, 22), control1: p(78, 35), control2: p(78, 29)); $0.closeSubpath()
            }, paint: .gradient(ArtTint(top: 0xD9F1FF, bottom: 0x7CC8FF)), role: .crown)]
        case .asking:
            // A little speech bubble with three dots.
            return [.init(path: shape {
                $0.addPath(CGPath(roundedRect: CGRect(x: 74, y: 6, width: 22, height: 15),
                                  cornerWidth: 7.5, cornerHeight: 7.5, transform: nil))
                $0.move(to: p(78, 19)); $0.addLine(to: p(75, 25)); $0.addLine(to: p(84, 20)); $0.closeSubpath()
            }, paint: .gradient(kind.fur), role: .crown)]
                + [79.5, 85, 90.5].map { .init(path: oval($0, 13.5, 3.2, 3.2), paint: .fill(white, 1), role: .crown) }
        case .sleepy:
            return [.init(path: shape {
                $0.move(to: p(80, 14)); $0.addLine(to: p(88, 14)); $0.addLine(to: p(80, 22)); $0.addLine(to: p(88, 22))
                $0.move(to: p(90, 6)); $0.addLine(to: p(95, 6)); $0.addLine(to: p(90, 11)); $0.addLine(to: p(95, 11))
            }, paint: .stroke(kind.shade, 2.2), role: .crown)]
        case .calm: return []
        }
    }

    private static func spark(_ x: CGFloat, _ y: CGFloat, _ r: CGFloat) -> CGPath {
        shape {
            $0.move(to: p(x, y - r))
            for end in [p(x + r, y), p(x, y + r), p(x - r, y), p(x, y - r)] { $0.addQuadCurve(to: end, control: p(x, y)) }
            $0.closeSubpath()
        }
    }

    /// The point eyes close about when they blink, 0…1.
    static func eyeAnchor(_ kind: SpriteKind) -> CGPoint {
        let place = kind.face
        return CGPoint(x: place.x / 100, y: (place.y - 3 * place.scale) / 100)
    }

    static func parts(_ kind: SpriteKind, _ mood: SpriteMood) -> [SpritePart] {
        let body = body(kind)
        return extras(kind, mood) + [
            // A soft contact shadow, then the body.
            .init(path: oval(50, 92, 50, 6), paint: .fill(0x000000, 0.12)),
            .init(path: body, paint: .gradient(kind.fur)),
        ] + finish(kind) + face(kind, mood)
    }
}

/// A sprite. `lively` lets it float, blink and sway (on the render server).
public struct Sprite: View {
    let kind: SpriteKind
    let mood: SpriteMood
    let size: CGFloat
    let lively: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(_ kind: SpriteKind, _ mood: SpriteMood = .calm, size: CGFloat, lively: Bool = false) {
        self.kind = kind
        self.mood = mood
        self.size = size
        self.lively = lively
    }

    public var body: some View {
        SpriteLayer(kind: kind, mood: mood, lively: lively && !reduceMotion)
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

private struct SpriteLayer: NSViewRepresentable {
    let kind: SpriteKind
    let mood: SpriteMood
    let lively: Bool
    func makeNSView(context: Context) -> SpriteView { SpriteView(frame: .zero) }
    func updateNSView(_ view: SpriteView, context: Context) { view.show(kind, mood, lively: lively) }
}

final class SpriteView: NSView {
    private let stage = CALayer()
    private var shown: (SpriteKind, SpriteMood, Bool)?
    private var moving: [SpritePart.Role: CALayer] = [:]

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        stage.bounds = CGRect(x: 0, y: 0, width: 100, height: 100)
        layer?.addSublayer(stage)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func show(_ kind: SpriteKind, _ mood: SpriteMood, lively: Bool) {
        if let shown, shown == (kind, mood, lively) { return }
        shown = (kind, mood, lively)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        stage.sublayers?.forEach { $0.removeFromSuperlayer() }
        moving = [:]
        // Painted in order; a run of parts with one role shares a layer.
        var current: (SpritePart.Role, CALayer)?
        for part in SpriteArt.parts(kind, mood) {
            if current?.0 != part.role {
                let group = CALayer()
                group.frame = stage.bounds
                // Eyes close about their middle, the ornament sways from the head.
                group.anchorPoint = part.role == .eyes ? SpriteArt.eyeAnchor(kind) : CGPoint(x: 0.5, y: 0.25)
                group.position = CGPoint(x: group.anchorPoint.x * 100, y: group.anchorPoint.y * 100)
                stage.addSublayer(group)
                if part.role != .body { moving[part.role] = group }
                current = (part.role, group)
            }
            current?.1.addSublayer(Self.layer(part))
        }
        CATransaction.commit()
        fitScale()
        animate()
    }

    private static func layer(_ part: SpritePart) -> CALayer {
        let shape = CAShapeLayer()
        shape.frame = CGRect(x: 0, y: 0, width: 100, height: 100)
        shape.path = part.path
        shape.lineCap = .round
        shape.lineJoin = .round
        switch part.paint {
        case let .fill(hex, alpha): shape.fillColor = ArtTint.cg(hex, alpha)
        case let .stroke(hex, width):
            shape.fillColor = nil
            shape.strokeColor = ArtTint.cg(hex)
            shape.lineWidth = width
        case let .gradient(tint):
            let box = part.path.boundingBoxOfPath
            let fill = CAGradientLayer()
            fill.frame = box
            fill.colors = tint.colors
            fill.startPoint = CGPoint(x: 0.25, y: 0)
            fill.endPoint = CGPoint(x: 0.75, y: 1)
            shape.frame = CGRect(x: -box.minX, y: -box.minY, width: 100, height: 100)
            fill.mask = shape
            return fill
        }
        return shape
    }

    override func layout() {
        super.layout()
        fitScale()
    }

    private func fitScale() {
        let size = min(bounds.width, bounds.height)
        guard size > 0 else { return }
        let scale = (window?.backingScaleFactor ?? 2) * max(1, size / 100)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        stage.position = CGPoint(x: bounds.midX, y: bounds.midY)
        stage.transform = CATransform3DMakeScale(size / 100, size / 100, 1)
        func sharpen(_ layer: CALayer) {
            layer.contentsScale = scale
            layer.sublayers?.forEach(sharpen)
            layer.mask.map(sharpen)
        }
        sharpen(stage)
        CATransaction.commit()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        fitScale()
        animate()
    }

    private func animate() {
        guard window != nil, shown?.2 == true else { return }
        let float = CABasicAnimation(keyPath: "position.y")
        float.byValue = -bounds.height * 0.05
        float.duration = 1.3
        float.autoreverses = true
        float.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        stage.add(forever(float), forKey: "float")
        if let crown = moving[.crown] {
            let sway = CABasicAnimation(keyPath: "transform.rotation.z")
            sway.fromValue = -0.07
            sway.toValue = 0.09
            sway.duration = 1.7
            sway.autoreverses = true
            sway.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            crown.add(forever(sway), forKey: "sway")
        }
        if let eyes = moving[.eyes] {
            let blink = CAKeyframeAnimation(keyPath: "transform.scale.y")
            blink.values = [1, 1, 0.08, 1, 1, 0.08, 1, 1]
            blink.keyTimes = [0, 0.46, 0.48, 0.50, 0.53, 0.55, 0.57, 1]
            blink.duration = 5.2
            eyes.add(forever(blink), forKey: "blink")
        }
    }

    private func forever(_ animation: CAAnimation) -> CAAnimation {
        animation.repeatCount = .infinity
        animation.isRemovedOnCompletion = false
        return animation
    }
}
