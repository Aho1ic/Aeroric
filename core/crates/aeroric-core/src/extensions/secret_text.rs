//! Keys written inside a command line, for showing the command without them:
//! a URL's password, `API_KEY=…`, `--token …`, `Authorization: …`, and values
//! shaped like a known kind of key. `$NAME` is a reference and stays readable.
//! It hides more rather than less.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use super::mcp::{names_a_secret, MASK};

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a valid pattern")
}

/// `scheme://user:password@host`, or a long name alone (a token) before `@`.
static URL: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"://(?:[^\s/?#'":@]*:([^\s/?#'"]+)|([^\s/?#'":@]{20,}))@"#));
/// `NAME=`, `--name=`, `?name=`; and the value behind one. A quote that is not
/// closed runs to the end.
static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| pattern(r"[A-Za-z0-9_.-]+="));
static ASSIGNED_VALUE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"^(?:'(?<literal>[^']*)|"((?:[^"\\]|(?s:\\.))*)|([^\s'"&;|)]+))"#));
/// `Name:` of a header, `"name":` of JSON; and the value behind one.
static HEADER: LazyLock<Regex> = LazyLock::new(|| pattern(r#"[A-Za-z0-9_-]+(?:\\?["'])?\s*:"#));
static HEADER_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r#"^\s*(?:\\?["'])?(?:(?i:bearer|basic|digest|token)\s+)?([^"'\\\r\n]+)"#)
});
static BEARER: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\bbearer\s+([A-Za-z0-9._~+/=-]{6,})"));
/// curl's `-u name:password`.
static USER: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?:^|\s)(?:-u|--user)[\s=]+["']?[^\s:'"]+:([^\s'"]+)"#));
static FLAG: LazyLock<Regex> = LazyLock::new(|| pattern(r"--?[A-Za-z][A-Za-z0-9_-]*"));
/// What OpenAI, Anthropic, GitHub, GitLab, Slack, Google, AWS, Hugging Face
/// and npm keys, and the gateway's own tokens, look like.
static KNOWN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"\b(?:sk-[A-Za-z0-9_-]{8,}|gh[a-z]_[A-Za-z0-9]{8,}|github_pat_[A-Za-z0-9_]{8,}",
        r"|glpat-[A-Za-z0-9_-]{8,}|xox[a-z]-[A-Za-z0-9-]{8,}|AIza[A-Za-z0-9_-]{20,}",
        r"|AKIA[A-Z0-9]{12,}|hf_[A-Za-z0-9]{8,}|npm_[A-Za-z0-9]{20,}|aeroric-task-[0-9a-f]{8,})"
    ))
});

/// `$NAME`, `${NAME}`, `$(command)`: names a value, does not hold it.
fn is_reference(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next() == Some('$')
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '_' | '{' | '('))
}

/// What is a key whatever is written around it.
fn shaped(text: &str, spans: &mut Vec<Range<usize>>) {
    for found in URL.captures_iter(text) {
        let secret = found.get(1).or_else(|| found.get(2)).expect("one of two");
        if !is_reference(secret.as_str()) {
            spans.push(secret.range());
        }
    }
    spans.extend(
        BEARER
            .captures_iter(text)
            .map(|c| c.get(1).expect("a value").range()),
    );
    spans.extend(KNOWN.find_iter(text).map(|m| m.range()));
}

/// The values behind the names that say a secret follows. Another name's value
/// is searched too: `--env=API_KEY=…`. A value is matched only where one is
/// wanted: behind every name, a long `a=a=a=…` would take quadratic time.
fn named(name: &Regex, value: &Regex, text: &str, spans: &mut Vec<Range<usize>>) {
    let mut at = 0;
    while let Some(found) = name.find_at(text, at) {
        at = found.end();
        if !names_a_secret(found.as_str()) {
            continue;
        }
        let Some(behind) = value.captures(&text[at..]) else {
            continue;
        };
        let held = behind.iter().skip(1).flatten().next().expect("a value");
        // Single quotes keep a `$` as it is written.
        if behind.name("literal").is_some() || !is_reference(held.as_str()) {
            spans.push(at + held.start()..at + held.end());
        }
        at += behind.get(0).expect("a match").end();
    }
}

