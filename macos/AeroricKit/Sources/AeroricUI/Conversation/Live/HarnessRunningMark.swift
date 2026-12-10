import SwiftUI

/// 2026-12-10 (user): the mark at the head of a moving work line, made from
/// the session's harness logo. The logo breathes in the middle; a comet —
/// a bright head on a fading tail, in the accent — circles it; a faint
/// track shows the circle it runs on. Reduce Motion keeps the logo and a
/// still, full ring.
struct HarnessRunningMark: View {
    let agent: String?
    var size: CGFloat = 18
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// One lap of the comet, and one breath of the logo.
    static let lap: Double = 1.1
    static let breath: Double = 1.6

    /// Where the comet is and how big the logo is at `time` (pure; tested).
    static func pose(at time: Double) -> (angle: Double, scale: Double) {
        let lap = time.truncatingRemainder(dividingBy: Self.lap) / Self.lap
        let breath = (sin(time / Self.breath * 2 * .pi) + 1) / 2
        return (lap * 360, 0.86 + 0.14 * breath)
    }

    var body: some View {
        let line = max(1.4, size * 0.09)
        Group {
            if reduceMotion {
                face(angle: 0, scale: 1, still: true, line: line)
            } else {
                TimelineView(.animation) { context in
                    let pose = Self.pose(at: context.date.timeIntervalSinceReferenceDate)
                    face(angle: pose.angle, scale: pose.scale, still: false, line: line)
                }
            }
        }
        .frame(width: size, height: size)
        .accessibilityElement()
        .accessibilityLabel("运行中")
    }

    private func face(angle: Double, scale: Double, still: Bool, line: CGFloat) -> some View {
        ZStack {
            Circle()
                .stroke(AeroricColor.accent.opacity(0.14), lineWidth: line)
            Circle()
                .trim(from: 0, to: still ? 1 : 0.72)
                .stroke(AngularGradient(colors: still ? [AeroricColor.accent.opacity(0.6)]
                                            : [AeroricColor.accent.opacity(0), AeroricColor.accent],
                                        center: .center, startAngle: .degrees(0), endAngle: .degrees(0.72 * 360)),
                        style: StrokeStyle(lineWidth: line, lineCap: .round))
                .rotationEffect(.degrees(angle - 90))
            HarnessLogo(harness: nil, agent: agent, size: size * 0.56)
                .scaleEffect(scale)
                .shadow(color: AeroricColor.accent.opacity(still ? 0 : 0.35 * scale), radius: 3)
        }
        .padding(line / 2)
    }
}
