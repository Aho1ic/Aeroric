use super::*;

fn command(command: &str, args: &[&str], env: &[(&str, &str)]) -> PackServer {
    PackServer {
        name: "x".into(),
        command: command.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
        env: owned(env),
        ..PackServer::default()
    }
}

fn web(url: &str, headers: &[(&str, &str)]) -> PackServer {
    PackServer {
        name: "x".into(),
        url: Some(url.into()),
        headers: owned(headers),
        ..PackServer::default()
    }
}

fn owned(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    let pair = |(name, value): &(&str, &str)| (name.to_string(), value.to_string());
    pairs.iter().map(pair).collect()
}

#[test]
fn a_command_is_written_out() {
    assert_eq!(
        check_server(&command("npx", &["-y", "$HOME"], &[("A", "$B")])),
        Ok(())
    );
    // For the harness that fills it in, or for a shell that is the command.
    let filled = command("${HOME}/x", &["${A:-b}"], &[("A", "${B}")]);
    assert_eq!(check_server(&filled), Ok(()));
    for (server, why) in [
        (command(" ", &[], &[]), "没有写要运行的命令"),
        (command("a\0b", &[], &[]), "不能用的字符"),
        (command("x", &[], &[("A=B", "c")]), "变量名"),
    ] {
        let said = check_server(&server).unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    let named = |name: &str| PackServer {
        name: name.into(),
        ..command("x", &[], &[])
    };
    assert!(check_server(&named("a b")).unwrap_err().contains("字母"));
    assert!(check_server(&named("aeroric_context")).is_err());
}

#[test]
fn a_url_is_plain_and_holds_no_key() {
    for url in [
        "https://mcp.example.com/mcp?room=2",
        "HTTPS://mcp.example.com",
        "http://mcp.example.com/mcp",
        "http://[::1]:3000/mcp",
    ] {
        assert_eq!(check_server(&web(url, &[])), Ok(()), "{url}");
    }
    for (url, why) in [
        ("", "没有写网址"),
        ("mcp.example.com", "https://"),
        ("ftp://mcp.example.com", "https://"),
        ("https:mcp.example.com", "https://"),
        ("https://", "https://"),
        ("https://x.dev/a u-secret", "空格"),
        ("https://x.dev/a\nu-secret", "空格"),
        ("https://x.dev/${KEY}", "${变量}"),
        ("https://me:u-secret@x.dev", "请求头里"),
        ("https://u-secret@x.dev", "请求头里"),
        ("https://x.dev/mcp?token=u-secret", "请求头里"),
        ("https://x.dev/mcp?token=••••••••", "打了码"),
    ] {
        let said = check_server(&web(url, &[])).unwrap_err();
        assert!(said.contains(why), "{url}: {said}");
        assert!(!said.contains("u-secret"), "{said}");
    }
    let both = PackServer {
        command: "x".into(),
        ..web("https://x.dev", &[])
    };
    assert!(check_server(&both).unwrap_err().contains("只能留一个"));
}

/// Headers over plain http stay on this Mac or its own network.
#[test]
fn a_public_address_takes_headers_only_over_https() {
    let key = [("X-Key", "h-secret")];
    for host in [
        "localhost:3000",
        "app.localhost",
        "nas.local",
        "NAS.local.",
        "nas:3000",
        "127.0.0.1",
        "10.1.2.3",
        "192.168.0.10:8080",
        "172.16.0.1",
        "[::1]",
        "[fd00::1]",
    ] {
        let url = format!("http://{host}/mcp");
        assert_eq!(check_server(&web(&url, &key)), Ok(()), "{url}");
    }
    for host in [
        "x.dev",
        "8.8.8.8",
        "localhost.x.dev",
        "nas.lan",
        "[2606:4700::1]",
    ] {
        let url = format!("http://{host}/mcp");
        let said = check_server(&web(&url, &key)).unwrap_err();
        assert!(
            said.contains("https") && !said.contains("h-secret"),
            "{said}"
        );
        assert_eq!(check_server(&web(&url, &[])), Ok(()), "{url}");
        let url = format!("https://{host}/mcp");
        assert_eq!(check_server(&web(&url, &key)), Ok(()), "{url}");
    }
}

#[test]
fn a_header_is_one_every_harness_sends_as_it_is() {
    let check = |headers: &[(&str, &str)]| check_server(&web("https://x.dev/mcp", headers));
    assert_eq!(
        check(&[
            ("Authorization", "Bearer a.b-c/d=="),
            ("X_Team", "a $B {c}! d")
        ]),
        Ok(())
    );
    // A header without a value is asked about apart.
    let empty = web("https://x.dev/mcp", &[("X-A", "1"), ("X-B", " ")]);
    assert_eq!(check_server(&empty), Ok(()));
    assert_eq!(header_without_value(&empty), Some("X-B"));
    for (headers, why) in [
        (&[("", "h-secret")][..], "名字只能用"),
        (&[("Authorization: Bearer h-secret", "")], "名字只能用"),
        (&[("X Key", "h-secret")], "名字只能用"),
        (&[("X-密钥", "h-secret")], "名字只能用"),
        (&[("Content-Type", "h-secret")], "协议自己用的"),
        (&[("MCP-Session-Id", "h-secret")], "协议自己用的"),
        (&[("X-Key", "h-secret"), ("x-key", "b")], "写了两次"),
        (&[("X-Key", "h-secret\nX-Other: 1")], "一行"),
        (&[("X-Key", "h-secret\t")], "一行"),
        (&[("X-Key", "h-secret 团队")], "一行"),
        (&[("X-Key", "h-secret ${A}")], "${变量}"),
        (&[("X-Key", "!cat h-secret")], "! 开头"),
        (&[("X-Key", "•••••••• h-secret")], "打了码"),
    ] {
        let said = check(headers).unwrap_err();
        assert!(said.contains(why), "{headers:?}: {said}");
        assert!(!said.contains("h-secret"), "{said}");
    }
}

/// omp runs a value that starts with `!` and takes a variable's name as what is
/// in it; the reason says which value, and not what it is.
#[test]
fn a_value_omp_would_change_is_named() {
    let set = BTreeSet::from(["OPENAI_API_KEY".to_string()]);
    let by_url = |value: &str| web("https://x.dev", &[("A", "1"), ("X-Key", value)]);
    let run = |value: &str| command("x", &["OPENAI_API_KEY"], &[("KEY", value)]);
    for as_it_is in ["openai_api_key", "Bearer OPENAI_API_KEY", "OTHER", "a!"] {
        assert_eq!(changed_by_omp(&by_url(as_it_is), &set), None, "{as_it_is}");
        assert_eq!(changed_by_omp(&run(as_it_is), &set), None, "{as_it_is}");
    }
    for changed in ["OPENAI_API_KEY", "!say hi"] {
        for (server, what) in [
            (by_url(changed), "请求头 X-Key"),
            (run(changed), "变量 KEY"),
        ] {
            let said = changed_by_omp(&server, &set).unwrap();
            assert!(said.contains(what) && !said.contains(changed), "{said}");
        }
    }
}

#[test]
fn an_origin_is_scheme_host_and_port() {
    let one = "https://x.dev/mcp?a=1";
    for same in ["https://x.dev", "https://X.dev:443/other"] {
        assert!(same_origin(one, same), "{same}");
    }
    for other in [
        "http://x.dev/mcp",
        "https://x.dev:8443/mcp",
        "https://y.dev/mcp",
        "",
    ] {
        assert!(!same_origin(one, other), "{other}");
    }
}
