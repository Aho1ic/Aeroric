//! 2026-11-12: one way to read an agent's session file, compressed or not.
//!
//! Codex compresses rollouts it no longer writes to `rollout-….jsonl.zst`
//! and deletes the `.jsonl` (seen 2026-11-11 21:27 on the owner's Mac).
//! Task records keep the path Codex gave when the session ran, so a reader
//! that opened that path found nothing and the session showed empty. Every
//! reader goes through here: the path as recorded, else its `.zst` beside
//! it, decompressed in memory. Nothing on disk is changed.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const ZSTD_SUFFIX: &str = ".zst";

/// The file holding the session at `path`: the path itself, or the
/// compressed copy beside it.
pub fn resolve(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    let mut compressed = path.as_os_str().to_owned();
    compressed.push(ZSTD_SUFFIX);
    let compressed = PathBuf::from(compressed);
    compressed.is_file().then_some(compressed)
}

fn compressed(path: &Path) -> bool {
    path.to_string_lossy().ends_with(ZSTD_SUFFIX)
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("没有会话文件：{}", path.display()),
    )
}

/// The session's lines, decompressed when need be.
pub fn open(path: &Path) -> io::Result<Box<dyn BufRead + Send>> {
    let file_path = resolve(path).ok_or_else(|| not_found(path))?;
    let file = File::open(&file_path)?;
    Ok(if compressed(&file_path) {
        Box::new(BufReader::new(zstd::stream::read::Decoder::new(file)?))
    } else {
        Box::new(BufReader::new(file))
    })
}

/// The session's text. 1128a: a Codex fork made since 0.172 holds only
/// what came after the fork, and names what came before as its
/// `history_base`; that part is read from the base thread's rollout and
/// put back in, as older Codex wrote it.
pub fn read_to_string(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    open(path)?.read_to_string(&mut text)?;
    Ok(with_fork_base(path, text))
}

/// [`open`] for a reader that goes line by line from the start (export, the
/// first user message): a Codex fork reads with the history it was forked
/// from, as [`read_to_string`] gives it. Anything else streams as it is.
pub fn open_with_history(path: &Path) -> io::Result<Box<dyn BufRead + Send>> {
    let mut reader = open(path)?;
    let mut first = String::new();
    reader.read_line(&mut first)?;
    if history_base(first.trim_end()).is_none() {
        return Ok(Box::new(io::Cursor::new(first.into_bytes()).chain(reader)));
    }
    reader.read_to_string(&mut first)?;
    Ok(Box::new(io::Cursor::new(
        with_fork_base(path, first).into_bytes(),
    )))
}

/// [`tail`], but a Codex fork's tail is taken from the session with the
/// history it was forked from, so a costing that reads the whole session
/// counts the turns made before a switch of model too.
pub fn tail_with_history(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let mut first = String::new();
    open(path)?.read_line(&mut first)?;
    if history_base(first.trim_end()).is_none() {
        return tail(path, max_bytes);
    }
    let mut bytes = read_to_string(path)?.into_bytes();
    let keep = bytes.len().saturating_sub(max_bytes as usize);
    bytes.drain(..keep);
    Ok(bytes)
}

/// Forks of forks are followed this deep.
const MAX_FORK_DEPTH: usize = 8;

/// `text` (the rollout at `path`) with the history of the thread it was
/// forked from put back in after its `session_meta` line. Unchanged when it
/// is not such a fork, or the base cannot be found.
fn with_fork_base(path: &Path, text: String) -> String {
    let (meta, rest) = text.split_once('\n').unwrap_or((text.as_str(), ""));
    let Some((thread, end)) = history_base(meta) else {
        return text;
    };
    let mut before = String::new();
    let (mut thread, mut end) = (thread, end);
    for _ in 0..MAX_FORK_DEPTH {
        let Some(base) = find_rollout(path, &thread).and_then(|p| read_base(&p, end)) else {
            break;
        };
        let (base_meta, base_rest) = base.split_once('\n').unwrap_or((base.as_str(), ""));
        // The base's own `session_meta` would say the session began twice.
        let base_rest = if is_session_meta(base_meta) {
            base_rest
        } else {
            base.as_str()
        };
        before.insert_str(0, base_rest);
        match history_base(base_meta) {
            Some(next) => (thread, end) = next,
            None => break,
        }
    }
    if before.is_empty() {
        return text;
    }
    if !before.ends_with('\n') {
        before.push('\n');
    }
    format!("{meta}\n{before}{rest}")
}

/// The rollouts a Codex fork continues, oldest first; empty for one that
/// is not a fork. A move to another home copies them along (1128a).
pub fn fork_bases(path: &Path) -> Vec<PathBuf> {
    let first_line = |file: &Path| -> Option<String> { open(file).ok()?.lines().next()?.ok() };
    let mut bases = Vec::new();
    let mut line = first_line(path);
    while bases.len() < MAX_FORK_DEPTH {
        let Some((thread, _)) = line.as_deref().and_then(history_base) else {
            break;
        };
        let Some(base) = find_rollout(path, &thread) else {
            break;
        };
        line = first_line(&base);
        bases.insert(0, base);
    }
    bases
}

