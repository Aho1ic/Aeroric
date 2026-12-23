//! The servers are small shell scripts in a scratch folder; nothing here
//! starts a real MCP server or reads the login shell.

use std::path::PathBuf;

use super::*;

/// Generous: the machine may be busy building.
const LONG: Duration = Duration::from_secs(30);
const HELLO: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"假服务器","version":"1.2.3"}}}"#;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("aeroric-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// A server that notes its pid and a child's, then runs `script`.
    fn server(&self, script: &str) -> PackServer {
        let file = self.0.join("server.sh");
        std::fs::write(
            &file,
            format!("echo $$ > pids\nsleep 300 &\necho $! >> pids\n{script}\n"),
        )
        .unwrap();
        PackServer {
            name: "fake".into(),
            command: "sh".into(),
            args: vec![file.to_string_lossy().into_owned()],
            enabled: true,
            ..PackServer::default()
        }
    }

    /// Answers `initialize` with [`HELLO`] and `tools/list` with `tools`.
    fn answering(&self, tools: &str) -> PackServer {
        self.server(&format!(
            "while IFS= read -r line; do case \"$line\" in\n\
             *'\"initialize\"'*) echo '{HELLO}';;\n\
             *'\"tools/list\"'*) {tools};;\n\
             esac; done"
        ))
    }

    fn pids(&self) -> Vec<i32> {
        std::fs::read_to_string(self.0.join("pids"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.parse().ok())
            .collect()
    }

    async fn started(&self) {
        while self.pids().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Neither the server nor its child runs any more.
    fn assert_all_gone(&self) {
        let pids = self.pids();
        assert_eq!(pids.len(), 2, "the server started");
        // SAFETY: signal 0 only asks whether the process exists.
        let alive = |pid: &i32| unsafe { libc::kill(*pid, 0) == 0 };
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while pids.iter().any(alive) {
            assert!(std::time::Instant::now() < until, "still running: {pids:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn env() -> Vec<(String, String)> {
    vec![("PATH".into(), "/usr/bin:/bin".into())]
}

async fn run(scratch: &Scratch, server: &PackServer, limit: Duration) -> ServerTest {
    let (_keep, cancel) = watch::channel(false);
    probe(server, &env(), &scratch.0, limit, cancel).await
}

/// A server that chatters, asks and notifies between its answers, and lists
/// its tools over two pages, is listed in full; nothing of it is left running.
#[tokio::test]
async fn a_good_server_lists_its_tools() {
    let scratch = Scratch::new();
    let server = scratch.server(&format!(
        "echo 'starting up…'\necho '{{\"half\": '\n\
         while IFS= read -r line; do printf '%s\\n' \"$line\" >> heard; case \"$line\" in\n\
         *'\"initialize\"'*)\n\
           echo '{{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\",\"params\":{{}}}}'\n\
           echo '{{\"jsonrpc\":\"2.0\",\"id\":\"p\",\"method\":\"ping\"}}'\n\
           echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"roots/list\"}}'\n\
           echo '{HELLO}';;\n\
         *'\"cursor\":\"b\"'*) echo '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"tools\":[{{\"name\":\"two\",\"title\":\"第二个\"}}]}}}}';;\n\
         *'\"tools/list\"'*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"nextCursor\":\"b\",\"tools\":[{{\"name\":\"one\",\"description\":\"\\n 查议题 \\n更多\"}},{{\"nameless\":1}}]}}}}';;\n\
         esac; done"
    ));
    let test = run(&scratch, &server, LONG).await;
    assert!(test.ok && !test.cancelled, "{test:?}");
    assert_eq!((test.stage, &test.error), (TestStage::Done, &None));
    assert_eq!(test.server_name.as_deref(), Some("假服务器"));
    assert_eq!(test.server_version.as_deref(), Some("1.2.3"));
    let tools: Vec<(&str, &str)> = test
        .tools
        .iter()
        .map(|t| (t.name.as_str(), t.description.as_str()))
        .collect();
    assert_eq!(tools, [("one", "查议题"), ("two", "第二个")]);
    scratch.assert_all_gone();

    let heard: Vec<Value> = std::fs::read_to_string(scratch.0.join("heard"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let about = |id: Value| {
        heard
            .iter()
            .find(|m| m["id"] == id && m.get("method").is_none())
            .cloned()
    };
    assert_eq!(about(json!("p")).unwrap()["result"], json!({}));
    assert_eq!(about(json!(1)).unwrap()["error"]["code"], json!(-32601));
    assert!(heard
        .iter()
        .any(|m| m["method"] == "notifications/initialized"));
}

/// It gets what every session hands on, its own variables and the home folder;
/// not the rest of the shell's, nor Aeroric's own tokens.
#[tokio::test]
async fn a_server_gets_what_every_session_hands_on() {
    let scratch = Scratch::new();
    let mut server = scratch.server("env > given; pwd > where; echo \"$1\" > arg; exit 0");
    server.args.push("two  words".into());
    server.env.insert("LEVEL".into(), "debug".into());
    let mut env = env();
    for (key, value) in [
        ("LANG", "zh_CN.UTF-8"),
        ("NODE_EXTRA_CA_CERTS", "/ca.pem"),
        ("LEVEL", "info"),
        ("GITHUB_PERSONAL_ACCESS_TOKEN", "from-the-shell"),
        ("AERORIC_CONTEXT_TOKEN", "t0ken"),
        ("OPENAI_API_KEY", "aeroric-task-0123"),
    ] {
        env.push((key.into(), value.into()));
    }
    let (_keep, cancel) = watch::channel(false);
    probe(&server, &env, &scratch.0, LONG, cancel).await;
    let given = std::fs::read_to_string(scratch.0.join("given")).unwrap();
    let line = |wanted: &str| given.lines().any(|line| line == wanted);
    assert!(line("LANG=zh_CN.UTF-8") && line("LEVEL=debug"), "{given}");
    assert!(line("NODE_EXTRA_CA_CERTS=/ca.pem") && !given.contains("from-the-shell"));
    assert!(line(&format!("HOME={}", scratch.0.display())));
    assert!(!given.contains("t0ken") && !given.contains("aeroric-task-"));
    // The test's own environment is not passed on either.
    assert!(!given.contains("CARGO"), "{given}");
    let wrote = |name: &str| std::fs::read_to_string(scratch.0.join(name)).unwrap();
    assert_eq!(
        wrote("where").trim(),
        scratch.0.canonicalize().unwrap().to_string_lossy()
    );
    assert_eq!(wrote("arg"), "two  words\n");
}

/// A server that misses a variable the user's shell has says so in its own
/// words; the answer adds where it went, without its value.
#[tokio::test]
async fn a_variable_only_the_shell_has_is_named_when_the_server_misses_it() {
    let scratch = Scratch::new();
    let mut env = env();
    for (key, value) in [
        ("GITHUB_PERSONAL_ACCESS_TOKEN", "from-the-shell"),
        ("HTTPS_PROXY", "http://127.0.0.1:1"),
        ("UNRELATED", "x"),
    ] {
        env.push((key.into(), value.into()));
    }
    let said = |script: &'static str, limit| {
        let (scratch, env) = (&scratch, &env);
        async move {
            let (_keep, cancel) = watch::channel(false);
            let server = scratch.server(script);
            let test = probe(&server, env, &scratch.0, limit, cancel).await;
            test.error.unwrap()
        }
    };
    let error = said(
        "echo \"${GITHUB_PERSONAL_ACCESS_TOKEN:-GITHUB_PERSONAL_ACCESS_TOKEN not set}\" >&2; exit 1",
        LONG,
    )
    .await;
    assert!(
        error.contains("shell 里的 GITHUB_PERSONAL_ACCESS_TOKEN 没有传给它"),
        "{error}"
    );
    assert!(!error.contains("from-the-shell") && !error.contains("PROXY"));
    // Nothing is said of what it does not mention.
    let error = said("echo broken >&2; exit 1", LONG).await;
    assert!(!error.contains("没有传给它"), "{error}");
    // Out of time, it may not have got through to the network.
    let error = said("sleep 300", Duration::from_millis(800)).await;
    assert!(
        error.contains("HTTPS_PROXY") && !error.contains("UNRELATED"),
        "{error}"
    );
}

/// Keys kept under other names, and one written inside a JSON of headers, are
/// masked however the server prints them.
#[tokio::test]
async fn keys_under_other_names_are_masked_in_what_it_prints() {
    let scratch = Scratch::new();
    let mut server = scratch.server(
        "echo \"Access denied using $MYSQL_PASS\" >&2; echo 'bearer is n-secret-2' >&2\n\
         echo \"headers $OPENAPI_MCP_HEADERS, key $OPENAI, $2\" >&2; exit 1",
    );
    for (key, value) in [
        ("MYSQL_PASS", "p-secret-1"),
        (
            "OPENAPI_MCP_HEADERS",
            r#"{"Authorization": "Bearer n-secret-2"}"#,
        ),
        ("OPENAI", "sk-proj-secret-3"),
    ] {
        server.env.insert(key.into(), value.into());
    }
    server.args.extend(["--pass".into(), "a-secret-4".into()]);
    let test = run(&scratch, &server, LONG).await;
    let stderr = test.stderr.unwrap();
    assert!(
        stderr.starts_with("Access denied using ••••••••\n"),
        "{stderr}"
    );
    assert!(!stderr.contains("secret"), "{stderr}");
}

#[tokio::test]
async fn a_command_that_cannot_start_says_so() {
    let scratch = Scratch::new();
    std::fs::write(scratch.0.join("plain.txt"), "x").unwrap();
    for (command, why) in [
        ("aeroric-no-such-tool", "在 PATH 里找不到"),
        ("./missing", "找不到 ./missing"),
        ("./plain.txt", "不能执行"),
        ("~/bin/x", "~ 不会展开"),
    ] {
        let server = PackServer {
            command: command.into(),
            ..PackServer::default()
        };
        let test = run(&scratch, &server, LONG).await;
        assert_eq!((test.ok, test.stage), (false, TestStage::Start));
        let said = test.error.unwrap();
        assert!(said.contains(why), "{said}");
    }
}

/// The first match on the PATH, as a full path; a file that cannot run is
/// passed over.
#[test]
fn a_command_is_found_where_it_would_run_from() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    for (dir, mode) in [("a", 0o644), ("b", 0o755), ("c", 0o755)] {
        std::fs::create_dir(scratch.0.join(dir)).unwrap();
        let file = scratch.0.join(dir).join("tool");
        std::fs::write(&file, "").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let dir = |name: &str| scratch.0.join(name).display().to_string();
    let path = format!("{}:{}:{}", dir("a"), dir("b"), dir("c"));
    let found = |command: &str, path: &str| find_command(command, path, &scratch.0);
    let wanted = scratch.0.join("b/tool");
    assert_eq!(found("tool", &path), Ok(wanted.clone()));
    assert_eq!(found("b/tool", ""), Ok(wanted.clone()));
    assert_eq!(found(&wanted.display().to_string(), ""), Ok(wanted.clone()));
    // A PATH may name a folder by where the command starts from.
    assert_eq!(found("tool", "b"), Ok(wanted));
    assert!(found("tool", &dir("a")).unwrap_err().contains("PATH"));
}

/// A server that ends without answering says how, with its last lines; the
/// keys it was given are masked in them.
#[tokio::test]
async fn a_server_that_exits_early_shows_its_last_lines_without_keys() {
    let scratch = Scratch::new();
    let mut server = scratch.server(
        "i=0; while [ $i -lt 40 ]; do echo \"line $i\" >&2; i=$((i+1)); done\n\
         printf '\\033[31mbad key %s for %s\\033[0m\\n' \"$API_KEY\" \"$2\" >&2; exit 3",
    );
    server.env.insert("API_KEY".into(), "k-secret-1".into());
    server.args.push("--token".into());
    server.args.push("t-secret-2".into());
    let test = run(&scratch, &server, LONG).await;
    assert_eq!((test.ok, test.stage), (false, TestStage::Initialize));
    let said = test.error.unwrap();
    assert!(
        said.contains("还没有回答 initialize") && said.contains("退出码 3"),
        "{said}"
    );
    let stderr = test.stderr.unwrap();
    assert!(
        stderr.ends_with("line 39\nbad key •••••••• for ••••••••"),
        "{stderr}"
    );
    assert_eq!(stderr.lines().count(), TAIL_LINES);
    scratch.assert_all_gone();

    // What it printed where the protocol belongs, when there is nothing else.
    let server = scratch.server("echo 'usage: server <dir>'; kill -9 $$");
    let test = run(&scratch, &server, LONG).await;
    assert_eq!(test.stderr.as_deref(), Some("usage: server <dir>"));
    assert!(test.error.unwrap().contains("信号 9"));
    scratch.assert_all_gone();
}

/// Each step that is never answered runs into the limit and is named.
#[tokio::test]
async fn silence_ends_at_the_limit_and_names_the_step() {
    let scratch = Scratch::new();
    let limit = Duration::from_millis(1500);
    // The first ignores being asked to stop, too.
    for (script, stage, step) in [
        (
            "trap '' TERM; while :; do sleep 1; done".to_string(),
            TestStage::Initialize,
            "initialize",
        ),
        (
            format!("read -r line; echo '{HELLO}'; while read -r line; do :; done"),
            TestStage::Tools,
            "tools/list",
        ),
    ] {
        let test = run(&scratch, &scratch.server(&script), limit).await;
        assert_eq!((test.ok, test.stage), (false, stage), "{test:?}");
        let said = test.error.unwrap();
        assert!(said.contains("没有回答") && said.contains(step), "{said}");
        assert!(test.elapsed_ms >= 1400);
        scratch.assert_all_gone();
    }
}

#[tokio::test]
async fn a_cancelled_test_stops_the_server() {
    let scratch = Scratch::new();
    let server = scratch.server("sleep 300");
    let (stop, cancel) = watch::channel(false);
    let env = env();
    let (test, ()) = tokio::join!(probe(&server, &env, &scratch.0, LONG, cancel), async {
        scratch.started().await;
        stop.send(true).unwrap();
    });
    assert!(test.cancelled && !test.ok, "{test:?}");
    assert_eq!((test.stage, test.error), (TestStage::Initialize, None));
    scratch.assert_all_gone();
}

/// Dropped halfway, as when the host stops: the group goes with it.
#[test]
fn a_dropped_test_leaves_nothing_running() {
    let scratch = Scratch::new();
    let server = scratch.server("sleep 300");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let home = scratch.0.clone();
    runtime.spawn(async move {
        let (_keep, cancel) = watch::channel(false);
        probe(&server, &env(), &home, LONG, cancel).await
    });
    runtime.block_on(scratch.started());
    runtime.shutdown_timeout(Duration::from_secs(3));
    scratch.assert_all_gone();
}

#[tokio::test]
async fn an_error_answer_is_shown_with_its_step() {
    let scratch = Scratch::new();
    let mut server = scratch.server(
        "read -r line; echo '{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-32000,\"message\":\"bad token t-secret-1\"}}'; sleep 300",
    );
    server.env.insert("TOKEN".into(), "t-secret-1".into());
    let test = run(&scratch, &server, LONG).await;
    assert_eq!(test.stage, TestStage::Initialize);
    assert_eq!(
        test.error.as_deref(),
        Some("对 initialize 回了错误：bad token ••••••••（代码 -32000）")
    );
    scratch.assert_all_gone();
    // Cut only once it is masked.
    let long = Stop::Refused("initialize", format!("{}t-secret-1", "x".repeat(295)), None);
    let said = explain(
        &long,
        TestStage::Initialize,
        LONG,
        "x",
        &["t-secret-1".into()],
    );
    assert!(!said.unwrap().contains("t-se"));

    let unknown = r#"echo '{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"no"}}'"#;
    let test = run(&scratch, &scratch.answering(unknown), LONG).await;
    assert_eq!((test.ok, test.stage), (false, TestStage::Tools));

    // One that never said it has tools has none, and that is no failure.
    let quiet = HELLO.replace(r#""tools":{}"#, "");
    let server = scratch.server(&format!(
        "while IFS= read -r line; do case \"$line\" in\n\
         *'\"initialize\"'*) echo '{quiet}';;\n*'\"tools/list\"'*) {unknown};;\nesac; done"
    ));
    let test = run(&scratch, &server, LONG).await;
    assert!(test.ok && test.tools.is_empty(), "{test:?}");
}

/// Output without end, a page that points at itself, and a long description
/// are all cut short.
#[tokio::test]
async fn output_is_bounded() {
    let scratch = Scratch::new();
    let line = "x".repeat(4000);
    let test = run(
        &scratch,
        &scratch.server(&format!("yes '{line}'")),
        Duration::from_secs(60),
    )
    .await;
    assert_eq!(test.stage, TestStage::Initialize);
    assert!(test.error.as_deref().unwrap().contains("太多"), "{test:?}");
    scratch.assert_all_gone();

    let page = format!(
        r#"echo '{{"jsonrpc":"2.0","id":2,"result":{{"nextCursor":"a","tools":[{{"name":"t","description":"{line}"}}]}}}}'
           echo '{{"jsonrpc":"2.0","id":3,"result":{{"nextCursor":"a","tools":[]}}}}'"#
    );
    let test = run(&scratch, &scratch.answering(&page), LONG).await;
    assert!(test.ok && test.tools.len() == 1, "{test:?}");
    assert_eq!(test.tools[0].description.chars().count(), 161);
}

/// A key cut in half by the limit on what is kept is not shown.
#[test]
fn the_kept_end_never_starts_inside_a_key() {
    let secrets = vec!["0123456789".to_string()];
    let tail = |kept: &str, cut| Tail {
        kept: kept.as_bytes().to_vec(),
        cut,
    };
    assert_eq!(
        tail("6789 rejected\nbye", true).text(&secrets).as_deref(),
        Some("bye")
    );
    assert_eq!(
        tail("6789 rejected for good", true)
            .text(&secrets)
            .as_deref(),
        Some("ted for good")
    );
    assert_eq!(
        tail("0123456789 rejected", false).text(&secrets).as_deref(),
        Some("•••••••• rejected")
    );
    assert_eq!(tail(" \n", false).text(&secrets), None);
}
