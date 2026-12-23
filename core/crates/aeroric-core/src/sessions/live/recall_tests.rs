use super::*;
use aeroric_protocol::wiki::WikiPageKind;

fn page(slug: &str, title: &str) -> WikiPageSummary {
    WikiPageSummary {
        slug: slug.into(),
        kind: WikiPageKind::Module,
        title: title.into(),
        status: None,
        category: None,
        revision: 1,
        edited: 0,
    }
}

fn worth(text: &str) -> Vec<(String, usize)> {
    let mut all: Vec<_> = terms(text).into_iter().collect();
    all.sort();
    all
}

fn list(of: &[(&str, usize)]) -> Vec<(String, usize)> {
    let mut all: Vec<_> = of.iter().map(|(t, n)| (t.to_string(), *n)).collect();
    all.sort();
    all
}

/// Names are worth more than words, words in a row more than one; glue
/// characters and common English make no terms.
#[test]
fn terms_are_words_phrases_and_names() {
    assert_eq!(
        worth("帮我看看 dbx-ref.txt 里的版本"),
        list(&[("dbx-ref.txt", 3), ("版本", 1)])
    );
    assert_eq!(
        worth("输入框"),
        list(&[("输入", 1), ("入框", 1), ("输入框", 1)])
    );
    assert_eq!(
        worth("Use Computer Use, then run it."),
        list(&[("computer", 1), ("use computer", 2), ("computer use", 2),])
    );
    // A stop, a comma or a Chinese word between them breaks the pair; a
    // number is not a name.
    assert_eq!(
        worth("codex。claude 和 NativeSelection 等 150"),
        list(&[
            ("codex", 1),
            ("claude", 1),
            ("nativeselection", 3),
            ("150", 1)
        ])
    );
    assert!(worth("ok 好的").is_empty());
}

fn fact(id: &str, text: &str) -> MemoryItem {
    serde_json::from_value(serde_json::json!({
        "id": id, "kind": "fact", "text": text, "assertion": "agentConfirmed",
        "state": "active", "createdMs": 1, "updatedMs": 1,
    }))
    .unwrap()
}

fn ids(message: &str, memories: &[MemoryItem], known: &[&str]) -> Vec<String> {
    let known = known.iter().map(|k| k.to_string()).collect();
    hits(message, memories, &known, &[])
        .into_iter()
        .map(|h| h.id)
        .collect()
}

/// A memory needs three points; most first, at most three; a page is named
/// by its title.
#[test]
fn hits_need_enough_shared_points() {
    let pool = [
        fact("pinned", "core 依赖仓库外的 dbx，版本钉在 dbx-ref.txt"),
        fact("weak", "发布前要跑一遍版本检查"),
    ];
    assert_eq!(ids("dbx 的版本钉在哪里？", &pool, &[]), ["pinned"]);
    assert_eq!(
        ids("dbx-ref.txt 在哪", &pool, &[]),
        ["pinned"],
        "a name alone"
    );
    assert!(ids("没有关系的话题，完全不相干", &pool, &[]).is_empty());

    let pages = [
        page("index", "首页"),
        page("module-core-b", "b-cli"),
        page("module-x", "x"),
    ];
    let named = hits("b-cli 的入口在哪", &[], &HashSet::new(), &pages);
    assert_eq!(named.len(), 1);
    assert_eq!(
        (named[0].kind.as_str(), named[0].id.as_str()),
        ("wiki", "module-core-b")
    );
    let known = HashSet::from(["module-core-b".to_string()]);
    assert!(hits("b-cli 的入口在哪", &[], &known, &pages).is_empty());
    assert!(block(&named).contains("Wiki 页「b-cli」（module-core-b）：要细节用 read_wiki 读全文"));
    let got = hits("dbx 的版本钉在哪里？", &pool, &HashSet::new(), &[]);
    assert!(block(&got).contains("- 记忆 pinned：core 依赖仓库外的 dbx"));
    assert_eq!(skip("继续"), Some("消息太短"));
    assert_eq!(skip("dbx 的版本钉在哪里？"), None);
}

/// What the first month of 候选 got wrong (2026-12-22): one ordinary
/// English word counted as enough, words inside other words, words every
/// memory has, a long paste, and what the session had already.
#[test]
fn words_that_say_little_do_not_match() {
    let rules = [
        fact("commit", "Do not commit, push or publish unless asked."),
        fact(
            "checks",
            "Run the most relevant checks after the final edit.",
        ),
    ];
    assert!(ids("commit the working tree changes", &rules, &[]).is_empty());
    assert!(ids("the editor crashes while publishing", &rules, &[]).is_empty());

    // 完成、文件、修改 are in every one of these; 滑块 tells one apart.
    let mut pool: Vec<MemoryItem> = (0..4)
        .map(|n| fact(&format!("m{n}"), "修改文件，全部完成"))
        .collect();
    pool.push(fact("slider", "修改文件完成；滑块和输入框一律胶囊"));
    assert!(ids("修改这个文件，完成告诉我", &pool, &[]).is_empty());
    assert_eq!(ids("把滑块和输入框改好看", &pool, &[]), ["slider"]);

    assert_eq!(
        ids("把滑块和输入框改好看", &pool, &["slider"]),
        Vec::<String>::new(),
        "the session has it already"
    );

    let paste = format!("看一下这段日志：{}滑块、输入框", "，".repeat(HEAD_CHARS));
    assert!(ids(&paste, &pool, &[]).is_empty(), "only the start counts");
}

/// A model's own summary of a session has to share more than a fact the
/// user confirmed.
#[test]
fn model_made_memories_need_more() {
    let text = "任务：检查滑块和输入框的样式";
    let mut clue = fact("clue", text);
    clue.kind = MemoryKind::SessionFact;
    let message = "输入框太窄了";
    assert_eq!(ids(message, &[fact("fact", text)], &[]), ["fact"]);
    assert!(ids(message, &[clue.clone()], &[]).is_empty());
    assert_eq!(ids("滑块和输入框的样式", &[clue], &[]), ["clue"]);
}

/// The mode defaults to candidate and is kept; decisions are appended.
#[test]
fn the_mode_and_decisions_are_kept() {
    let log = RecallLog::default();
    let data = std::env::temp_dir().join(format!("aeroric-recall-log-{}", uuid::Uuid::new_v4()));
    log.set_dir(data.clone());
    assert_eq!(log.mode(), RecallMode::Candidate);
    log.set_mode(RecallMode::On).unwrap();
    assert_eq!(log.mode(), RecallMode::On);
    let decision = RecallDecision {
        at_ms: 1,
        mode: RecallMode::On,
        hits: vec![],
        attached: false,
        skipped: Some("消息太短".into()),
    };
    log.note("task/1", &decision);
    log.note("task/1", &decision);
    assert_eq!(log.decisions("task/1"), [decision.clone(), decision]);
    assert!(log.decisions("other").is_empty());
    std::fs::remove_dir_all(&data).ok();
}
