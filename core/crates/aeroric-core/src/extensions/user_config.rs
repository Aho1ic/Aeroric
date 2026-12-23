//! Where the user's own Claude Code and Codex keep their settings, and reading
//! them. Aeroric only reads these files, when the user opens the page or
//! presses the button that asks for them; nothing here writes one. A launch
//! takes names from them, and from the files omp reads its variables in.

use std::collections::BTreeSet;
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

/// The names of the MCP servers in these Codex `config.toml` files; none from
/// one that is missing or cannot be read. Codex merges a server it is given for
/// a session into its own of that name, key by key: a `url` and a `command`
/// then start no session, and two URLs send the user's own key to ours
/// (`config/src/merge.rs`, `mcp_types.rs`).
pub fn codex_server_names(files: &[PathBuf]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for file in files {
        let config = toml(file).ok().flatten().unwrap_or_default();
        let servers = config.get("mcp_servers").and_then(Value::as_object);
        names.extend(
            servers
                .into_iter()
                .flat_map(|servers| servers.keys().cloned()),
        );
    }
    names
}

/// The names of the variables an omp process started with `env` has: those, and
/// those of the `.env` files omp reads by itself, in its own folder, in the
/// folder it is started in (Bun reads the variants there too) and in the user's
/// home (`packages/utils/src/env.ts`). More names than there are does no harm.
pub fn omp_variables(
    env: &[(String, String)],
    agent_dir: Option<&Path>,
    cwd: Option<&Path>,
) -> BTreeSet<String> {
    let set = |name: &str| {
        let mut held = env
            .iter()
            .filter(|(key, value)| key == name && !value.is_empty());
        held.next_back().map(|(_, value)| value.as_str())
    };
    let mut files: Vec<PathBuf> = agent_dir.iter().map(|dir| dir.join(".env")).collect();
    if let Some(home) = set("HOME").map(Path::new) {
        let own = home.join(set("PI_CONFIG_DIR").unwrap_or(".omp"));
        files.extend([own.join(".env"), home.join(".env")]);
    }
    let project = cwd.and_then(|dir| std::fs::read_dir(dir).ok());
    let project = project.into_iter().flatten().flatten();
    let named = project.filter(|file| file.file_name().to_string_lossy().starts_with(".env"));
    files.extend(named.map(|file| file.path()));

    let given = env.iter().filter(|(_, value)| !value.is_empty());
    let mut names: BTreeSet<String> = given.map(|(name, _)| name.clone()).collect();
    for file in files {
        let text = text(&file, SETTINGS_LIMIT).ok().flatten();
        for (before, _) in text
            .iter()
            .flat_map(|t| t.lines())
            .filter_map(|l| l.split_once('='))
        {
            let name = before.trim();
            let name = name.strip_prefix("export ").unwrap_or(name).trim();
            // omp reads its own settings under both spellings.
            names.extend(name.strip_prefix("OMP_").map(|rest| format!("PI_{rest}")));
            names.insert(name.to_string());
        }
    }
    names
}

/// The `config.toml` files Codex reads for a session in `cwd` beside the one in
/// its own folder: one in each folder from the repository's top down
/// (`config/src/loader/mod.rs`).
pub fn codex_project_files(cwd: &Path) -> Vec<PathBuf> {
    let top = cwd.ancestors().find(|dir| dir.join(".git").exists());
    let top = top.unwrap_or(cwd);
    cwd.ancestors()
        .take_while(|dir| dir.starts_with(top))
        .map(|dir| dir.join(".codex/config.toml"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_names_of_codex_servers_are_read() {
        let dir = std::env::temp_dir().join(format!("aeroric-codex-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, text: &str| {
            let path = dir.join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        let files = [
            file(
                "user.toml",
                "[mcp_servers.web]\nurl = \"https://x.dev\"\nhttp_headers = { K = \"h-secret\" }\n[mcp_servers.docs]\ncommand = \"d\"\n",
            ),
            file("project.toml", "[mcp_servers.db]\ncommand = \"db\"\nenabled = false\n"),
            file("broken.toml", "[mcp_servers"),
            file("other.toml", "mcp_servers = 3\n"),
            dir.join("missing.toml"),
        ];
        let names: Vec<String> = codex_server_names(&files).into_iter().collect();
        assert_eq!(names, ["db", "docs", "web"]);
        assert!(codex_server_names(&files[2..]).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_projects_codex_files_reach_up_to_the_repositorys_top() {
        let dir = std::env::temp_dir().join(format!("aeroric-codex-{}", uuid::Uuid::new_v4()));
        let inner = dir.join("repo/app/web");
        std::fs::create_dir_all(&inner).unwrap();
        let file = |at: &Path| at.join(".codex/config.toml");
        assert_eq!(codex_project_files(&inner), [file(&inner)], "no repository");
        // A worktree's `.git` is a file.
        std::fs::write(dir.join("repo/.git"), "gitdir: x").unwrap();
        assert_eq!(
            codex_project_files(&inner),
            [
                file(&inner),
                file(&dir.join("repo/app")),
                file(&dir.join("repo"))
            ]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// omp has what it is started with and what its `.env` files name; a
    /// variable that is set and empty fills nothing in.
    #[test]
    fn omps_variables_are_its_environments_and_its_files() {
        let dir = std::env::temp_dir().join(format!("aeroric-omp-env-{}", uuid::Uuid::new_v4()));
        let write = |at: &str, text: &str| {
            let path = dir.join(at);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("home/.env", "HOME_KEY=h-secret\n");
        write("home/.omp/.env", "OMP_TOKEN = \"a\"\n");
        write("agent/.env", "AGENT_KEY=\n");
        write("work/.env", "# note\nexport DB_URL='a=b'\n\nnot a line\n");
        write("work/.env.local", "LOCAL_KEY=1\r\nOTHER_KEY=2");
        write("work/other", "NOT_READ=1\n");
        let env = [
            ("HOME".to_string(), dir.join("home").display().to_string()),
            ("OPENAI_API_KEY".into(), "sk-secret".into()),
            ("EMPTY".into(), String::new()),
        ];
        let names = |agent: Option<&Path>, cwd: Option<&Path>| -> Vec<String> {
            omp_variables(&env, agent, cwd).into_iter().collect()
        };
        assert_eq!(
            names(Some(&dir.join("agent")), Some(&dir.join("work"))),
            [
                "AGENT_KEY",
                "DB_URL",
                "HOME",
                "HOME_KEY",
                "LOCAL_KEY",
                "OMP_TOKEN",
                "OPENAI_API_KEY",
                "OTHER_KEY",
                "PI_TOKEN"
            ]
        );
        assert_eq!(
            names(None, None),
            [
                "HOME",
                "HOME_KEY",
                "OMP_TOKEN",
                "OPENAI_API_KEY",
                "PI_TOKEN"
            ]
        );
        assert!(omp_variables(&[], None, Some(&dir.join("none"))).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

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
