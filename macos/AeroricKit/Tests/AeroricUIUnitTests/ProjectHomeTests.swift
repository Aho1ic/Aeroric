@testable import AeroricProtocol
@testable import AeroricUI
import XCTest

/// 项目首页 (2026-12-22).
@MainActor
final class ProjectHomeTests: XCTestCase {
    private final class Host: ProjectHomeActions {
        struct Refused: Error, CustomStringConvertible { var description: String { "断开了" } }
        var page = LiveProjectDeliverables()
        var fails = false
        var goals: [String?] = []
        var exported: [LiveDeliveredFile] = []

        func projectDeliverables(projectID: String) async throws -> LiveProjectDeliverables {
            if fails { throw Refused() }
            return page
        }

        func exportDeliverable(_ file: LiveDeliveredFile) async throws -> LiveArtifactExport {
            if fails { throw Refused() }
            exported.append(file)
            return LiveArtifactExport(artifactId: file.artifactId, version: file.version, path: "/tmp/\(file.name)", size: 1)
        }

        func setProjectGoal(projectID: String, goal: String?) async throws {
            if fails { throw Refused() }
            goals.append(goal)
        }
    }

    /// As the host answers `project.deliverables`.
    private let page = LiveProjectDeliverables.decode(.object(["sessions": .array([
        .object([
            "taskId": .string("t1"), "atMs": .number("1797900000000"), "moreFiles": .number("2"),
            "codeFiles": .number("16"), "otherFiles": .number("1"),
            "files": .array([
                .object(["taskId": .string("child"), "artifactId": .string("art-1"), "version": .number("2"),
                         "path": .string("docs/usage.md"), "kind": .string("document")]),
                .object(["taskId": .string("t1"), "artifactId": .string("art-2"), "version": .number("1"),
                         "path": .string("example.png"), "kind": .string("image")]),
            ]),
        ]),
        .object(["taskId": .string("t2"), "atMs": .number("1797800000000"), "files": .array([]),
                 "codeFiles": .number("3")]),
    ])]))

    func testARowNamesTheFilesWorthOpeningAndCountsTheRest() {
        let rows = page.sessions
        XCTAssertEqual(rows.map(\.taskId), ["t1", "t2"])
        XCTAssertEqual(rows[0].files.map { ProjectHomeText.file($0, among: rows[0].files) }, ["usage.md · 第 2 版", "example.png"])
        XCTAssertEqual(rows[0].files.first?.taskId, "child", "opened from the session that made it")
        XCTAssertEqual(ProjectHomeText.rest(rows[0]), "等 4 个文件 · 改了 16 个代码文件、1 个其他文件")
        XCTAssertEqual(ProjectHomeText.rest(rows[1]), "改了 3 个代码文件")
        XCTAssertNil(ProjectHomeText.rest(LiveSessionDeliverables(taskId: "t", files: rows[0].files)))
    }

    /// As `openhongguo` showed it: three README.md side by side.
    func testFilesOfOneNameAreToldApartByTheirFolders() {
        func file(_ path: String, _ version: Int = 1) -> LiveDeliveredFile {
            LiveDeliveredFile(taskId: "t", artifactId: path, version: version, path: path, kind: "document")
        }
        let row = [file("README.md"), file("bindings/node/README.md", 2), file("bindings/flutter/README.md"),
                   file("docs/development.md")]
        XCTAssertEqual(row.map { ProjectHomeText.file($0, among: row) },
                       ["README.md", "node/README.md · 第 2 版", "flutter/README.md", "development.md"])
        let deep = [file("a/x/README.md"), file("b/x/README.md")]
        XCTAssertEqual(deep.map { ProjectHomeText.file($0, among: deep) }, ["a/x/README.md", "b/x/README.md"])
    }