fn in_command(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    shaped(text, &mut spans);
    named(&ASSIGNED, &ASSIGNED_VALUE, text, &mut spans);
    named(&HEADER, &HEADER_VALUE, text, &mut spans);
    spans.extend(
        USER.captures_iter(text)
            .map(|c| c.get(1).expect("a value"))
            .filter(|m| !is_reference(m.as_str()))
            .map(|m| m.range()),
    );
    for flag in FLAG.find_iter(text) {
        let starts = text[..flag.start()]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '('));
        if starts && names_a_secret(flag.as_str()) {
            spans.extend(after_flag(text, flag.end()));
        }
    }
    spans
}

/// The value that follows a flag ending at `at`: a quoted run or a word.
fn after_flag(text: &str, at: usize) -> Option<Range<usize>> {
    let rest = &text[at..];
    let word = rest.trim_start();
    if word.len() == rest.len() || word.starts_with('-') {
        return None;
    }
    let start = text.len() - word.len();
    let (start, len, literal) = match word.chars().next()? {
        quote @ ('"' | '\'') => {
            let inner = &word[1..];
            let len = inner.find(quote).unwrap_or(inner.len());
            (start + 1, len, quote == '\'')
        }
        _ => {
            let len = word.find(char::is_whitespace).unwrap_or(word.len());
            (start, len, false)
        }
    };
    let value = &text[start..start + len];
    (!value.is_empty() && (literal || !is_reference(value))).then_some(start..start + len)
}

/// One argument of an argv, with the one before it.
fn in_argument(before: Option<&str>, arg: &str) -> Vec<Range<usize>> {
    let follows_a_secret_flag = before
        .is_some_and(|flag| flag.starts_with('-') && !flag.contains('=') && names_a_secret(flag));
    if follows_a_secret_flag && !arg.starts_with('-') {
        let whole = (!is_reference(arg)).then_some(0..arg.len());
        return whole.into_iter().collect();
    }
    // The value runs to the end of the argument, spaces and quotes included.
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let mut rest = arg;
    while let Some((name, value)) = rest.split_once('=') {
        if !name.chars().all(plain) {
            break;
        }
        if names_a_secret(name) && !is_reference(value) {
            return std::iter::once(arg.len() - value.len()..arg.len()).collect();
        }
        rest = value;
    }
    in_command(arg)
}

fn masked(text: &str, mut spans: Vec<Range<usize>>) -> String {
    spans.retain(|span| !span.is_empty());
    spans.sort_by_key(|span| span.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for span in spans {
        if span.start >= at {
            out.push_str(&text[at..span.start]);
            out.push_str(MASK);
        }
        at = at.max(span.end);
    }
    out.push_str(&text[at..]);
    out
}

/// A command line with its keys masked.
pub(super) fn mask_command(text: &str) -> String {
    masked(text, in_command(text))
}

/// The arguments of a command with their keys masked.
pub(super) fn mask_args(args: &[String]) -> Vec<String> {
    let before = std::iter::once(None).chain(args.iter().map(|a| Some(a.as_str())));
    before
        .zip(args)
        .map(|(before, arg)| masked(arg, in_argument(before, arg)))
        .collect()
}

/// The keys in a URL: who signs in, what a parameter holds that is named or
/// written like a key, and a known kind of key wherever it stands.
fn in_url(url: &str) -> Vec<Range<usize>> {
    let mut spans: Vec<_> = KNOWN.find_iter(url).map(|m| m.range()).collect();
    let find =
        |from: usize, marks: &[char]| url[from..].find(marks).map_or(url.len(), |n| from + n);
    let scheme = url.find(':').map_or(0, |colon| colon + 1);
    let host = url.len() - url[scheme..].trim_start_matches(['/', '\\']).len();
    let host_end = find(host, &['/', '\\', '?', '#']);
    if let Some(sign) = url[host..host_end].rfind('@') {
        spans.push(host..host + sign);
    }
    let mut at = find(host_end, &['?', '#']);
    for part in url[at..].split(['?', '#', '&', ';']) {
        let (name, value) = url::form_urlencoded::parse(part.as_bytes())
            .next()
            .unwrap_or_default();
        let (from, key) = match part.find('=') {
            Some(sign) => (sign + 1, names_a_secret(&name) || holds_a_key(&value)),
            None => (0, holds_a_key(&name)),
        };
        if key {
            spans.push(at + from..at + part.len());
        }
        at += part.len() + 1;
    }
    spans.retain(|span| !span.is_empty());
    spans
}

/// A URL with its keys masked; one that holds none stays as it is.
pub(super) fn mask_url(url: &str) -> String {
    masked(url, in_url(url))
}

/// A URL inside a sentence.
static IN_TEXT: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?i)\bhttps?://[^\s"'<>()`]+"#));

