use super::*;

const ON: &dyn Fn() -> Result<(), String> = &|| Ok(());

fn file(size: u64) -> Entry {
    Entry::File {
        size,
        executable: false,
    }
}

fn link(to: &str) -> Entry {
    Entry::Link(to.into())
}

fn listing(entries: &[(&str, Entry)]) -> Listing {
    let entries = entries.iter().cloned();
    entries.map(|(path, e)| (path.to_string(), e)).collect()
}

/// Each file's content is its own path.
fn gathered(entries: &[(&str, Entry)]) -> Result<Tree, String> {
    let read = &mut |path: &str| Ok(path.as_bytes().to_vec());
    gather(&listing(entries), read, ON)
}

fn contents(tree: &Tree) -> Vec<(&str, &str)> {
    let files = tree.files.iter();
    files
        .map(|(p, f)| (p.as_str(), f.text().unwrap()))
        .collect()
}

#[test]
fn links_become_what_they_lead_to() {
    let tree = gathered(&[
        ("docs/a.md", file(1)),
        ("docs/deep/b.md", file(1)),
        ("skills/x/SKILL.md", link("../../docs/a.md")),
        ("skills/x/more", link("../../docs")),
        ("skills/y", link("x")),
        ("gone.md", link("docs/none.md")),
    ])
    .unwrap();
    assert_eq!(
        contents(&tree),
        [
            ("docs/a.md", "docs/a.md"),
            ("docs/deep/b.md", "docs/deep/b.md"),
            ("skills/x/SKILL.md", "docs/a.md"),
            ("skills/x/more/a.md", "docs/a.md"),
            ("skills/x/more/deep/b.md", "docs/deep/b.md"),
            ("skills/y/SKILL.md", "docs/a.md"),
            ("skills/y/more/a.md", "docs/a.md"),
            ("skills/y/more/deep/b.md", "docs/deep/b.md"),
        ]
    );
    assert_eq!(tree.left_out.len(), 1);
    assert_eq!(tree.left_out[0].name, "gone.md");
}

#[test]
fn a_link_out_or_without_an_end_refuses_the_plugin() {
    for (to, why) in [
        ("../secret", "外面"),
        ("/etc/passwd", "外面"),
        ("docs/../../x", "外面"),
        ("up", "外面"),
        ("b", "绕圈"),
        (".", "上层"),
        ("..", "上层"),
    ] {
        let entries = [
            ("a/link", link(to)),
            ("a/b", link("link")),
            ("a/up", link("../..//x")),
            ("a/docs/x.md", file(1)),
        ];
        let said = gathered(&entries).unwrap_err();
        assert!(said.contains(why), "{to}: {said}");
    }
    // Folders of links to folders of links.
    let mut entries = vec![("z/x.md".to_string(), file(1))];
    for (folder, next) in [("a", "b"), ("b", "c"), ("c", "d"), ("d", "z")] {
        for at in 0..12 {
            entries.push((format!("{folder}/{at}"), link(&format!("../{next}"))));
        }
    }
    let read = &mut |_: &str| panic!("read a file");
    let said = gather(&entries.into_iter().collect(), read, ON).unwrap_err();
    assert!(said.contains("5000 个文件"), "{said}");
}

#[test]
fn it_is_measured_before_a_file_is_read() {
    let read = &mut |_: &str| panic!("read a file");
    let big = listing(&[("a", file(MAX_BYTES)), ("b", file(1))]);
    assert!(gather(&big, read, ON).unwrap_err().contains("50 MB"));
    let many = (0..=MAX_FILES).map(|n| (n.to_string(), file(0)));
    assert!(gather(&many.collect(), read, ON)
        .unwrap_err()
        .contains("5000 个文件"));
    // A link counts as much as what it leads to.
    let twice = listing(&[("a", file(MAX_BYTES)), ("b", link("a"))]);
    assert!(gather(&twice, read, ON).unwrap_err().contains("50 MB"));
}

#[test]
fn names_that_would_not_stay_in_place_are_refused() {
    for name in [
        "../x",
        "a/../../x",
        "a//b",
        "/etc/x",
        ".git/config",
        "a/.GIT/hooks/x",
        "a\nb",
        ".",
    ] {
        assert!(gathered(&[(name, file(1))]).is_err(), "{name:?}");
    }
    for (path, there) in [
        ("./skills/", Some("skills")),
        (".", Some("")),
        ("a/../b", Some("b")),
        ("../b", None),
        ("a/../../b", None),
        ("/b", None),
        ("~/b", None),
        ("a\\b", None),
    ] {
        assert_eq!(inside(path).as_deref(), there, "{path}");
    }
}

#[test]
fn what_git_does_not_hold_is_listed() {
    let entries = [("big.bin", file(130)), ("vendor/lib", Entry::Submodule)];
    let pointer = "version https://git-lfs.github.com/spec/v1\noid sha256:0\nsize 9\n";
    let read = &mut |_: &str| Ok(pointer.as_bytes().to_vec());
    let tree = gather(&listing(&entries), read, ON).unwrap();
    assert!(tree.files.is_empty());
    let kinds: Vec<_> = tree.left_out.iter().map(|l| (&*l.kind, &*l.name)).collect();
    assert_eq!(kinds, [("submodule", "vendor/lib"), ("file", "big.bin")]);
}

#[test]
fn the_digest_is_over_names_contents_and_the_mode() {
    let files = |path: &str, text: &str, executable| -> Files {
        let bytes = text.as_bytes().to_vec();
        [(path.to_string(), File { executable, bytes })].into()
    };
    let one = digest(&files("a", "x", false), "");
    assert_eq!(one, digest(&files("a", "x", false), ""));
    for other in [
        digest(&files("b", "x", false), ""),
        digest(&files("a", "y", false), ""),
        digest(&files("a", "x", true), ""),
        digest(&files("a", "x", false), "{}"),
    ] {
        assert_ne!(one, other);
    }
}

#[cfg(unix)]
#[test]
fn a_folder_is_read_and_written_with_its_modes() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("aeroric-tree-{}", uuid::Uuid::new_v4()));
    let from = root.join("from");
    std::fs::create_dir_all(from.join("bin")).unwrap();
    std::fs::create_dir_all(from.join(".git")).unwrap();
    std::fs::write(from.join(".git/config"), "x").unwrap();
    std::fs::write(from.join(".DS_Store"), "x").unwrap();
    std::fs::write(from.join("bin/run"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(from.join("bin/run"), PermissionsExt::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("bin/run", from.join("run")).unwrap();
    let tree = folder(&from, ON).unwrap();
    let names: Vec<&String> = tree.files.keys().collect();
    assert_eq!(names, ["bin/run", "run"]);
    let to = root.join("to");
    write(&tree.files, &to).unwrap();
    assert_eq!(folder(&to, ON).unwrap().files, tree.files);
    assert!(!std::fs::symlink_metadata(to.join("run"))
        .unwrap()
        .is_symlink());
    assert!(write(&tree.files, &to).is_err(), "never over what is there");

    std::fs::write(root.join("secret"), "x").unwrap();
    std::os::unix::fs::symlink("../secret", from.join("out")).unwrap();
    assert!(folder(&from, ON).unwrap_err().contains("外面"));
    let stopped = folder(&from, &|| Err("已取消".into()));
    assert_eq!(stopped.unwrap_err(), "已取消");
    std::fs::remove_dir_all(&root).ok();
}
