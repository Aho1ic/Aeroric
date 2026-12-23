import AppKit
import SwiftUI

/// 2026-12-09: 单人 / 讨论 as one capsule that flips over (top to bottom)
/// instead of a two-segment slider. The front is a plain 单人; the back, in
/// the discussion colours, says 讨论. Each click keeps turning the same way.
public struct FlipModeButton: View {
    @Binding var discussing: Bool
    /// Degrees turned so far; a multiple of 180 at rest.
    @State private var angle: Double
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isEnabled) private var isEnabled

    public init(discussing: Binding<Bool>) {
        _discussing = discussing
        _angle = State(initialValue: discussing.wrappedValue ? 180 : 0)
    }

    /// Settles with a small rock past the turn, like a card flipped by hand.
    static let flip = Animation.spring(response: 0.62, dampingFraction: 0.66)

    public var body: some View {
        Button(action: toggle) {
            FlipFaces(angle: angle, flat: reduceMotion, front: face(single: true), back: face(single: false))
        }
        .buttonStyle(.plain)
        .opacity(isEnabled ? 1 : 0.5)
        .help(discussing ? "讨论：几个 Agent 围绕一个话题轮流发言。点一下翻回单人" : "单人：一个 Agent 做这件事。点一下翻到讨论")
        .accessibilityElement()
        .accessibilityLabel("会话方式")
        .accessibilityValue(discussing ? "讨论" : "单人")
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { toggle() }
        .accessibilityIdentifier("new-session.mode")
        // Set from outside (a discussion prefilled): turn to match.
        .onChange(of: discussing) { _, value in
            guard (Int((angle / 180).rounded()) % 2 == 1) != value else { return }
            turn()
        }
    }

    private func toggle() {
        NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
        turn()
        discussing.toggle()
    }

    private func turn() {
        if reduceMotion {
            withAnimation(.easeInOut(duration: 0.2)) { angle += 180 }
        } else {
            withAnimation(Self.flip) { angle += 180 }
        }
    }

    private func face(single: Bool) -> some View {
        HStack(spacing: AeroricSpace.s) {
            Image(systemName: single ? "person.fill" : "person.2.fill")
                .font(.system(size: 11, weight: .semibold))
            Text(single ? "单人" : "讨论")
                .font(.system(size: AeroricType.secondary, weight: .semibold))
            Image(systemName: "arrow.up.arrow.down")
                .font(.system(size: 8, weight: .bold))
                .opacity(0.55)
        }
        .foregroundStyle(single ? AeroricColor.text : AeroricColor.onAccent)
        .padding(.horizontal, AeroricSpace.l)
        .frame(width: 92, height: 28)
        .background {
            let shape = Capsule(style: .continuous)
            if single {
                shape.fill(AeroricColor.layer2)
                    .overlay(shape.strokeBorder(AeroricColor.separator1, lineWidth: 1))
            } else {
                shape.fill(LinearGradient(colors: [AeroricHue.iris, AeroricHue.sky],
                                          startPoint: .topLeading, endPoint: .bottomTrailing))
                    .overlay(shape.strokeBorder(Color.white.opacity(0.25), lineWidth: 1))
                    .shadow(color: AeroricHue.iris.opacity(0.35), radius: 6, y: 2)
            }
        }
        .contentShape(Capsule(style: .continuous))
    }
}

/// Both faces of the capsule, turned `angle` degrees about the horizontal
/// axis. The face toward the viewer shows; the capsule dips a little and
/// casts a deeper shadow while it is on edge.
private struct FlipFaces<Front: View, Back: View>: View, @preconcurrency Animatable {
    var angle: Double
    let flat: Bool
    let front: Front
    let back: Back

    var animatableData: Double {
        get { angle }
        set { angle = newValue }
    }

    private var turned: Double {
        let r = angle.truncatingRemainder(dividingBy: 360)
        return r < 0 ? r + 360 : r
    }

    private var showsBack: Bool { turned > 90 && turned < 270 }

    var body: some View {
        // At rest it is drawn flat: the 3D layer leaves a faint box around it.
        if flat || abs(sin(angle * .pi / 180)) < 0.001 {
            ZStack {
                front.opacity(showsBack ? 0 : 1)
                back.opacity(showsBack ? 1 : 0)
            }
        } else {
            let edge = abs(sin(angle * .pi / 180))
            ZStack {
                front.opacity(showsBack ? 0 : 1)
                back
                    .rotation3DEffect(.degrees(180), axis: (x: 1, y: 0, z: 0))
                    .opacity(showsBack ? 1 : 0)
            }
            .rotation3DEffect(.degrees(angle), axis: (x: 1, y: 0, z: 0), anchor: .center, perspective: 0.55)
            .scaleEffect(1 - 0.1 * edge)
            .shadow(color: .black.opacity(0.22 * edge), radius: 8 * edge, y: 6 * edge)
        }
    }
}
