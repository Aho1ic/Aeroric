//! H4 (2026-11-21): when the user sends a message, look in the project's
//! memory and Wiki locally (no model) and, only when something clearly
//! matches, put a few pointers in front of the message in the "Aeroric 附加
//! 的上下文" envelope. The decision is made here, on the host, from the
//! message alone, so every harness gets the same one.
//!
//! Off unless the user turns it on: a wrong injection pollutes every turn.
//! In between, `candidate` (the default) only records what would have been
//! attached, for H8 to judge.
//!
//! What matches was set on real messages (2026-12-22): see
//! `.agents/notes/implemented/feature/2026-12-22-recall-tuned-on-real-messages.md`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use aeroric_protocol::memory::{MemoryItem, MemoryKind};
use aeroric_protocol::wiki::WikiPageSummary;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

/// A message shorter than this ("继续", "好的") is not looked up.
pub const MIN_MESSAGE_CHARS: usize = 6;
/// Only the start of a message says what it is about: a long paste shares
/// a few words with nearly every memory.
const HEAD_CHARS: usize = 300;
/// What a memory must share with the message to match, in points: an
/// ordinary word is one, two English words in a row two, an identifier
/// (`dbx-ref.txt`) three. Three Chinese characters in a row are their two
/// pairs and the three together, so also three.
pub const MIN_POINTS: usize = 3;
/// A session's clue and a learned fix were written by a model and read
/// like many messages; they have to share more.
const MIN_POINTS_MODEL_MADE: usize = 5;
/// A word in more memories than this (or than one in twenty, when there are
/// many) does not tell them apart.
const WIDESPREAD: usize = 3;
pub const MAX_MEMORIES: usize = 3;
pub const MAX_PAGES: usize = 1;
/// A memory's text is cut to this many characters in the pointer.
const MEMORY_CHARS: usize = 160;
/// The rule's number: raised when what matches changes, so the "本来会触发"
/// count starts over instead of mixing two rules.
pub const RULE: u32 = 2;

/// Words too common to say what a message is about.
const COMMON: &[&str] = &[
    "add", "after", "all", "and", "any", "app", "are", "because", "before", "between", "but",
    "can", "change", "changes", "check", "code", "could", "did", "does", "doing", "done", "each",
    "every", "file", "files", "first", "for", "from", "get", "got", "had", "has", "have", "help",
    "here", "how", "into", "its", "just", "know", "last", "like", "made", "make", "may", "might",
    "more", "most", "must", "need", "needs", "new", "next", "not", "old", "one", "only", "other",
    "our", "out", "over", "please", "project", "run", "running", "said", "same", "say", "says",
    "see", "set", "should", "some", "such", "task", "than", "that", "the", "their", "them", "then",
    "there", "they", "this", "two", "use", "used", "user", "users", "using", "want", "was", "way",
    "were", "what", "when", "where", "which", "while", "who", "why", "will", "with", "within",
    "without", "work", "working", "would", "you", "your", "agent", "看看", "问题",
];

/// Characters that glue words together: a pair with one of them ("的版",
/// "改为") is not a word, or is one every message has.
const GLUE: &str = "的了和是在有不要会与或一这那我你他它们个就都也还把被让给对从到为以于而且但如则等及其之所来去上下中里时后前并再又很更最能可已没当将请吧吗呢啊么什怎每些该用";

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

/// A name rather than a word: letters with a digit, a separator or an inner
/// capital (`dbx-ref.txt`, `rc3`, `NativeSelection`).
fn is_identifier(word: &str) -> bool {
    let has = |f: fn(char) -> bool| word.chars().any(f);
    has(|c| c.is_ascii_alphabetic())
        && (has(|c| !c.is_ascii_alphabetic())
            || (has(|c| c.is_ascii_lowercase())
                && word.chars().skip(1).any(|c| c.is_ascii_uppercase())))
}

/// What `text` is about: its words and phrases, each with the points
/// sharing it is worth. ASCII words count whole ("run" is not in "runs");
/// Chinese, which has no word breaks, counts by two and three characters
/// in a row.
fn terms(text: &str) -> HashMap<String, usize> {
    let mut out: HashMap<String, usize> = HashMap::new();
    let mut add = |term: String, points: usize| {
        let kept = out.entry(term).or_default();
        *kept = points.max(*kept);
    };
    let mut word = String::new();
    // The ASCII word right before, with only spaces since.
    let mut before: Option<String> = None;
    let mut run: Vec<char> = Vec::new();
    for c in text.chars().chain(std::iter::once('\n')) {
        if c.is_ascii_alphanumeric() || (!word.is_empty() && matches!(c, '-' | '_' | '.' | '/')) {
            word.push(c);
        } else {
            let ended = std::mem::take(&mut word);
            let whole = ended.trim_end_matches(['-', '_', '.', '/']);
            if whole.len() >= 3 {
                let lower = whole.to_ascii_lowercase();
                let common = COMMON.contains(&lower.as_str());
                if is_identifier(whole) {
                    add(lower.clone(), 3);
                } else if !common {
                    add(lower.clone(), 1);
                }
                if let Some(first) = before.take() {
                    if !(common && COMMON.contains(&first.as_str())) {
                        add(format!("{first} {lower}"), 2);
                    }
                }
                before = (whole.len() == ended.len()).then_some(lower);
            } else if !ended.is_empty() {
                before = None;
            }
            if !c.is_whitespace() {
                before = None;
            }
        }
        if is_cjk(c) {
            run.push(c);
        } else if !run.is_empty() {
            for size in [2, 3] {
                for part in run.windows(size) {
                    let term: String = part.iter().collect();
                    if !term.contains(|c| GLUE.contains(c)) && !COMMON.contains(&term.as_str()) {
                        add(term, 1);
                    }
                }
            }
            run.clear();
        }
    }
    out
}

