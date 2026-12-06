// Aeroric Computer Use（桌面操作 v1 的 helper App，笔记 `2026-12-05-desktop-use-v1`）。
//
// 系统的辅助功能、屏幕录制授权记在这个 App 名下（bundle id com.aeroric.computeruse，构建机上的
// 固定证书签名，主 App 重建不影响授权）。它只做三件事：
//   1. 按任务直接拉起 cua-driver（嵌入模式，driver 留在本 App 的负责进程链里，沿用本 App 的授权）；
//   2. 报告环境：前台 App、是否锁屏、两项授权、自己的签名是不是固定证书；
//   3. 菜单栏图标显示“正在操作 X”，带“停止全部”。
// 宿主经 `<data>/computer/helper.sock` 连进来，第一条消息带 `<data>/computer/helper.token` 里的令牌。
// 本 App 从不激活自己（LSUIElement），不弹系统授权框，不操作任何 App。
import AeroricComputerUseKit
import AppKit
import ApplicationServices
import CoreGraphics
import Foundation
import Security

let hostBundleId = Bundle.main.bundleIdentifier ?? "com.aeroric.computeruse"

/// 宿主启动时用 `--args --data-dir <dir>` 传进来；没传就用默认数据目录。
let dataDir: URL = {
    let args = CommandLine.arguments
    if let i = args.firstIndex(of: "--data-dir"), i + 1 < args.count {
        return URL(fileURLWithPath: args[i + 1], isDirectory: true)
    }
    return FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent("Library/Application Support/com.aeroric.native.dev", isDirectory: true)
}()
let computerDir = dataDir.appendingPathComponent("computer", isDirectory: true)
/// 控制套接字：宿主用 `--control-socket` 传进来（放每用户临时目录，Unix 套接字路径上限 104 字节）。
let socketPath: String = {
    let args = CommandLine.arguments
    if let i = args.firstIndex(of: "--control-socket"), i + 1 < args.count { return args[i + 1] }
    return (NSTemporaryDirectory() as NSString).appendingPathComponent("aeroric-cu/helper.sock")
}()
let tokenPath = computerDir.appendingPathComponent("helper.token").path
let driverURL = Bundle.main.url(forAuxiliaryExecutable: "cua-driver")

func log(_ s: String) {
    let line = "\(ISO8601DateFormatter().string(from: Date())) \(s)\n"
    let url = computerDir.appendingPathComponent("helper.log")
    if let h = try? FileHandle(forWritingTo: url) {
        h.seekToEndOfFile()
        h.write(Data(line.utf8))
        try? h.close()
    } else {
        try? line.write(to: url, atomically: true, encoding: .utf8)
    }
}

/// 自己是不是 ad-hoc 签名（ad-hoc 时授权在下次重建后会失效）。
func stableSignature() -> Bool {
    var code: SecCode?
    guard SecCodeCopySelf([], &code) == errSecSuccess, let code else { return false }
    var staticCode: SecStaticCode?
    guard SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess, let staticCode else { return false }
    var info: CFDictionary?
    guard SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
          let dict = info as? [String: Any] else { return false }
    let flags = (dict[kSecCodeInfoFlags as String] as? NSNumber)?.uint32Value ?? 0
    let adhoc: UInt32 = 0x0002 // kSecCodeSignatureAdhoc
    return flags & adhoc == 0 && dict[kSecCodeInfoCertificates as String] != nil
}

func screenLocked() -> Bool {
    guard let dict = CGSessionCopyCurrentDictionary() as? [String: Any] else { return false }
    return (dict["CGSSessionScreenIsLocked"] as? Bool) ?? false
}

func frontBundleId() -> String? {
    if Thread.isMainThread { return NSWorkspace.shared.frontmostApplication?.bundleIdentifier }
    return DispatchQueue.main.sync { NSWorkspace.shared.frontmostApplication?.bundleIdentifier }
}

func envReply() -> HelperReply {
    var r = HelperReply(ok: true)
    r.bundleId = hostBundleId
    r.front = frontBundleId()
    r.locked = screenLocked()
    r.accessibility = AXIsProcessTrusted()
    r.screenRecording = CGPreflightScreenCaptureAccess()
    r.stableSignature = stableSignature()
    r.driverPresent = driverURL.map { FileManager.default.isExecutableFile(atPath: $0.path) } ?? false
    return r
}

