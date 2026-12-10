import AeroricProtocol
@testable import AeroricUI
import XCTest

/// 2026-12-10: 任务、需要我处理 and 待办 on one page — which lane each thing
/// sits in, and that nothing is listed twice.
final class WorkBoardTests: XCTestCase {
    private let now: UInt64 = 10 * AttentionQueue.recentWindowMs

    private func task(_ id: String, _ status: String, project: String = "p", at: UInt64? = nil,
                      archived: Bool = false) -> TaskStore.TaskEntry {
        TaskStore.TaskEntry(id: id, projectID: project, title: id, status: status, agent: "codex",
                            createdAtMs: at ?? now, updatedAtMs: at ?? now, archived: archived, starred: false)
    }

    private func todo(_ id: String, _ state: String, progress: String? = nil, task: String? = nil,
                      project: String = "p", at: UInt64 = 0) -> LiveTodo {
        LiveTodo(id: id, projectId: project, title: "todo-\(id)", state: state,
                 assignments: task.map { [LiveTodoAssignment(taskId: $0, agent: "codex")] } ?? [],
                 updatedMs: at, progress: progress)
    }

    private func ids(_ lanes: [WorkBoard.Lane], _ lane: WorkLane) -> [String] {
        lanes.first { $0.id == lane }?.items.map(\.id) ?? []
    }

    func testEachThingSitsInOneLane() {
        let tasks = [
            task("wait", "input_required"), task("run", "running"), task("fin", "done"),
            task("cut", "interrupted"), task("old", "done", archived: true),
            task("t-run", "running"), task("t-rev", "done"), task("t-done", "done"),
        ]
        let todos = [
            todo("idea", "proposed"), todo("plan", "open"),
            todo("a", "assigned", progress: "running", task: "t-run"),
            todo("b", "assigned", progress: "review", task: "t-rev"),
            todo("c", "done", task: "t-done"),
        ]
        let attention = AttentionQueue.items(tasks, nowMs: now)
        let lanes = WorkBoard.lanes(tasks: tasks, attention: attention, todos: todos)
        XCTAssertEqual(Set(ids(lanes, .needsYou)), ["attention.wait", "todo.idea", "todo.b"])
        XCTAssertEqual(Set(ids(lanes, .active)), ["todo.a", "task.run"], "a todo's session is its todo")
        XCTAssertEqual(ids(lanes, .queued), ["todo.plan"])
        XCTAssertEqual(Set(ids(lanes, .done)), ["task.fin", "task.cut", "todo.c"],
                       "a cut the person made is done, not theirs to handle; archived ones are gone")
        let all = lanes.flatMap(\.items).map(\.id)
        XCTAssertEqual(all.count, Set(all).count)
    }

    func testASessionWaitingForItsTodoIsOneRow() {
        let tasks = [task("s", "input_required")]
        let todos = [todo("x", "assigned", progress: "waiting", task: "s")]
        let lanes = WorkBoard.lanes(tasks: tasks, attention: AttentionQueue.items(tasks, nowMs: now), todos: todos)
        XCTAssertEqual(ids(lanes, .needsYou), ["attention.s"])
        XCTAssertEqual(lanes[0].items.first?.title, "todo-x", "the row carries the todo's name")
        XCTAssertEqual(lanes[0].items.first?.todo?.id, "x")
        XCTAssertTrue(ids(lanes, .active).isEmpty)
    }

    func testAFailedHandOutOffersToHandItOutAgain() {
        let tasks = [task("s", "failed")]
        let todos = [todo("x", "assigned", progress: "failed", task: "s")]
        let lanes = WorkBoard.lanes(tasks: tasks, attention: AttentionQueue.items(tasks, nowMs: now), todos: todos)
        XCTAssertEqual(ids(lanes, .needsYou), ["attention.s"])
        let actions = WorkBoard.actions(lanes[0].items[0])
        XCTAssertEqual(actions.visible.map(\.kind), [.redo])
        XCTAssertEqual(actions.visible.first?.style, .primary)
        XCTAssertEqual(actions.visible.first?.identifier, "todo.redo.x")
    }

    func testFilterAndProjectKeepTheMatchingOnes() {
        let tasks = [task("登录页", "running", project: "a"), task("缓存", "running", project: "b")]
        let dreams = [AttentionQueue.DreamRow(projectID: nil, count: 2, kind: "memory", atMs: now)]
        let lanes = WorkBoard.lanes(tasks: tasks, attention: [], dreams: dreams, todos: [], projectID: "a")
        XCTAssertEqual(ids(lanes, .active), ["task.登录页"])
        XCTAssertTrue(ids(lanes, .needsYou).isEmpty, "global memory rows leave with a project chosen")
        let found = WorkBoard.lanes(tasks: tasks, attention: [], todos: [], query: "缓存")
        XCTAssertEqual(ids(found, .active), ["task.缓存"])
    }