/// What a harness said of a server, with the keys in the URLs it quotes, the
/// `secrets` the server was given and whatever is shaped like a key masked.
pub(crate) fn mask_said(text: &str, secrets: &[String]) -> String {
    let urls = IN_TEXT.replace_all(text, |found: &regex::Captures| mask_url(&found[0]));
    mask_output(&urls, secrets)
}

pub(super) fn url_holds_a_key(url: &str) -> bool {
    !in_url(url).is_empty()
}

/// The keys themselves, as written in the arguments, each once.
pub(super) fn secrets_in_args(args: &[String]) -> BTreeSet<String> {
    let before = std::iter::once(None).chain(args.iter().map(|a| Some(a.as_str())));
    before
        .zip(args)
        .flat_map(|(before, arg)| {
            in_argument(before, arg)
                .into_iter()
                .map(|span| arg[span].to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// A key is written in it.
pub(super) fn holds_a_key(value: &str) -> bool {
    in_command(value).iter().any(|span| !span.is_empty())
}

/// The keys in a variable's value: all of it when its name or what is written
/// in it says so, and each key in it alone, which a server may print without
/// the rest.
pub(super) fn secrets_in_variable(key: &str, value: &str) -> Vec<String> {
    if !super::mcp::is_secret(key, value) {
        return Vec::new();
    }
    let passwords = URL
        .captures_iter(value)
        .filter_map(|c| c.get(1))
        .map(|m| m.range());
    let mut found: BTreeSet<&str> = passwords
        .chain(in_command(value))
        .map(|span| &value[span])
        .collect();
    found.insert(value);
    found.into_iter().map(str::to_string).collect()
}

/// What must not be shown of request headers: each value, also without its
/// first word (`Bearer`).
pub(crate) fn secrets_in_headers(headers: &BTreeMap<String, String>) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (name, value) in headers {
        found.extend(secrets_in_variable(name, value));
        let value = value.trim();
        found.insert(value.to_string());
        if let Some((_, rest)) = value.split_once(char::is_whitespace) {
            found.insert(rest.trim().to_string());
        }
    }
    found
}

/// `text` up to `chars` characters. Mask it first: half a key is not
/// recognized as one.
pub(super) fn cut(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// Shorter ones are ordinary words and numbers; masking them hides the rest.
/// A switch such as `USE_KEYCHAIN=true` is no key either.
const SHORTEST: usize = 4;

/// What a program printed, with `secrets` (the keys it was given) and
/// whatever is shaped like a key masked.
pub(super) fn mask_output(text: &str, secrets: &[String]) -> String {
    let mut wanted: Vec<&str> = secrets
        .iter()
        // A key of several lines is printed a line at a time.
        .flat_map(|secret| std::iter::once(secret.as_str()).chain(secret.lines()))
        .map(str::trim)
        .filter(|secret| secret.chars().count() >= SHORTEST && !matches!(*secret, "true" | "false"))
        .collect();
    wanted.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    wanted.dedup();
    let mut out = text.to_string();
    for secret in wanted {
        out = out.replace(secret, MASK);
    }
    let mut spans = Vec::new();
    shaped(&out, &mut spans);
    masked(&out, spans)
}

#[cfg(test)]
#[path = "secret_text_tests.rs"]
mod tests;