/// 按任务管 cua-driver 进程。
final class Drivers: @unchecked Sendable {
    private let lock = NSLock()
    private var running: [String: Process] = [:]

    func start(task: String, manifest: String, socket: String, foreground: Bool, overlay: Bool) -> HelperReply {
        guard let driverURL, FileManager.default.isExecutableFile(atPath: driverURL.path) else {
            return .failure("包里没有 cua-driver，桌面操作不可用")
        }
        let key = foreground ? task + "#foreground" : task
        stop(key: key)
        let fm = FileManager.default
        let pidText = try? String(contentsOfFile: socket + ".pid", encoding: .utf8)
        if DriverLaunch.socketIsStale(socketExists: fm.fileExists(atPath: socket), pidFileText: pidText,
                                      isAlive: { kill($0, 0) == 0 }) {
            try? fm.removeItem(atPath: socket)
            log("removed stale socket \(socket)")
        }
        let home = computerDir.appendingPathComponent("driver-home", isDirectory: true)
        try? fm.createDirectory(at: home, withIntermediateDirectories: true)
        let p = Process()
        p.executableURL = driverURL
        p.arguments = DriverLaunch.arguments(socket: socket, manifest: manifest, hostBundleId: hostBundleId, overlay: overlay)
        p.environment = DriverLaunch.environment(base: ProcessInfo.processInfo.environment, home: home.path,
                                                 hostBundleId: hostBundleId)
        let out = computerDir.appendingPathComponent("driver.log")
        if !fm.fileExists(atPath: out.path) { fm.createFile(atPath: out.path, contents: nil) }
        if let h = try? FileHandle(forWritingTo: out) {
            h.seekToEndOfFile()
            p.standardOutput = h
            p.standardError = h
        }
        p.terminationHandler = { proc in log("driver \(key) exited status=\(proc.terminationStatus)") }
        do {
            try p.run()
        } catch {
            return .failure("cua-driver 起不来：\(error.localizedDescription)")
        }
        lock.lock(); running[key] = p; lock.unlock()
        // 等套接字出现（最多 10 秒）。
        for _ in 0..<100 {
            if fm.fileExists(atPath: socket) { break }
            if !p.isRunning { return .failure("cua-driver 启动后马上退出了（见 driver.log）") }
            Thread.sleep(forTimeInterval: 0.1)
        }
        guard fm.fileExists(atPath: socket) else {
            stop(key: key)
            return .failure("cua-driver 10 秒内没有就绪")
        }
        log("driver \(key) started pid=\(p.processIdentifier)")
        var r = HelperReply(ok: true)
        r.pid = p.processIdentifier
        return r
    }

    func stop(task: String) {
        stop(key: task)
        stop(key: task + "#foreground")
    }

    private func stop(key: String) {
        lock.lock(); let p = running.removeValue(forKey: key); lock.unlock()
        guard let p, p.isRunning else { return }
        p.terminate()
        p.waitUntilExit()
    }

    func stopAll() {
        lock.lock(); let keys = Array(running.keys); lock.unlock()
        keys.forEach { stop(key: $0) }
    }

    var count: Int {
        lock.lock(); defer { lock.unlock() }
        return running.values.filter(\.isRunning).count
    }
}

let drivers = Drivers()

/// 控制套接字：每条连接一个线程，按行读请求、按行写回答。
final class ControlServer: @unchecked Sendable {
    private var fd: Int32 = -1

