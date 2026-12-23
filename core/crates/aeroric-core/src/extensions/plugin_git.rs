//! 2026-12-23: one commit of a plugin's repository, fetched into a bare
//! repository of ours. Nothing is checked out: the files are read out of Git's
//! own store, so no filter, hook or attribute of anyone's is ever applied to
//! them. The user's Git settings count for the connection alone (a proxy, who
//! signs in); every other command runs without them.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use url::Url;

use super::mcp_probe::Group;
use super::plugin_tree::{self, Entry, Listing, Tree, MAX_BYTES};
use super::secret_text;

/// For all that one preview asks of the remote.
const TIME_LIMIT: Duration = Duration::from_secs(120);
/// A repository comes packed and whole; the plugin's own size is looked at
/// before a file of it is read.
const FETCH_LIMIT: u64 = 500 * 1024 * 1024;
const ANSWER_LIMIT: u64 = 64 * 1024 * 1024;
const REFERENCE: &str = "refs/aeroric/plugin";
pub(super) const CANCELLED: &str = "已取消";
const ACCEPTED: &str = "只收 https://、ssh://、git@主机:路径，或 GitHub 的 owner/repo";

/// What of the user's environment the connection gets.
const PASSED_ON: [&str; 21] = [
    "PATH",
    "USER",
    "LOGNAME",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "GIT_CONFIG_GLOBAL",
    "GIT_SSH_COMMAND",
    "GIT_SSL_CAINFO",
    "SSL_CERT_FILE",
    "CURL_CA_BUNDLE",
    "DEVELOPER_DIR",
    "SSH_AUTH_SOCK",
    "http_proxy",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
    "SSH_AGENT_PID",
    "GIT_SSH_VARIANT",
];

/// How Git reaches a remote.
#[derive(Clone, Debug)]
pub struct Network {
    home: PathBuf,
    env: Vec<(String, String)>,
    /// `GIT_ALLOW_PROTOCOL`: Git asks it after every rewriting of an address
    /// by the user's settings.
    pub(super) protocols: &'static str,
    pub(super) limit: Duration,
}

impl Network {
    /// `home`: the user's, for their Git settings. `env`: their environment,
    /// of which the connection gets what it needs.
    pub fn new(home: &Path, env: &[(String, String)]) -> Self {
        let mut env = env.to_vec();
        env.retain(|(name, _)| PASSED_ON.contains(&name.as_str()));
        if !env.iter().any(|(name, _)| name == "PATH") {
            let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
            env.push(("PATH".into(), path));
        }
        Self {
            home: home.to_path_buf(),
            env,
            protocols: "https:ssh",
            limit: TIME_LIMIT,
        }
    }

    /// The address as Git is given it.
    pub(super) fn address(&self, text: &str) -> Result<String, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("还没有填地址".into());
        }
        let strange = |c: char| c.is_whitespace() || c.is_control() || c == '\\';
        if text.starts_with('-') || text.chars().any(strange) {
            return Err(ACCEPTED.into());
        }
        if self.protocols.contains("file") && text.starts_with("file://") {
            return Ok(text.to_string());
        }
        if text.contains("://") {
            return by_url(text);
        }
        if let Some((who, path)) = text.split_once(':') {
            let (user, host) = who.split_once('@').ok_or(ACCEPTED)?;
            let word = |part: &str| {
                let fits = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
                !part.is_empty() && !part.starts_with('-') && part.chars().all(fits)
            };
            // `ext::` and the like are programs for Git to run.
            let fits =
                word(user) && word(host) && !path.is_empty() && !path.starts_with([':', '-']);
            return fits.then(|| text.to_string()).ok_or(ACCEPTED.into());
        }
        let mut names = text.split('/');
        let (Some(owner), Some(repo), None) = (names.next(), names.next(), names.next()) else {
            return Err(ACCEPTED.into());
        };
        let word = |name: &str, more: &str| {
            let fits = |c: char| c.is_ascii_alphanumeric() || more.contains(c);
            name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.')
                && name.chars().all(fits)
                && !matches!(name, "." | "..")
        };
        if !word(owner, "-_") || !word(repo, "-_.") {
            return Err(ACCEPTED.into());
        }
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        Ok(format!("https://github.com/{owner}/{repo}.git"))
    }

    fn command(&self, online: bool) -> Command {
        let mut command = Command::new("git");
        command.env_clear().env("HOME", &self.home);
        // What Git says is read here.
        command.env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0");
        command.env("GIT_ALLOW_PROTOCOL", self.protocols);
        for (name, value) in &self.env {
            if online || name == "PATH" {
                command.env(name, value);
            }
        }
        if online {
            // Nobody sits at this process to answer a question.
            command
                .env("GIT_ASKPASS", "/usr/bin/false")
                .env("SSH_ASKPASS", "/usr/bin/false")
                .env("GCM_INTERACTIVE", "never");
        } else {
            command
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_ATTR_NOSYSTEM", "1");
        }
        command.args(["-c", "core.hooksPath=/dev/null", "-c", "gc.auto=0"]);
        command.args(["-c", "maintenance.auto=false", "-c", "core.fsmonitor=false"]);
        command
    }
}

