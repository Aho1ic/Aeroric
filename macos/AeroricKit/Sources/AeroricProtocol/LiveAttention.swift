import Foundation

/// M4 (2026-12-04): one thing waiting on the user, as the host's
/// `attention.list` reports it — the same list the phone gets.
public struct LiveAttentionItem: Equatable, Sendable, Identifiable {
    public var id: String
    /// `approval` `question` `acceptance` `review`.
    public var kind: String
    public var taskId: String
    public var summary: String
    public var atMs: UInt64
    public var requestId: String?
    public var delegation: LiveDelegationCard?
    public var review: LiveReviewCard?

    public init(id: String, kind: String, taskId: String, summary: String = "", atMs: UInt64 = 0,
                requestId: String? = nil, delegation: LiveDelegationCard? = nil, review: LiveReviewCard? = nil) {
        self.id = id
        self.kind = kind
        self.taskId = taskId
        self.summary = summary
        self.atMs = atMs
        self.requestId = requestId
        self.delegation = delegation
        self.review = review
    }

    public static func decode(_ value: JSONValue) -> LiveAttentionItem? {
        guard let f = value.objectValue, let id = f["id"]?.stringValue, let kind = f["kind"]?.stringValue,
              let task = f["taskId"]?.stringValue else { return nil }
        return LiveAttentionItem(id: id, kind: kind, taskId: task, summary: f["summary"]?.stringValue ?? "",
                                 atMs: f["atMs"]?.numberText.flatMap { UInt64($0) } ?? 0,
                                 requestId: f["requestId"]?.stringValue,
                                 delegation: f["delegation"].flatMap(LiveDelegationCard.decode),
                                 review: f["review"].flatMap(LiveReviewCard.decode))
    }
}