    func start() throws {
        try? FileManager.default.createDirectory(at: computerDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(atPath: (socketPath as NSString).deletingLastPathComponent,
                                                 withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
        unlink(socketPath)
        fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(.EIO) }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(socketPath.utf8CString)
        guard bytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else { throw POSIXError(.ENAMETOOLONG) }
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            for (i, b) in bytes.enumerated() { raw[i] = UInt8(bitPattern: b) }
        }
        let size = socklen_t(MemoryLayout<sockaddr_un>.size)
        let bound = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, size) }
        }
        guard bound == 0 else { throw POSIXError(.EADDRINUSE) }
        chmod(socketPath, 0o600)
        guard listen(fd, 8) == 0 else { throw POSIXError(.EIO) }
        Thread.detachNewThread { [self] in acceptLoop() }
    }

    private func acceptLoop() {
        while true {
            let client = accept(fd, nil, nil)
            if client < 0 { continue }
            Thread.detachNewThread { [self] in serve(client) }
        }
    }

    private func serve(_ client: Int32) {
        let conn = FileHandle(fileDescriptor: client, closeOnDealloc: true)
        var buffer = Data()
        var authed = false
        let expected = (try? String(contentsOfFile: tokenPath, encoding: .utf8))?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        while true {
            let chunk = conn.availableData
            if chunk.isEmpty { return }
            buffer.append(chunk)
            while let nl = buffer.firstIndex(of: 0x0A) {
                let line = buffer[buffer.startIndex..<nl]
                buffer.removeSubrange(buffer.startIndex...nl)
                let reply: HelperReply
                if let request = try? JSONDecoder().decode(HelperRequest.self, from: line) {
                    if case let .hello(token) = request {
                        authed = !expected.isEmpty && token == expected
                        reply = authed ? envReply() : .failure("令牌不对")
                    } else if !authed {
                        reply = .failure("先发 hello")
                    } else {
                        reply = respond(request)
                    }
                } else {
                    reply = .failure("看不懂的请求")
                }
                var data = (try? JSONEncoder().encode(reply)) ?? Data("{\"ok\":false}".utf8)
                data.append(0x0A)
                conn.write(data)
                if !authed { return }
            }
        }
    }

    private func respond(_ request: HelperRequest) -> HelperReply {
        switch request {
        case .hello: return envReply()
        case .env: return envReply()
        case let .start(task, manifest, socket, foreground, overlay):
            return drivers.start(task: task, manifest: manifest, socket: socket, foreground: foreground, overlay: overlay)
        case let .stop(task):
            drivers.stop(task: task)
            return HelperReply(ok: true)
        case let .status(label):
            Task { @MainActor in menu.update(label) }
            return HelperReply(ok: true)
        case .shutdown:
            DispatchQueue.main.async { NSApp.terminate(nil) }
            return HelperReply(ok: true)
        }
    }
}

/// 菜单栏图标：空闲时只是图标；在操作时显示“正在操作 X”。AppKit 对象只在主线程上碰。
@MainActor
final class Menu: NSObject {
    private var item: NSStatusItem?
    private let line = NSMenuItem(title: "Aeroric 桌面操作：空闲", action: nil, keyEquivalent: "")

    func install() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.button?.image = NSImage(systemSymbolName: "cursorarrow.motionlines", accessibilityDescription: "Aeroric 桌面操作")
        let menu = NSMenu()
        menu.addItem(line)
        menu.addItem(.separator())
        let stop = NSMenuItem(title: "停止全部", action: #selector(stopAll), keyEquivalent: "")
        stop.target = self
        menu.addItem(stop)
        item.menu = menu
        self.item = item
    }

    func update(_ label: String) {
        line.title = label.isEmpty ? "Aeroric 桌面操作：空闲" : label
        item?.button?.title = label.isEmpty ? "" : " " + label
    }

    @objc func stopAll() {
        drivers.stopAll()
        update("")
        log("user stopped all drivers from the menu bar")
    }
}

let menu = Menu()

final class Delegate: NSObject, NSApplicationDelegate {
    let server = ControlServer()

    func applicationDidFinishLaunching(_ note: Notification) {
        menu.install()
        do {
            try server.start()
            log("helper started; driver=\(driverURL?.path ?? "missing") stable=\(stableSignature()) ax=\(AXIsProcessTrusted()) sr=\(CGPreflightScreenCaptureAccess())")
        } catch {
            log("control socket failed: \(error)")
            NSApp.terminate(nil)
        }
    }

    func applicationWillTerminate(_ note: Notification) {
        drivers.stopAll()
        unlink(socketPath)
        log("helper stopped")
    }
}

signal(SIGTERM, SIG_IGN)
let termSource = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
termSource.setEventHandler { NSApp.terminate(nil) }
termSource.resume()

let app = NSApplication.shared
let delegate = Delegate()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