fn by_url(text: &str) -> Result<String, String> {
    let url = Url::parse(text).map_err(|_| ACCEPTED)?;
    let host = url.host_str().unwrap_or_default();
    if !matches!(url.scheme(), "https" | "ssh") || host.is_empty() || host.starts_with('-') {
        return Err(ACCEPTED.into());
    }
    // With ssh the name is not a secret: `ssh://git@host/path`.
    let signed_in =
        url.password().is_some() || (url.scheme() == "https" && !url.username().is_empty());
    let without_user = format!("https://{host}{}", &text[url_path_at(text)..]);
    if signed_in || secret_text::url_holds_a_key(&without_user) {
        return Err("地址里不能带账号、密码或密钥；要登录的仓库，用 Git 里已经存好的登录".into());
    }
    if url.username().starts_with('-') || url.path().trim_matches('/').is_empty() {
        return Err(ACCEPTED.into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("地址里 ? 和 # 后面的部分去掉再试".into());
    }
    Ok(text.to_string())
}

/// Where the path begins in an address with a scheme.
fn url_path_at(text: &str) -> usize {
    let host = text.find("://").map_or(0, |at| at + 3);
    text[host..].find('/').map_or(text.len(), |at| host + at)
}

/// A branch or a tag, or a commit in full.
pub(super) fn check_reference(name: &str) -> Result<(), String> {
    let strange = |c: char| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c);
    if name.is_empty()
        || name.len() > 250
        || name.starts_with(['-', '/'])
        || name.contains("..")
        || name.contains("@{")
        || name.chars().any(strange)
    {
        return Err("分支或标签的名字不对".into());
    }
    Ok(())
}

fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// One preview's talk with a remote: its folder, and how it is stopped.
pub(super) struct Talk<'a> {
    network: &'a Network,
    url: &'a str,
    dir: &'a Path,
    stop: Arc<AtomicBool>,
    until: Instant,
}

/// What the remote has under the name that was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Tip {
    pub commit: String,
    /// Its full name there; none for a commit that was named itself.
    reference: Option<String>,
}

