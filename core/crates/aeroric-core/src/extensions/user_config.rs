//! Where the user's own Claude Code and Codex keep their settings, and reading
//! them. Aeroric only reads these files, when the user opens the page or
//! presses the button that asks for them; nothing here writes one.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// A settings file larger than this is not one a person wrote.
const SETTINGS_LIMIT: u64 = 4 * 1024 * 1024;
/// `~/.claude.json` also holds what Claude Code remembers of every project.
const CLAUDE_STATE_LIMIT: u64 = 64 * 1024 * 1024;

/// The user's own Claude Code and Codex folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserHomes {
    /// `~/.claude`: settings, plugins.
    pub claude: PathBuf,
    /// `~/.claude.json`: the user's own MCP servers.
    pub claude_state: PathBuf,
    /// `~/.codex`.
    pub codex: PathBuf,
}

impl UserHomes {
    pub fn in_home(home: &Path) -> Self {
        Self {
            claude: home.join(".claude"),
            claude_state: home.join(".claude.json"),
            codex: home.join(".codex"),
        }
    }

    /// The folders a direct session's CLI uses: the login shell can move either.
    pub fn in_login_shell(home: &Path, env: &[(String, String)]) -> Self {
        let moved = |name: &str| {
            env.iter()
                .find(|(key, value)| key == name && !value.trim().is_empty())
                .map(|(_, value)| PathBuf::from(value))
        };
        let mut homes = Self::in_home(home);
        if let Some(dir) = moved("CLAUDE_CONFIG_DIR") {
            homes.claude_state = dir.join(".claude.json");
            homes.claude = dir;
        }
        if let Some(dir) = moved("CODEX_HOME") {
            homes.codex = dir;
        }
        homes
    }
}

/// The text of a file, `None` when there is none. A pipe or a device is
/// refused: reading one could wait for ever.
fn text(path: &Path, limit: u64) -> Result<Option<String>, String> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let shown = path.display();
    let about = match std::fs::metadata(path) {
        Ok(about) => about,
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => return Ok(None),
        Err(e) => return Err(format!("读不了 {shown}：{e}")),
    };
    if !about.is_file() {
        return Err(format!("{shown} 不是普通文件"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("读不了 {shown}：{e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{shown} 超过 {} MB，没有读", limit / 1024 / 1024));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{shown} 不是文字文件"))?;
    Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
}

/// Parse JSON; the message says where it goes wrong and never quotes the text,
/// which can hold a key.
pub(super) fn parse_json(text: &str) -> Result<Value, String> {
    serde_json::from_str(text)
        .map_err(|e| format!("第 {} 行第 {} 列附近不是有效的 JSON", e.line(), e.column()))
}

fn parse_toml(text: &str) -> Result<Value, String> {
    let read: toml::Value = toml::from_str(text).map_err(|e| {
        let line = e
            .span()
            .and_then(|span| text.get(..span.start))
            .map(|before| before.matches('\n').count() + 1);
        match line {
            Some(line) => format!("第 {line} 行附近不是有效的 TOML"),
            None => "不是有效的 TOML".to_string(),
        }
    })?;
    serde_json::to_value(read).map_err(|_| "不是有效的 TOML".to_string())
}

fn read(
    path: &Path,
    limit: u64,
    parse: fn(&str) -> Result<Value, String>,
) -> Result<Option<Value>, String> {
    let Some(text) = text(path, limit)? else {
        return Ok(None);
    };
    parse(&text)
        .map(Some)
        .map_err(|why| format!("读不懂 {}：{why}", path.display()))
}

/// A JSON file, `None` when there is none.
pub(super) fn json(path: &Path) -> Result<Option<Value>, String> {
    read(path, SETTINGS_LIMIT, parse_json)
}

/// `~/.claude.json`.
pub(super) fn claude_state(homes: &UserHomes) -> Result<Option<Value>, String> {
    read(&homes.claude_state, CLAUDE_STATE_LIMIT, parse_json)
}

/// A TOML file, `None` when there is none.
pub(super) fn toml(path: &Path) -> Result<Option<Value>, String> {
    read(path, SETTINGS_LIMIT, parse_toml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_shell_can_move_either_folder() {
        let home = Path::new("/h");
        assert_eq!(
            UserHomes::in_login_shell(home, &[("CODEX_HOME".into(), " ".into())]),
            UserHomes::in_home(home)
        );
        let moved = UserHomes::in_login_shell(
            home,
            &[
                ("CLAUDE_CONFIG_DIR".into(), "/c".into()),
                ("CODEX_HOME".into(), "/x".into()),
            ],
        );
        assert_eq!(moved.claude, Path::new("/c"));
        assert_eq!(moved.claude_state, Path::new("/c/.claude.json"));
        assert_eq!(moved.codex, Path::new("/x"));
    }

    /// What goes wrong is said without quoting the file, which can hold a key.
    #[test]
    fn a_file_that_cannot_be_read_says_why() {
        let dir = std::env::temp_dir().join(format!("aeroric-config-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.json");
        assert_eq!(json(&file), Ok(None));
        assert_eq!(json(&file.join("below")), Ok(None));
        assert!(json(&dir).unwrap_err().contains("不是普通文件"));

        std::fs::write(&file, "{\n  \"key\": sk-secret\n}").unwrap();
        let said = json(&file).unwrap_err();
        assert!(said.contains("第 2 行") && !said.contains("sk-"), "{said}");
        std::fs::write(&file, "a = 1\nkey = sk-secret\n").unwrap();
        let said = toml(&file).unwrap_err();
        assert!(said.contains("第 2 行") && !said.contains("sk-"), "{said}");

        std::fs::write(&file, "\u{feff}{\"a\": 1}").unwrap();
        assert_eq!(json(&file).unwrap().unwrap()["a"], 1);
        std::fs::write(&file, [0xff, 0xfe]).unwrap();
        assert!(json(&file).unwrap_err().contains("不是文字文件"));
        let long = std::fs::File::create(&file).unwrap();
        long.set_len(SETTINGS_LIMIT + 1).unwrap();
        assert!(json(&file).unwrap_err().contains("超过 4 MB"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