    func testEachRowKeepsOnePrimaryAction() {
        let cases: [WorkItem] = [
            .todo(todo("1", "proposed"), task: nil),
            .todo(todo("2", "open"), task: nil),
            .todo(todo("3", "assigned", progress: "review", task: "s"), task: nil),
            .todo(todo("4", "assigned", progress: "notRun", task: "s"), task: nil),
            .todo(todo("5", "assigned", progress: "running", task: "s"), task: nil),
            .todo(todo("6", "done", task: "s"), task: nil),
            .task(task("r", "running")),
        ]
        for item in cases {
            let actions = WorkBoard.actions(item)
            XCTAssertLessThanOrEqual(actions.visible.filter { $0.style == .primary }.count, 1, item.id)
            XCTAssertLessThanOrEqual(actions.visible.count, 2, item.id)
            let ids = (actions.visible + actions.more).map(\.identifier)
            XCTAssertEqual(ids.count, Set(ids).count, item.id)
        }
        XCTAssertEqual(WorkBoard.actions(cases[0]).visible.map(\.identifier), ["todo.drop.1", "todo.take.1"])
        XCTAssertEqual(WorkBoard.actions(cases[2]).visible.map(\.kind), [.openSession, .accept])
        XCTAssertEqual(WorkBoard.actions(cases[1]).visible.last?.identifier, "todo.assign.2")
        XCTAssertEqual(WorkBoard.actions(cases[6]).visible.map(\.kind), [.stop])
    }

    func testARestartCutOffersToContinue() {
        var cut = task("c", "interrupted")
        cut.restartCut = true
        let item = WorkItem.attention(AttentionQueue.items([cut], nowMs: now)[0], todo: nil)
        XCTAssertEqual(WorkBoard.actions(item).visible.map(\.identifier), ["attention.continue.c"])
        XCTAssertEqual(WorkBoard.status(item).tone, .danger)
    }

    func testTheBadgeCountsWhatNeedsYou() {
        let tasks = [task("w", "input_required"), task("r", "running")]
        let lanes = WorkBoard.lanes(tasks: tasks, attention: AttentionQueue.items(tasks, nowMs: now),
                                    todos: [todo("i", "proposed")])
        XCTAssertEqual(WorkBoard.badge(lanes), 2)
    }

    /// Review 1210c: a session the host made but never started showed "todo"
    /// in 进行中 with a stop button.
    func testANeverStartedSessionWaitsInTheQueueWithNothingToStop() {
        let tasks = [task("d", "todo"), task("r", "running")]
        let lanes = WorkBoard.lanes(tasks: tasks, attention: [], todos: [])
        XCTAssertEqual(ids(lanes, .queued), ["task.d"])
        XCTAssertEqual(ids(lanes, .active), ["task.r"])
        let item = WorkItem.task(tasks[0])
        XCTAssertEqual(WorkBoard.status(item).text, "未开始")
        XCTAssertTrue(WorkBoard.actions(item).visible.isEmpty)
    }

    /// Review 1210c: four lanes share the window; one lane alone is not a strip.
    func testLanesShareTheWindow() {
        let four = WorkBoardView.laneWidth(available: 1300, lanes: 4)
        XCTAssertLessThanOrEqual(four * 4 + AeroricSpace.l * 3 + AeroricSpace.xl * 2, 1300.5)
        XCTAssertEqual(WorkBoardView.laneWidth(available: 800, lanes: 4), WorkLook.laneMinWidth, "narrow: scroll")
        XCTAssertEqual(WorkBoardView.laneWidth(available: 3000, lanes: 4), WorkLook.laneMaxWidth)
        XCTAssertEqual(WorkBoardView.laneWidth(available: 1300, lanes: 1), 640)
    }

    /// Review 1210d: a todo that just finished landed after every old row of
    /// 要你处理; now waiting comes first, then the newest.
    func testWhatNeedsYouIsWaitingFirstThenNewest() {
        let old = now - 1_000_000
        let tasks = [task("w", "input_required", at: old), task("f", "failed", at: now - 500_000),
                     task("t", "done", at: now)]
        let todos = [todo("r", "assigned", progress: "review", task: "t", at: now)]
        let lanes = WorkBoard.lanes(tasks: tasks, attention: AttentionQueue.items(tasks, nowMs: now), todos: todos)
        XCTAssertEqual(ids(lanes, .needsYou), ["attention.w", "todo.r", "attention.f"])
    }
}