impl<'a> Talk<'a> {
    /// `dir`: a new folder for it alone.
    pub fn new(
        network: &'a Network,
        url: &'a str,
        dir: &'a Path,
        stop: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("建不了 {}：{e}", dir.display()))?;
        Ok(Self {
            network,
            url,
            dir,
            stop,
            until: Instant::now() + network.limit,
        })
    }

    fn online(&self) -> Command {
        let mut command = self.network.command(true);
        // Their own way to run ssh stays; without one it must not ask.
        let given = |(name, _): &(String, String)| name == "GIT_SSH_COMMAND";
        if !self.network.env.iter().any(given) && !self.has_ssh_command() {
            command.env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes");
        }
        command.current_dir(self.dir);
        command
    }

    fn has_ssh_command(&self) -> bool {
        let mut command = self.network.command(true);
        command.current_dir(self.dir);
        command.args(["config", "--get", "core.sshCommand"]);
        self.run(command, None).is_ok_and(|said| !said.is_empty())
    }

    /// The commit a branch or a tag is at now; the default branch without a
    /// name.
    pub fn tip(&self, reference: Option<&str>) -> Result<Tip, String> {
        let names = match reference {
            None => vec!["HEAD".to_string()],
            Some(commit) if is_commit(commit) => {
                return Ok(Tip {
                    commit: commit.to_ascii_lowercase(),
                    reference: None,
                })
            }
            Some(name) => {
                check_reference(name)?;
                // A tag with a note of its own points at the commit with `^{}`.
                vec![
                    format!("refs/heads/{name}"),
                    format!("refs/tags/{name}^{{}}"),
                    format!("refs/tags/{name}"),
                ]
            }
        };
        let mut command = self.online();
        command.args(["ls-remote", "--", self.url]).args(&names);
        let said = self.run(command, None)?;
        let said = String::from_utf8_lossy(&said);
        let there: Vec<(&str, &str)> = said.lines().filter_map(|l| l.split_once('\t')).collect();
        let found = names.iter().find_map(|name| {
            let (commit, _) = there.iter().find(|(_, there)| there == name)?;
            is_commit(commit).then(|| Tip {
                commit: commit.to_string(),
                reference: Some(name.trim_end_matches("^{}").to_string()),
            })
        });
        found.ok_or_else(|| match reference {
            Some(name) => format!("仓库里没有叫 {name} 的分支或标签"),
            None => "这个仓库是空的".to_string(),
        })
    }

    /// Fetch that commit alone, without its history.
    pub fn fetch(&self, tip: &Tip) -> Result<Commit<'_, 'a>, String> {
        let mut init = self.network.command(false);
        init.args(["init", "--quiet", "--bare", "--template="]);
        if tip.commit.len() == 64 {
            init.arg("--object-format=sha256");
        }
        init.arg("repo");
        init.current_dir(self.dir);
        self.run(init, None)?;
        let repo = self.dir.join("repo");
        let fetch = |from: &str| {
            let mut command = self.online();
            // Named, for the user can have Git refuse a bare one it only finds.
            command.current_dir(&repo).env("GIT_DIR", &repo);
            command.args(["-c", "fetch.fsckObjects=true", "fetch", "--quiet"]);
            command.args(["--depth=1", "--no-tags", "--no-recurse-submodules"]);
            command.args(["--no-write-fetch-head", "--", self.url]);
            command.arg(format!("+{from}:{REFERENCE}"));
            self.run(command, Some(&repo))
        };
        // Not every host gives out a commit by its number.
        let fetched = fetch(&tip.commit).or_else(|why| match &tip.reference {
            Some(name) if why != CANCELLED && Instant::now() < self.until => fetch(name),
            _ => Err(why),
        });
        fetched?;
        let commit = Commit { talk: self, repo };
        let mut check = commit.git();
        check.args(["rev-parse", "--verify", &format!("{REFERENCE}^{{commit}}")]);
        let got = self.run(check, None)?;
        if String::from_utf8_lossy(&got).trim() != tip.commit {
            return Err("仓库刚刚有了新的提交，再试一次".into());
        }
        Ok(commit)
    }

    /// The commit that a [`Talk`] in `dir` fetched.
    pub fn fetched_before(&self, dir: PathBuf) -> Commit<'_, 'a> {
        Commit {
            talk: self,
            repo: dir.join("repo"),
        }
    }

    /// Run Git to its end and answer what it printed. Its output goes to files:
    /// a program it leaves behind can hold a pipe open for ever. `grows`: the
    /// folder that is filled meanwhile.
    fn run(&self, mut command: Command, grows: Option<&Path>) -> Result<Vec<u8>, String> {
        let (out, err) = (self.dir.join("out"), self.dir.join("err"));
        let file = |path: &Path| std::fs::File::create(path).map_err(|e| e.to_string());
        command
            .stdin(Stdio::null())
            .stdout(file(&out)?)
            .stderr(file(&err)?);
        crate::runtime::subprocess::configure_terminable_process_tree(&mut command);
        let mut child = command.spawn().map_err(not_started)?;
        // Whatever is left of it is killed on every way out of here.
        let group = Group(Some(child.id()));
        let mut look = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            let mut why = self.over();
            if why.is_none() && look.elapsed() > Duration::from_millis(500) {
                look = Instant::now();
                if grows.is_some_and(|dir| size_of(dir) > FETCH_LIMIT) {
                    let limit = FETCH_LIMIT / 1024 / 1024;
                    why = Some(format!("仓库超过 {limit} MB，没有取"));
                }
            }
            if let Some(why) = why {
                drop(group);
                let _ = child.wait();
                return Err(why);
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        drop(group);
        if !status.success() {
            return Err(self.explain(&read_up_to(&err, 64 * 1024)));
        }
        if std::fs::metadata(&out).map_or(0, |about| about.len()) > ANSWER_LIMIT {
            return Err("仓库里的文件太多，不像一个插件".into());
        }
        std::fs::read(&out).map_err(|e| e.to_string())
    }

    /// Why it has to stop now.
    fn over(&self) -> Option<String> {
        if self.stop.load(Ordering::SeqCst) {
            return Some(CANCELLED.into());
        }
        let late = Instant::now() >= self.until;
        late.then(|| format!("{} 秒内没有取完，已停止", self.network.limit.as_secs()))
    }

    /// What Git said, for the user.
    fn explain(&self, said: &[u8]) -> String {
        let said = String::from_utf8_lossy(said);
        let any = |parts: &[&str]| parts.iter().any(|part| said.contains(part));
        let known = if any(&["Host key verification failed"]) {
            "还没有连过这台主机：先在终端里用 ssh 连一次，确认它的指纹"
        } else if any(&[
            "could not read Username",
            "could not read Password",
            "Authentication failed",
            "Permission denied (",
            "terminal prompts disabled",
            "unable to read askpass",
            "Repository not found",
            "' not found",
            "does not appear to be a git repository",
        ]) {
            "找不到这个仓库，或者要登录才能看。私有仓库要先在 Git 里存好登录"
        } else if any(&["not allowed"]) && any(&["transport '", "protocol '"]) {
            ACCEPTED
        } else if any(&["Could not resolve host", "Could not resolve hostname"]) {
            "找不到这台主机，看看地址和网络"
        } else if any(&[
            "Failed to connect",
            "Connection refused",
            "Connection timed out",
        ]) {
            "连不上这台主机，看看网络和代理"
        } else {
            let mut lines = said.lines().rev().map(str::trim);
            let last = lines.find(|line| !line.is_empty());
            let last = last.unwrap_or("没有说原因");
            let last = secret_text::cut(&secret_text::mask_said(last, &[]), 200);
            return format!("Git 没有成功：{last}");
        };
        known.to_string()
    }
}