/// The points `asked` and `told` share, over the terms `counts` lets in.
fn points(
    asked: &HashMap<String, usize>,
    told: &HashMap<String, usize>,
    counts: impl Fn(&str) -> bool,
) -> usize {
    asked
        .iter()
        .filter_map(|(term, worth)| Some((term, *worth.max(told.get(term)?))))
        .filter(|(term, _)| counts(term))
        .map(|(_, worth)| worth)
        .sum()
}

/// The part of `message` that says what it is about.
fn head(message: &str) -> String {
    message.trim().chars().take(HEAD_CHARS).collect()
}

/// H8: whether `message` calls for something described as `description` (a
/// learned skill at 候选).
pub fn calls_for(message: &str, description: &str) -> bool {
    points(&terms(&head(message)), &terms(description), |_| true) >= MIN_POINTS
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecallMode {
    Off,
    /// Decide and record, attach nothing.
    #[default]
    Candidate,
    /// H8: attach where to look (memory ids, page titles), not what they say.
    Described,
    On,
}

impl From<super::rollout::Tier> for RecallMode {
    fn from(tier: super::rollout::Tier) -> Self {
        use super::rollout::Tier;
        match tier {
            Tier::Off => RecallMode::Off,
            Tier::Candidate => RecallMode::Candidate,
            Tier::Described => RecallMode::Described,
            Tier::Default => RecallMode::On,
        }
    }
}

impl From<RecallMode> for super::rollout::Tier {
    fn from(mode: RecallMode) -> Self {
        use super::rollout::Tier;
        match mode {
            RecallMode::Off => Tier::Off,
            RecallMode::Candidate => Tier::Candidate,
            RecallMode::Described => Tier::Described,
            RecallMode::On => Tier::Default,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallHit {
    /// `memory` or `wiki`.
    pub kind: String,
    /// A memory id or a page slug.
    pub id: String,
    pub text: String,
}

/// One message's decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecallDecision {
    pub at_ms: u64,
    pub mode: RecallMode,
    pub hits: Vec<RecallHit>,
    /// The hits went in front of the message.
    pub attached: bool,
    /// Why nothing was looked up, when nothing was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// What matched `message` among `memories` — every active one of the project
/// and global, so a word's spread can be told — that shares enough points
/// with it, most first (at most [`MAX_MEMORIES`]), and Wiki pages whose
/// title the message names ([`MAX_PAGES`]). `known` is what the session has
/// already (in its opening, found by the agent, or pointed at before):
/// saying it again only takes room. The same inputs give the same hits
/// whatever the harness.
pub fn hits(
    message: &str,
    memories: &[MemoryItem],
    known: &HashSet<String>,
    pages: &[WikiPageSummary],
) -> Vec<RecallHit> {
    let asked = terms(&head(message));
    let told: Vec<HashMap<String, usize>> = memories.iter().map(|m| terms(&m.text)).collect();
    let widespread = WIDESPREAD.max(memories.len() / 20);
    let telling: HashSet<&str> = asked
        .keys()
        .map(String::as_str)
        .filter(|term| told.iter().filter(|t| t.contains_key(*term)).count() <= widespread)
        .collect();
    let mut scored: Vec<(usize, &MemoryItem)> = memories
        .iter()
        .zip(&told)
        .filter(|(item, _)| !known.contains(&item.id))
        .map(|(item, told)| (points(&asked, told, |term| telling.contains(term)), item))
        .filter(|(n, item)| {
            *n >= match item.kind {
                MemoryKind::SessionFact | MemoryKind::Experience => MIN_POINTS_MODEL_MADE,
                MemoryKind::Profile | MemoryKind::Fact => MIN_POINTS,
            }
        })
        .collect();
    // Stable: equal scores keep the order they were given in.
    scored.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    let mut out: Vec<RecallHit> = scored
        .into_iter()
        .take(MAX_MEMORIES)
        .map(|(_, item)| RecallHit {
            kind: "memory".into(),
            id: item.id.clone(),
            text: item
                .text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(MEMORY_CHARS)
                .collect(),
        })
        .collect();
    let lower = message.to_lowercase();
    out.extend(
        pages
            .iter()
            .filter(|p| p.slug != "index" && p.title.chars().count() >= 2)
            .filter(|p| !known.contains(&p.slug))
            .filter(|p| lower.contains(&p.title.to_lowercase()))
            .take(MAX_PAGES)
            .map(|p| RecallHit {
                kind: "wiki".into(),
                id: p.slug.clone(),
                text: p.title.clone(),
            }),
    );
    out
}

/// Why `message` is not looked up at all, if it is not.
pub fn skip(message: &str) -> Option<&'static str> {
    (message.trim().chars().count() < MIN_MESSAGE_CHARS).then_some("消息太短")
}

/// What goes in the envelope.
pub fn block(hits: &[RecallHit]) -> String {
    let mut out = String::from(
        "# 可能相关的记忆和 Wiki\n\nAeroric 按这条消息在本地找到的，不一定相关；用不上就忽略。\n",
    );
    for hit in hits {
        out.push_str(&match hit.kind.as_str() {
            "wiki" => format!(
                "- Wiki 页「{}」（{}）：要细节用 read_wiki 读全文\n",
                hit.text, hit.id
            ),
            _ => format!("- 记忆 {}：{}\n", hit.id, hit.text),
        });
    }
    out
}

/// H8 只挂描述: where to look, not what it says — a memory's first words
/// and its id, a page's title.
pub fn pointer_block(hits: &[RecallHit]) -> String {
    let mut out = String::from(
        "# 可能相关的记忆和 Wiki（只列出处）\n\nAeroric 按这条消息在本地找到这些，没附内容；用得上再用 memory_recall 或 read_wiki 取，用不上就忽略。\n",
    );
    for hit in hits {
        out.push_str(&match hit.kind.as_str() {
            "wiki" => format!("- Wiki 页「{}」（{}）\n", hit.text, hit.id),
            _ => {
                let head: String = hit.text.chars().take(POINTER_CHARS).collect();
                let more = if hit.text.chars().count() > POINTER_CHARS {
                    "…"
                } else {
                    ""
                };
                format!("- 记忆 {}：{head}{more}\n", hit.id)
            }
        });
    }
    out
}

/// What of a memory 只挂描述 shows.
const POINTER_CHARS: usize = 16;

/// Why the envelope is there, as it says on it.
pub const WHY: &str = "Aeroric 按这条消息自动找到的相关记忆和 Wiki";

/// The mode (H8: the `recall` tier in `<data>/rollout/state.json`) and
/// each task's decisions (`<data>/recall/<task>.jsonl`).
#[derive(Default)]
pub struct RecallLog {
    dir: Mutex<Option<PathBuf>>,
    rollout: super::rollout::Rollout,
}

impl RecallLog {
    pub fn set_dir(&self, data_dir: PathBuf) {
        *self.dir.lock() = Some(data_dir.join("recall"));
        self.rollout.set_dir(data_dir);
    }

    /// H8: the tiers of every automatic behaviour, kept beside recall's.
    pub fn rollout(&self) -> &super::rollout::Rollout {
        &self.rollout
    }

    fn dir(&self) -> Option<PathBuf> {
        self.dir.lock().clone()
    }

    pub fn mode(&self) -> RecallMode {
        self.rollout.tier(super::rollout::RECALL).into()
    }

    pub fn set_mode(&self, mode: RecallMode) -> Result<(), String> {
        self.rollout
            .set(
                super::rollout::RECALL,
                mode.into(),
                crate::clock::now_ms_u64(),
            )
            .map(|_| ())
    }

    pub fn note(&self, task_id: &str, decision: &RecallDecision) {
        use std::io::Write;
        let Some(dir) = self.dir() else { return };
        if crate::settings::ensure_private_dir(&dir).is_err() {
            return;
        }
        let safe: String = task_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let Ok(line) = serde_json::to_string(decision) else {
            return;
        };
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(format!("{safe}.jsonl")))
        {
            let _ = writeln!(file, "{line}");
        }
    }

    /// What `task_id` was pointed at before in the same `mode` (a candidate's
    /// decisions told the agent nothing, so they do not hold back a pointer
    /// once recall is turned on).
    pub fn shown(&self, task_id: &str, mode: RecallMode) -> HashSet<String> {
        self.decisions(task_id)
            .into_iter()
            .filter(|d| d.mode == mode)
            .flat_map(|d| d.hits)
            .map(|h| h.id)
            .collect()
    }

    pub fn decisions(&self, task_id: &str) -> Vec<RecallDecision> {
        let safe: String = task_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.dir()
            .and_then(|dir| std::fs::read_to_string(dir.join(format!("{safe}.jsonl"))).ok())
            .map(|text| {
                text.lines()
                    .filter_map(|line| serde_json::from_str(line).ok())
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
#[path = "recall_tests.rs"]
mod tests;
