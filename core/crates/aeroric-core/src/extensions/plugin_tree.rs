//! 2026-12-23: the files of a plugin that is being installed, from a folder or
//! a Git commit alike. They are read into memory, where links are replaced by
//! what they lead to inside the plugin and one that leads out is refused, and
//! only then written into a folder of ours.

use std::collections::BTreeMap;
use std::path::Path;

use aeroric_protocol::packs::LeftOut;
use sha2::{Digest, Sha256};

/// More than this is not a plugin.
pub(super) const MAX_FILES: usize = 5000;
pub(super) const MAX_BYTES: u64 = 50 * 1024 * 1024;
/// How many links one path may lead through.
const MAX_LINKS: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct File {
    pub executable: bool,
    pub bytes: Vec<u8>,
}

impl File {
    /// Its text; none for one that is not UTF-8.
    pub fn text(&self) -> Option<&str> {
        let text = std::str::from_utf8(&self.bytes).ok()?;
        Some(text.trim_start_matches('\u{feff}'))
    }
}

/// Files by their path from the plugin's folder, `/` between the names.
pub(super) type Files = BTreeMap<String, File>;

#[derive(Debug, Default)]
pub(super) struct Tree {
    pub files: Files,
    pub left_out: Vec<LeftOut>,
}

/// One entry as its source lists it, before any file is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    File {
        size: u64,
        executable: bool,
    },
    /// Where it leads, as it is written.
    Link(String),
    Submodule,
}

pub(super) type Listing = BTreeMap<String, Entry>;

pub(super) fn left_out(kind: &str, name: &str, reason: impl Into<String>) -> LeftOut {
    LeftOut {
        kind: kind.into(),
        name: super::secret_text::cut(name, 200),
        reason: reason.into(),
    }
}

/// `path` as names inside the plugin (empty for its own folder), or `None`
/// when it leads out of it.
pub(super) fn inside(path: &str) -> Option<String> {
    if path.starts_with(['/', '~']) || path.contains(['\0', '\\']) {
        return None;
    }
    let mut at: Vec<&str> = Vec::new();
    for name in path.split('/') {
        match name {
            "" | "." => {}
            ".." => {
                at.pop()?;
            }
            name => at.push(name),
        }
    }
    Some(at.join("/"))
}

fn too_many() -> String {
    format!("超过 {MAX_FILES} 个文件，不像一个插件")
}

/// Names that stay where they are put: a repository can hold any bytes.
fn plain(path: &str) -> bool {
    path.split('/').all(|name| {
        !matches!(name, "" | "." | "..")
            && !name.eq_ignore_ascii_case(".git")
            && name.len() <= 255
            && !name.chars().any(char::is_control)
    })
}

/// Whether `path` is below `folder`, and how it is called there.
pub(super) fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    if folder.is_empty() {
        return Some(path);
    }
    path.strip_prefix(folder)?.strip_prefix('/')
}

/// Read the files of `listing` through `read`. Counted and measured before the
/// first one is read. `go_on` answers an error once the user has cancelled.
pub(super) fn gather(
    listing: &Listing,
    read: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
    go_on: &dyn Fn() -> Result<(), String>,
) -> Result<Tree, String> {
    if listing.len() > MAX_FILES {
        return Err(too_many());
    }
    if let Some(path) = listing.keys().find(|path| !plain(path)) {
        return Err(format!("里面有不能用的文件名：{}", path.escape_debug()));
    }
    let mut placing = Placing {
        listing,
        found: BTreeMap::new(),
        placed: 0,
        bytes: 0,
        left_out: Vec::new(),
    };
    for path in listing.keys() {
        placing.place(path, path.clone(), &mut Vec::new())?;
    }
    let mut tree = Tree {
        left_out: placing.left_out,
        ..Tree::default()
    };
    for (path, from) in placing.found {
        go_on()?;
        let Some(Entry::File { executable, .. }) = listing.get(&from) else {
            continue;
        };
        let bytes = read(&from)?;
        if bytes.len() < 1024 && bytes.starts_with(b"version https://git-lfs.github.com/spec/") {
            let why = "存在 Git LFS 里，没有取到它的内容";
            tree.left_out.push(left_out("file", &path, why));
            continue;
        }
        let executable = *executable;
        tree.files.insert(path, File { executable, bytes });
    }
    Ok(tree)
}

struct Placing<'a> {
    listing: &'a Listing,
    /// Each file of the plugin, and the one its content comes from.
    found: BTreeMap<String, String>,
    /// How many entries were put somewhere: links to folders of links could
    /// go on for ever.
    placed: usize,
    bytes: u64,
    left_out: Vec<LeftOut>,
}