fn not_started(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "这台 Mac 上没有 Git".into(),
        _ => format!("启动不了 Git：{e}"),
    }
}

fn read_up_to(file: &Path, limit: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Ok(file) = std::fs::File::open(file) {
        let _ = file.take(limit).read_to_end(&mut bytes);
    }
    bytes
}

fn size_of(dir: &Path) -> u64 {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.metadata() {
            Ok(about) if about.is_dir() => size_of(&entry.path()),
            Ok(about) => about.len(),
            Err(_) => 0,
        })
        .sum()
}

/// A fetched commit.
pub(super) struct Commit<'t, 'a> {
    talk: &'t Talk<'a>,
    repo: PathBuf,
}

impl Commit<'_, '_> {
    fn git(&self) -> Command {
        let mut command = self.talk.network.command(false);
        command.current_dir(&self.repo).env("GIT_DIR", &self.repo);
        command
    }

    /// One file at the top of the repository, if it is there.
    pub fn file(&self, path: &str) -> Result<Option<plugin_tree::File>, String> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let Ok((listing, ids)) = self.list(folder) else {
            return Ok(None);
        };
        let Some(Entry::File { size, .. }) = listing.get(name) else {
            return Ok(None);
        };
        if *size > MAX_BYTES {
            return Err(format!("{path} 太大了，没有读"));
        }
        let bytes = Objects::open(self)?.read(&ids[name])?;
        Ok(Some(plugin_tree::File {
            executable: false,
            bytes,
        }))
    }

    /// The files of `folder`, the whole repository when it is empty.
    pub fn tree(&self, folder: &str) -> Result<Tree, String> {
        let (listing, ids) = self.list(folder).map_err(|why| match self.talk.over() {
            Some(why) => why,
            None if folder.is_empty() => why,
            None => format!("仓库里没有 {folder} 这个文件夹"),
        })?;
        let mut objects = Objects::open(self)?;
        let go_on = || self.talk.over().map_or(Ok(()), Err);
        plugin_tree::gather(&listing, &mut |path| objects.read(&ids[path]), &go_on)
    }

    fn list(&self, folder: &str) -> Result<(Listing, Ids), String> {
        let mut command = self.git();
        command.args(["ls-tree", "-r", "-l", "-z", "--full-tree"]);
        command.arg(format!("{REFERENCE}:{folder}"));
        let said = self.talk.run(command, None)?;
        let mut listing = Listing::new();
        let mut ids = Ids::new();
        let mut links = Vec::new();
        for line in said
            .split(|byte| *byte == 0)
            .filter(|line| !line.is_empty())
        {
            let line = std::str::from_utf8(line).map_err(|_| "仓库里有读不懂的文件名")?;
            let (about, path) = line.split_once('\t').ok_or("读不懂仓库里的文件列表")?;
            let about: Vec<&str> = about.split_whitespace().collect();
            let [mode, kind, id, size] = about[..] else {
                return Err("读不懂仓库里的文件列表".into());
            };
            let entry = match (mode, kind) {
                ("160000", _) | (_, "commit") => Entry::Submodule,
                ("120000", _) => {
                    links.push(path.to_string());
                    Entry::Link(String::new())
                }
                _ => Entry::File {
                    size: size.parse().map_err(|_| "读不懂仓库里的文件列表")?,
                    executable: mode == "100755",
                },
            };
            listing.insert(path.to_string(), entry);
            ids.insert(path.to_string(), id.to_string());
        }
        if links.len() > plugin_tree::MAX_FILES {
            return Err("里面的链接太多，不像一个插件".into());
        }
        if !links.is_empty() {
            let mut objects = Objects::open(self)?;
            for path in links {
                let to = objects.read(&ids[&path])?;
                let to = String::from_utf8(to).map_err(|_| format!("读不懂链接 {path}"))?;
                listing.insert(path, Entry::Link(to));
            }
        }
        Ok((listing, ids))
    }
}