    func testAFailedReadKeepsWhatIsShownAndAFileOpensWhole() async {
        let host = Host()
        host.page = page
        let store = ProjectHomeStore(projectID: "p", actions: host)
        XCTAssertFalse(store.loaded)
        await store.load()
        XCTAssertTrue(store.loaded)
        XCTAssertEqual(store.sessions.count, 2)

        await store.open(store.sessions[0].files[0])
        XCTAssertEqual(host.exported.map(\.taskId), ["child"])
        XCTAssertEqual(store.previewURL?.lastPathComponent, "usage.md")

        host.fails = true
        await store.load()
        XCTAssertEqual(store.sessions.count, 2)
        XCTAssertEqual(store.errorText, "读取成果失败：断开了")
        host.fails = false
        await store.load()
        XCTAssertNil(store.errorText)
    }

    func testTheGoalIsTrimmedBoundedAndClearedWithNothing() async {
        let host = Host()
        let store = ProjectHomeStore(projectID: "p", actions: host)
        let saved = await store.saveGoal("  五分钟能跑起来\n", was: nil)
        XCTAssertTrue(saved)
        let same = await store.saveGoal("五分钟能跑起来", was: "五分钟能跑起来")
        XCTAssertTrue(same, "nothing to send")
        let cleared = await store.saveGoal(" ", was: "五分钟能跑起来")
        XCTAssertTrue(cleared)
        XCTAssertEqual(host.goals, ["五分钟能跑起来", nil])

        let long = await store.saveGoal(String(repeating: "字", count: 201), was: nil)
        XCTAssertFalse(long, "the editor stays open")
        XCTAssertEqual(store.goalError, "最多 200 个字，现在是 201 个")
        host.fails = true
        let lost = await store.saveGoal("新的", was: nil)
        XCTAssertFalse(lost)
        XCTAssertEqual(store.goalError, "没保存下来：断开了")
        XCTAssertEqual(host.goals.count, 2)
    }

    func testAProjectsOwnRowIsItsHome() {
        XCTAssertEqual(SessionNavigation.projectID("0B1C-uuid"), "0B1C-uuid")
        for other in [nil, "", SessionNavigation.globalDraft, SessionNavigation.allTasks,
                      SessionNavigation.draft(projectID: "p"), SessionNavigation.task("t"),
                      SessionNavigation.imported("i")] {
            XCTAssertNil(SessionNavigation.projectID(other), other ?? "nil")
        }
    }

    /// Arriving shows the sessions; clicking the open one folds and unfolds.
    func testAClickOnTheNameUnfoldsThenFolds() {
        XCTAssertTrue(ProjectRowClick.unfolds(selected: false, expanded: false))
        XCTAssertTrue(ProjectRowClick.unfolds(selected: false, expanded: true))
        XCTAssertFalse(ProjectRowClick.unfolds(selected: true, expanded: true))
        XCTAssertTrue(ProjectRowClick.unfolds(selected: true, expanded: false))
    }

    /// The home shows 任务's own rows for the project, empty lanes left out.
    func testTheHomeShowsTheTaskPagesRowsForItsProject() {
        func task(_ id: String, _ status: String, _ project: String) -> TaskStore.TaskEntry {
            TaskStore.TaskEntry(id: id, projectID: project, title: id, status: status)
        }
        let tasks = [task("a", "running", "p"), task("b", "running", "q"), task("c", "done", "p")]
        let lanes = WorkBoard.lanes(tasks: tasks, attention: [], todos: [], projectID: "p")
        let embed = WorkBoardView.Embed(projectID: "p") { _ in }
        let shown = WorkBoardView.embeddedLanes(lanes, embed)
        XCTAssertEqual(shown.map(\.id), [.active], "nothing needs you: no such part; 已完成 is not this page's")
        XCTAssertEqual(shown[0].items.map(\.id), ["task.a"])
    }

    func testThePathIsShortAndARemoteOneSaysWhere() {
        let local = ProjectHomeFacts(id: "p", name: "x", path: NSHomeDirectory() + "/Projects/stats")
        XCTAssertEqual(ProjectHomeText.path(local), "~/Projects/stats")
        let remote = ProjectHomeFacts(id: "p", name: "x", path: "ssh://c1/srv/app", remote: "远程项目 · box · /srv/app")
        XCTAssertEqual(ProjectHomeText.path(remote), "远程项目 · box · /srv/app")
    }
}
