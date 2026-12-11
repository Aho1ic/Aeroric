import XCTest

@testable import AeroricComputerUseKit

/// 桌面操作 v1：宿主和 helper 的控制协议、cua-driver 的启动参数。
final class HelperProtocolTests: XCTestCase {
    func testRequestsRoundTripWithTheWireNamesTheHostSends() throws {
        let start = try JSONDecoder().decode(HelperRequest.self, from: Data(#"""
        {"op":"start","task":"t1","manifest":"/m.yaml","socket":"/s.sock","foreground":false}
        """#.utf8))
        XCTAssertEqual(start, .start(task: "t1", manifest: "/m.yaml", socket: "/s.sock", foreground: false, overlay: true))
        for request: HelperRequest in [.hello(token: "abc"), .env, .stop(task: "t"), .status(label: "正在操作 文本编辑"), .shutdown, start] {
            let data = try JSONEncoder().encode(request)
            XCTAssertEqual(try JSONDecoder().decode(HelperRequest.self, from: data), request)
        }
        XCTAssertThrowsError(try JSONDecoder().decode(HelperRequest.self, from: Data(#"{"op":"exec"}"#.utf8)))
    }

    func testTheDriverIsBoundedEmbeddedAndNeverPrompts() {
        let args = DriverLaunch.arguments(socket: "/d/t.sock", manifest: "/d/t.yaml", hostBundleId: "com.aeroric.computeruse", overlay: true)
        XCTAssertEqual(args.first, "serve")
        XCTAssertTrue(args.contains("--embedded"))
        XCTAssertEqual(args[args.firstIndex(of: "--permission-mode")! + 1], "bounded")
        XCTAssertTrue(args.contains("--approve-capability-manifest"))
        XCTAssertTrue(args.contains("--no-automation-prompts"))
        XCTAssertFalse(args.contains("--no-overlay"))
        XCTAssertEqual(args.firstIndex(of: "--glide-ms").map { args[$0 + 1] }, "80")
        XCTAssertEqual(args.firstIndex(of: "--dwell-ms").map { args[$0 + 1] }, "30")
        XCTAssertTrue(DriverLaunch.arguments(socket: "s", manifest: "m", hostBundleId: "b", overlay: false).contains("--no-overlay"))
    }

    func testTelemetryAndUpdateChecksAreAlwaysOff() {
        let env = DriverLaunch.environment(base: ["CUA_TELEMETRY": "1", "PATH": "/usr/bin"], home: "/data/computer/driver-home",
                                           hostBundleId: "com.aeroric.computeruse")
        XCTAssertEqual(env["DO_NOT_TRACK"], "1")
        XCTAssertEqual(env["CUA_TELEMETRY"], "0")
        XCTAssertEqual(env["CUA_TELEMETRY_DISABLED"], "1")
        XCTAssertEqual(env["CUA_DRIVER_RS_UPDATE_CHECK"], "0")
        XCTAssertEqual(env["CUA_DRIVER_EMBEDDED"], "1")
        XCTAssertEqual(env["CUA_DRIVER_RS_HOME"], "/data/computer/driver-home")
        XCTAssertEqual(env["PATH"], "/usr/bin")
    }

    func testALeftoverSocketIsRemovedOnlyWhenItsDriverIsGone() {
        XCTAssertFalse(DriverLaunch.socketIsStale(socketExists: false, pidFileText: nil, isAlive: { _ in true }))
        XCTAssertTrue(DriverLaunch.socketIsStale(socketExists: true, pidFileText: nil, isAlive: { _ in true }))
        XCTAssertTrue(DriverLaunch.socketIsStale(socketExists: true, pidFileText: "123\n", isAlive: { _ in false }))
        XCTAssertFalse(DriverLaunch.socketIsStale(socketExists: true, pidFileText: "123", isAlive: { $0 == 123 }))
    }
}