impl Placing<'_> {
    /// Put the entry `from` at `path`. `within`: the folders that links are
    /// being replaced by now; one that comes back to them has no end.
    fn place(&mut self, from: &str, path: String, within: &mut Vec<String>) -> Result<(), String> {
        self.placed += 1;
        if self.placed > MAX_FILES {
            return Err(too_many());
        }
        match &self.listing[from] {
            Entry::File { size, .. } => {
                self.bytes += size;
                self.found.insert(path, from.to_string());
                if self.bytes > MAX_BYTES {
                    return Err(format!("超过 {} MB，不能装", MAX_BYTES / 1024 / 1024));
                }
            }
            Entry::Submodule => {
                let why = "是 Git 子模块，没有取它的内容";
                self.left_out.push(left_out("submodule", &path, why));
            }
            Entry::Link(_) => {
                let to = self.follow(from)?;
                if self.listing.contains_key(&to) {
                    return self.place(&to, path, within);
                }
                let start = format!("{to}/");
                let from_there = self.listing.range(start.clone()..).map(|(entry, _)| entry);
                let inside: Vec<&String> = from_there
                    .take_while(|entry| entry.starts_with(&start))
                    .collect();
                if within.contains(&to) || below(from, &to).is_some() || within.len() > MAX_LINKS {
                    return Err(format!("{path} 是指回上层文件夹的链接，不能装"));
                }
                if inside.is_empty() {
                    let why = "是一个链接，指向的文件不存在";
                    self.left_out.push(left_out("file", &path, why));
                }
                within.push(to.clone());
                for entry in inside {
                    let name = below(entry, &to).unwrap_or(entry);
                    self.place(entry, format!("{path}/{name}"), within)?;
                }
                within.pop();
            }
        }
        Ok(())
    }

    /// Where the link `from` ends, by the names in the listing alone: nothing
    /// on the disk is asked, so nothing outside can be reached.
    fn follow(&self, from: &str) -> Result<String, String> {
        let out = || format!("{from} 是指向插件外面的链接，不能装");
        let mut at: Vec<String> = from.split('/').map(str::to_string).collect();
        let last = at.pop().unwrap_or_default();
        let mut waiting = vec![last];
        let mut links = 0;
        while let Some(name) = waiting.pop() {
            match name.as_str() {
                "" | "." => continue,
                ".." => {
                    at.pop().ok_or_else(out)?;
                    continue;
                }
                _ => at.push(name),
            }
            if let Some(Entry::Link(to)) = self.listing.get(&at.join("/")) {
                links += 1;
                if to.starts_with('/') {
                    return Err(out());
                }
                if links > MAX_LINKS {
                    return Err(format!("{from} 是一个绕圈的链接，不能装"));
                }
                at.pop();
                waiting.extend(to.split('/').rev().map(str::to_string));
            }
        }
        Ok(at.join("/"))
    }
}

/// The files of the folder `root`. What Git keeps for itself and what the
/// Finder leaves behind are not the plugin's.
pub(super) fn folder(root: &Path, go_on: &dyn Fn() -> Result<(), String>) -> Result<Tree, String> {
    let mut listing = Listing::new();
    list(root, "", &mut listing, go_on)?;
    let mut read = |path: &str| {
        let file = root.join(path);
        std::fs::read(&file).map_err(|e| format!("读不了 {}：{e}", file.display()))
    };
    gather(&listing, &mut read, go_on)
}

fn list(
    dir: &Path,
    at: &str,
    listing: &mut Listing,
    go_on: &dyn Fn() -> Result<(), String>,
) -> Result<(), String> {
    go_on()?;
    let failed = |e: std::io::Error| format!("读不了 {}：{e}", dir.display());
    for entry in std::fs::read_dir(dir).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| format!("{} 里有读不懂的文件名", dir.display()))?;
        if matches!(name, ".git" | ".DS_Store") {
            continue;
        }
        let path = match at {
            "" => name.to_string(),
            at => format!("{at}/{name}"),
        };
        let about = entry.metadata().map_err(failed)?;
        if about.is_dir() {
            list(&entry.path(), &path, listing, go_on)?;
        } else if about.is_symlink() {
            let to = std::fs::read_link(entry.path()).map_err(failed)?;
            listing.insert(path, Entry::Link(to.to_string_lossy().into_owned()));
        } else if about.is_file() {
            let (size, executable) = (about.len(), executable(&about));
            listing.insert(path, Entry::File { size, executable });
        }
        if listing.len() > MAX_FILES {
            return Err(too_many());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn executable(about: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    about.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_about: &std::fs::Metadata) -> bool {
    false
}

/// A SHA-256 over every file's path, whether it can be run, and its content,
/// then over `said`: what the plugin's marketplace says of it.
pub(super) fn digest(files: &Files, said: &str) -> String {
    let mut all = Sha256::new();
    for (path, file) in files {
        all.update(path.as_bytes());
        all.update([0, u8::from(file.executable)]);
        all.update(Sha256::digest(&file.bytes));
    }
    all.update([0]);
    all.update(said.as_bytes());
    format!("{:x}", all.finalize())
}

/// Write `files` into the new folder `to`.
pub(super) fn write(files: &Files, to: &Path) -> Result<(), String> {
    use std::io::Write;
    std::fs::create_dir_all(to).map_err(|e| format!("建不了 {}：{e}", to.display()))?;
    for (path, file) in files {
        let target = to.join(path);
        let failed = |e: std::io::Error| match e.kind() {
            // This disk does not tell `README.md` from `readme.md`.
            std::io::ErrorKind::AlreadyExists => {
                format!("有两个文件的名字在这台 Mac 上分不开：{path}")
            }
            _ => format!("写不了 {}：{e}", target.display()),
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(if file.executable { 0o755 } else { 0o644 });
        }
        options
            .open(&target)
            .and_then(|mut out| out.write_all(&file.bytes))
            .map_err(failed)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "plugin_tree_tests.rs"]
mod tests;