/// The number of each file's content.
type Ids = std::collections::BTreeMap<String, String>;

/// `git cat-file --batch`: contents by their number, as they are stored.
struct Objects {
    child: std::process::Child,
    ask: std::process::ChildStdin,
    answer: BufReader<std::process::ChildStdout>,
    _group: Group,
}

impl Objects {
    fn open(commit: &Commit) -> Result<Self, String> {
        let mut command = commit.git();
        command
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        crate::runtime::subprocess::configure_terminable_process_tree(&mut command);
        let mut child = command.spawn().map_err(not_started)?;
        let group = Group(Some(child.id()));
        let (Some(ask), Some(answer)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("接不上 Git 的输入输出".into());
        };
        Ok(Self {
            child,
            ask,
            answer: BufReader::new(answer),
            _group: group,
        })
    }

    fn read(&mut self, id: &str) -> Result<Vec<u8>, String> {
        let failed = |e: std::io::Error| format!("读不了仓库里的文件：{e}");
        writeln!(self.ask, "{id}").map_err(failed)?;
        let mut about = String::new();
        self.answer.read_line(&mut about).map_err(failed)?;
        let size = match about.split_whitespace().collect::<Vec<_>>()[..] {
            [_, "blob", size] => size.parse::<u64>().ok(),
            _ => None,
        };
        let size = size.filter(|size| *size <= MAX_BYTES);
        let size = size.ok_or("读不了仓库里的文件")?;
        // The content, and the line break behind it.
        let mut bytes = vec![0; size as usize + 1];
        self.answer.read_exact(&mut bytes).map_err(failed)?;
        bytes.pop();
        Ok(bytes)
    }
}

impl Drop for Objects {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
#[path = "plugin_git_tests.rs"]
pub(super) mod tests;
