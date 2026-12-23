use super::*;

/// Each way of writing a key into a command is masked; the rest of the
/// command stays readable.
#[test]
fn keys_in_a_command_are_masked() {
    for (command, shown) in [
        (
            "curl -H 'Authorization: Bearer abc.def' https://x.dev",
            "curl -H 'Authorization: Bearer ••••••••' https://x.dev",
        ),
        (
            "curl -H \"X-Api-Key: k 1\" x.dev",
            "curl -H \"X-Api-Key: ••••••••\" x.dev",
        ),
        ("API_KEY=abc ./run.sh -v", "API_KEY=•••••••• ./run.sh -v"),
        (
            "API_KEY=\"a b\" X='1' ./run",
            "API_KEY=\"••••••••\" X='1' ./run",
        ),
        ("PASSWORD='$a b' ./run", "PASSWORD='••••••••' ./run"),
        (
            "tool --token t1 --verbose --api-key=k2",
            "tool --token •••••••• --verbose --api-key=••••••••",
        ),
        ("tool --token \"t 1\" x", "tool --token \"••••••••\" x"),
        (
            "docker run --env=GH_TOKEN=t1 img",
            "docker run --env=GH_TOKEN=•••••••• img",
        ),
        (
            "psql postgres://me:p@ss@db:5432/app",
            "psql postgres://me:••••••••@db:5432/app",
        ),
        (
            "git clone https://0123456789abcdef0123@host/x.git",
            "git clone https://••••••••@host/x.git",
        ),
        (
            "curl 'https://x.dev/hook?token=t1&room=2'",
            "curl 'https://x.dev/hook?token=••••••••&room=2'",
        ),
        ("curl -u me:pw x.dev", "curl -u me:•••••••• x.dev"),
        (
            r#"notify '{"env": {"secret": "s1", "to": "me"}}'"#,
            r#"notify '{"env": {"secret": "••••••••", "to": "me"}}'"#,
        ),
        ("say sk-ant-0123456789", "say ••••••••"),
        (
            "MYSQL_PASS=hunter2 mysqldump db",
            "MYSQL_PASS=•••••••• mysqldump db",
        ),
        (
            "tool --pass hunter2 --db-pass=hunter2 -v",
            "tool --pass •••••••• --db-pass=•••••••• -v",
        ),
        (
            "SMTPPASS=p1 AWS_CREDS=c1 ./run",
            "SMTPPASS=•••••••• AWS_CREDS=•••••••• ./run",
        ),
        // A quote that is never closed.
        ("API_KEY=\"a b", "API_KEY=\"••••••••"),
        ("PASSWORD='a b", "PASSWORD='••••••••"),
    ] {
        assert_eq!(mask_command(command), shown);
    }
}

/// A command that only names a key, or has none, is shown as written.
#[test]
fn references_and_ordinary_commands_stay_readable() {
    for command in [
        "curl -H \"Authorization: Bearer $GH_TOKEN\" x.dev",
        "API_KEY=${KEY} ./run.sh",
        "tool --token $(cat /tmp/t) x",
        "PATH=/opt/bin:$PATH node hook.js --mode=fast",
        "git log --author=me https://me@example.com/x.git",
        "\"$CLAUDE_PROJECT_DIR\"/.claude/hooks/check.sh",
        "echo 做完了 && exit 0",
        "BYPASS=1 make compass=on",
    ] {
        assert_eq!(mask_command(command), command);
    }
}

/// Long text costs in proportion: before, 80 KB of `a=` took half a minute.
#[test]
fn long_text_is_masked_in_time() {
    let started = std::time::Instant::now();
    for piece in [
        "a=",
        "a:",
        "a=a:",
        "--key=",
        "://a:b@",
        "-u a:b ",
        "\"key\": ",
        "sk-",
    ] {
        let text = piece.repeat(200_000 / piece.len());
        mask_command(&text);
        mask_args(&["--env".to_string(), text]);
    }
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(30), "{took:?}");
}