fn is_session_meta(line: &str) -> bool {
    line.contains("\"session_meta\"")
        && serde_json::from_str::<serde_json::Value>(line)
            .is_ok_and(|v| v["type"] == "session_meta")
}

/// The base thread and how many of its bytes the fork took, from a
/// rollout's first line.
fn history_base(meta: &str) -> Option<(String, u64)> {
    if !meta.contains("\"history_base\"") {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(meta).ok()?;
    if value["type"] != "session_meta" {
        return None;
    }
    let base = &value["payload"]["history_base"];
    let thread = base["thread_id"].as_str().filter(|t| !t.is_empty())?;
    Some((thread.to_string(), base["end_byte_offset"].as_u64()?))
}

/// The first `end` bytes of the rollout at `path`, ending at a line.
fn read_base(path: &Path, end: u64) -> Option<String> {
    let mut bytes = Vec::new();
    open(path).ok()?.read_to_end(&mut bytes).ok()?;
    let end = (end as usize).min(bytes.len());
    bytes.truncate(end);
    if !bytes.ends_with(b"\n") {
        let cut = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        bytes.truncate(cut);
    }
    String::from_utf8(bytes).ok()
}

/// Thread `thread`'s rollout in the `sessions` tree that holds `fork`:
/// beside it first, then anywhere in the tree (`YYYY/MM/DD`).
fn find_rollout(fork: &Path, thread: &str) -> Option<PathBuf> {
    let wanted = format!("-{thread}.jsonl");
    let matches = |dir: &Path| -> Option<PathBuf> {
        std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            (is_session_log(&name) && plain_name(&name).ends_with(&wanted)).then(|| entry.path())
        })
    };
    if let Some(found) = fork.parent().and_then(matches) {
        return Some(found);
    }
    let root = fork
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "sessions"))?;
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        if depth == 3 {
            if let Some(found) = matches(&dir) {
                return Some(found);
            }
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                dirs.push((entry.path(), depth + 1));
            }
        }
    }
    None
}

/// Something to read the session from at any offset.
pub trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

/// The session for reading at byte offsets, and its length. A compressed
/// file is decompressed into memory first (it is a finished session).
pub fn seekable(path: &Path) -> io::Result<(Box<dyn ReadSeek>, u64)> {
    let file_path = resolve(path).ok_or_else(|| not_found(path))?;
    if compressed(&file_path) {
        let mut bytes = Vec::new();
        open(path)?.read_to_end(&mut bytes)?;
        let len = bytes.len() as u64;
        return Ok((Box::new(io::Cursor::new(bytes)), len));
    }
    let file = File::open(&file_path)?;
    let len = file.metadata()?.len();
    Ok((Box::new(file), len))
}

/// The last `max_bytes` of the session (the first line may be cut). A
/// compressed file is a finished session: it is read whole, then cut.
pub fn tail(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let file_path = resolve(path).ok_or_else(|| not_found(path))?;
    let mut bytes = Vec::new();
    if compressed(&file_path) {
        open(path)?.read_to_end(&mut bytes)?;
        let keep = bytes.len().saturating_sub(max_bytes as usize);
        bytes.drain(..keep);
    } else {
        let mut file = File::open(&file_path)?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(max_bytes)))?;
        file.read_to_end(&mut bytes)?;
    }
    Ok(bytes)
}

/// Copies the session to `to` as a plain file, decompressing it when need
/// be: the copy is a session another harness carries on and appends to.
pub fn copy_plain(from: &Path, to: &Path) -> io::Result<u64> {
    let mut reader = open(from)?;
    io::copy(&mut reader, &mut File::create(to)?)
}

/// A file name that is a session log: `….jsonl`, or Codex's `….jsonl.zst`.
pub fn is_session_log(name: &str) -> bool {
    name.ends_with(".jsonl") || name.ends_with(".jsonl.zst")
}

/// `….jsonl` for a compressed name, so callers that parse names (the
/// rollout's time, its id) see the name Codex first gave.
pub fn plain_name(name: &str) -> &str {
    name.strip_suffix(ZSTD_SUFFIX).unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aeroric-transcript-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_compressed_session_reads_like_the_plain_one() {
        let dir = dir();
        let text = "{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n";
        let plain = dir.join("rollout-1.jsonl");
        std::fs::write(&plain, text).unwrap();
        assert_eq!(read_to_string(&plain).unwrap(), text);
        assert_eq!(tail(&plain, 8).unwrap(), b"{\"c\":3}\n");

        // Codex compressed it and removed the original; the record still
        // names the `.jsonl`.
        let gone = dir.join("rollout-2.jsonl");
        std::fs::write(
            dir.join("rollout-2.jsonl.zst"),
            zstd::stream::encode_all(text.as_bytes(), 3).unwrap(),
        )
        .unwrap();
        assert_eq!(resolve(&gone), Some(dir.join("rollout-2.jsonl.zst")));
        assert_eq!(read_to_string(&gone).unwrap(), text);
        assert_eq!(
            read_to_string(&dir.join("rollout-2.jsonl.zst")).unwrap(),
            text
        );
        assert_eq!(tail(&gone, 8).unwrap(), b"{\"c\":3}\n");
        assert_eq!(open(&gone).unwrap().lines().count(), 3);
        let copy = dir.join("copy.jsonl");
        copy_plain(&gone, &copy).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), text);

        let missing = dir.join("rollout-3.jsonl");
        assert_eq!(resolve(&missing), None);
        assert_eq!(
            read_to_string(&missing).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    fn meta(id: &str, base: Option<(&str, usize)>) -> String {
        let mut payload = serde_json::json!({"id": id});
        if let Some((thread, end)) = base {
            payload["history_base"] = serde_json::json!({"thread_id": thread, "end_ordinal_exclusive": 2, "end_byte_offset": end});
        }
        format!(
            "{}\n",
            serde_json::json!({"type": "session_meta", "payload": payload})
        )
    }

    /// 1128a: since Codex 0.172 a fork's rollout holds only what came after
    /// the fork. The session moved to another source showed only its later
    /// turns, and a failed turn there showed twice (the page waited for
    /// history to grow past what it held before).
    #[test]
    fn a_fork_reads_with_the_history_it_was_forked_from() {
        let root = dir().join("sessions");
        let (day1, day2) = (root.join("2026/11/28"), root.join("2026/11/29"));
        std::fs::create_dir_all(&day1).unwrap();
        std::fs::create_dir_all(&day2).unwrap();
        // The base went on after the fork; the fork took its first bytes.
        let base_kept = format!("{}{{\"a\":1}}\n", meta("t0", None));
        std::fs::write(
            day1.join("rollout-2026-11-28T10-00-00-t0.jsonl.zst"),
            zstd::stream::encode_all(format!("{base_kept}{{\"later\":1}}\n").as_bytes(), 3)
                .unwrap(),
        )
        .unwrap();
        // A fork of the base, then a fork of that fork.
        let first = format!("{}{{\"b\":2}}\n", meta("t1", Some(("t0", base_kept.len()))));
        std::fs::write(day2.join("rollout-2026-11-29T10-00-00-t1.jsonl"), &first).unwrap();
        let second = day2.join("rollout-2026-11-29T11-00-00-t2.jsonl");
        std::fs::write(
            &second,
            format!("{}{{\"c\":3}}\n", meta("t2", Some(("t1", first.len())))),
        )
        .unwrap();

        // A move to another home copies the threads it continues along.
        assert_eq!(
            fork_bases(&second),
            [
                day1.join("rollout-2026-11-28T10-00-00-t0.jsonl.zst"),
                day2.join("rollout-2026-11-29T10-00-00-t1.jsonl"),
            ]
        );
        assert!(fork_bases(&day2.join("rollout-2026-11-29T10-00-00-t1.jsonl")).len() == 1);

        let text = read_to_string(&second).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].contains("\"t2\""), "{text}");
        assert_eq!(
            lines[1..],
            ["{\"a\":1}", "{\"b\":2}", "{\"c\":3}"],
            "{text}"
        );

        // Line-by-line readers (export, the first user message) and the
        // costing tail see the same history.
        let mut streamed = String::new();
        open_with_history(&second)
            .unwrap()
            .read_to_string(&mut streamed)
            .unwrap();
        assert_eq!(streamed, text);
        assert_eq!(
            tail_with_history(&second, u64::MAX).unwrap(),
            text.as_bytes()
        );
        let short = tail_with_history(&second, 16).unwrap();
        assert_eq!(short, &text.as_bytes()[text.len() - 16..]);
        // Not a fork: streamed as it is, tail as before.
        let plain = day1.join("plain-t9.jsonl");
        let plain_text = format!("{}{{\"z\":9}}\n", meta("t9", None));
        std::fs::write(&plain, &plain_text).unwrap();
        let mut streamed = String::new();
        open_with_history(&plain)
            .unwrap()
            .read_to_string(&mut streamed)
            .unwrap();
        assert_eq!(streamed, plain_text);
        assert_eq!(
            tail_with_history(&plain, 8).unwrap(),
            tail(&plain, 8).unwrap()
        );

        // No base to be found: the fork as it is.
        let orphan = day2.join("rollout-2026-11-29T12-00-00-t3.jsonl");
        let alone = format!("{}{{\"d\":4}}\n", meta("t3", Some(("gone", 10))));
        std::fs::write(&orphan, &alone).unwrap();
        assert_eq!(read_to_string(&orphan).unwrap(), alone);
    }

    #[test]
    fn session_log_names() {
        assert!(is_session_log("rollout-x.jsonl"));
        assert!(is_session_log("rollout-x.jsonl.zst"));
        assert!(!is_session_log("rollout-x.json"));
        assert_eq!(plain_name("rollout-x.jsonl.zst"), "rollout-x.jsonl");
        assert_eq!(plain_name("rollout-x.jsonl"), "rollout-x.jsonl");
    }
}