#[test]
fn keys_in_arguments_are_masked_and_can_be_listed() {
    let args: Vec<String> = [
        "-y",
        "@x/server",
        "--api-key",
        "k 1",
        "--token=t=2",
        "-e",
        "DB_PASSWORD=p 3",
        "--header",
        "Authorization: Bearer abcdefg",
        "/Users/me/My Files",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(
        mask_args(&args),
        [
            "-y",
            "@x/server",
            "--api-key",
            MASK,
            "--token=••••••••",
            "-e",
            "DB_PASSWORD=••••••••",
            "--header",
            "Authorization: Bearer ••••••••",
            "/Users/me/My Files",
        ]
    );
    assert_eq!(
        secrets_in_args(&args),
        BTreeSet::from(["k 1", "t=2", "p 3", "abcdefg"].map(String::from))
    );
}

/// What a server prints is masked by the keys it was given, whole or a line
/// at a time, longest first; a short value is no key.
#[test]
fn output_is_masked_by_the_keys_given() {
    let mut secrets = secrets_in_variable("DATABASE_URL", "postgres://me:hunter22@db/app");
    assert_eq!(secrets.len(), 2);
    secrets.extend(secrets_in_variable("PRIVATE_KEY", "line-one\nline-two\n"));
    secrets.extend(secrets_in_variable("API_KEY", "abcd"));
    secrets.extend(secrets_in_variable("OTHER_KEY", "abcd1234"));
    secrets.extend(secrets_in_variable("USE_KEYCHAIN", "1"));
    assert!(secrets_in_variable("LOG_LEVEL", "debug").is_empty());
    assert_eq!(
        mask_output(
            "1 bad login hunter22 for postgres://me:hunter22@db/app\nabcd1234 abcd\nline-two",
            &secrets
        ),
        "1 bad login •••••••• for ••••••••\n•••••••• ••••••••\n••••••••"
    );
    // Not given to it, and still shaped like one; ordinary errors stay whole.
    assert_eq!(
        mask_output("key ghp_0123456789 rejected", &[]),
        "key •••••••• rejected"
    );
    // A key written inside a variable of another name, printed by itself.
    for (name, value) in [
        ("MYSQL_PASS", "hunter2-real"),
        ("GPG_PASSPHRASE", "hunter2-real"),
        ("CONFIG", "https://x.dev/mcp?api_key=hunter2-real"),
        (
            "OPENAPI_MCP_HEADERS",
            r#"{"Authorization": "Bearer hunter2-real", "V": "1"}"#,
        ),
        ("HEADERS", "X-Api-Key: hunter2-real"),
    ] {
        let secrets = secrets_in_variable(name, value);
        for said in ["denied using hunter2-real", &format!("env: {value}")] {
            let shown = mask_output(said, &secrets);
            assert!(!shown.contains("hunter2"), "{name}: {shown}");
        }
    }
    let plain = "Error: API key: not set";
    assert_eq!(mask_output(plain, &[]), plain);
}

/// A URL is masked exactly when it is refused as holding a key; any other is
/// shown, and so sent back by the page, as it is.
#[test]
fn keys_in_a_url_are_masked() {
    for (url, shown) in [
        ("https://me:pw@x.dev/mcp", "https://••••••••@x.dev/mcp"),
        ("https://me@x.dev/mcp", "https://••••••••@x.dev/mcp"),
        ("https:/me:p@w@x.dev/mcp", "https:/••••••••@x.dev/mcp"),
        (
            "https://x.dev/mcp?room=2&api_key=k1&b=3",
            "https://x.dev/mcp?room=2&api_key=••••••••&b=3",
        ),
        (
            "https://x.dev/mcp?api%5Fk%65y=k1",
            "https://x.dev/mcp?api%5Fk%65y=••••••••",
        ),
        (
            "https://x.dev/mcp?q=sk-proj-0123456789",
            "https://x.dev/mcp?q=••••••••",
        ),
        (
            "https://x.dev/mcp?q=%73k-proj-0123456789",
            "https://x.dev/mcp?q=••••••••",
        ),
        (
            "https://x.dev/mcp?ghp_0123456789ab",
            "https://x.dev/mcp?••••••••",
        ),
        (
            "https://x.dev/mcp#access_token=k1",
            "https://x.dev/mcp#access_token=••••••••",
        ),
        (
            "https://x.dev/sk-ant-0123456789/mcp",
            "https://x.dev/••••••••/mcp",
        ),
    ] {
        assert_eq!(mask_url(url), shown);
        assert!(url_holds_a_key(url), "{url}");
    }
    for url in [
        "https://x.dev/mcp",
        "http://auth:8080/mcp",
        "http://token.local:80",
        "http://[::1]:3000/mcp?room=2&token=",
        "https://x.dev/@scope/mcp?mode=read&&v=%E4%B8%AD",
        "",
    ] {
        assert_eq!(mask_url(url), url);
        assert!(!url_holds_a_key(url), "{url}");
    }
}

/// What a harness says of a server quotes its URL, and can repeat a header.
#[test]
fn what_a_harness_says_is_shown_without_keys() {
    let headers = [
        ("Authorization".to_string(), "Bearer h-secret".to_string()),
        ("X-Team".to_string(), "demo".to_string()),
    ];
    let secrets: Vec<String> = secrets_in_headers(&headers.into()).into_iter().collect();
    assert_eq!(
        mask_said(
            "error sending request for url (https://x.dev/mcp?key=k1&room=2): HTTP 500: bad key h-secret",
            &secrets
        ),
        "error sending request for url (https://x.dev/mcp?key=••••••••&room=2): HTTP 500: bad key ••••••••"
    );
    let plain = "connection to https://x.dev/mcp refused";
    assert_eq!(mask_said(plain, &secrets), plain);
}
