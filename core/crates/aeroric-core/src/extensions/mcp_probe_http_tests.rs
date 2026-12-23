//! The servers are listeners on 127.0.0.1 written here; nothing leaves this
//! Mac, and no test looks a name up.

use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

/// Generous: the machine may be busy building.
const LONG: Duration = Duration::from_secs(30);
const KEY: &str = "k-secret-1";

#[derive(Clone, Debug)]
struct Request {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Value,
}

impl Request {
    fn asks(&self, method: &str) -> bool {
        self.body["method"] == method
    }

    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }
}

/// What the fake writes, a piece at a time; then it closes, or stays silent.
#[derive(Default)]
struct Reply {
    pieces: Vec<Vec<u8>>,
    hangs: bool,
}

impl Reply {
    fn new(status: u16, headers: &str, body: &str) -> Self {
        let length = body.len();
        Self {
            pieces: vec![format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {length}\r\nConnection: close\r\n{headers}\r\n{body}"
            )
            .into_bytes()],
            hangs: false,
        }
    }

    fn json(message: Value) -> Self {
        let json = "Content-Type: application/json; charset=utf-8\r\n";
        Self::new(200, json, &message.to_string())
    }

    /// A stream of no stated length, so it ends with the connection.
    fn events(pieces: Vec<Vec<u8>>) -> Self {
        let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
        Self {
            pieces: std::iter::once(head.to_vec()).chain(pieces).collect(),
            hangs: false,
        }
    }

    fn silence() -> Self {
        Self {
            hangs: true,
            ..Self::default()
        }
    }

    fn then_silence(mut self) -> Self {
        self.hangs = true;
        self
    }
}

type Answers = dyn Fn(&Request) -> Reply + Send + Sync;

struct Fake {
    port: u16,
    heard: Arc<Mutex<Vec<Request>>>,
}

impl Fake {
    async fn new(answers: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let answers: Arc<Answers> = Arc::new(answers);
        let log = Arc::clone(&heard);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, Arc::clone(&answers), Arc::clone(&log)));
            }
        });
        Self { port, heard }
    }

    /// A server that works, and hears `also` first.
    async fn good(also: impl Fn(&Request) -> Option<Reply> + Send + Sync + 'static) -> Self {
        Self::new(move |request| also(request).unwrap_or_else(|| good(request))).await
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    fn heard(&self) -> Vec<Request> {
        self.heard.lock().clone()
    }

    async fn until(&self, heard: impl Fn(&Request) -> bool) {
        let wait = async {
            while !self.heard.lock().iter().any(&heard) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(LONG, wait).await.expect("it was asked");
    }
}

async fn serve(mut stream: TcpStream, answers: Arc<Answers>, log: Arc<Mutex<Vec<Request>>>) {
    let mut read = Vec::new();
    let head = loop {
        if let Some(at) = read.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        if stream.read_buf(&mut read).await.unwrap_or(0) == 0 {
            return;
        }
        // A TLS hello, which a server that speaks only HTTP cannot read.
        if read[0] == 0x16 {
            stream.write_all(b"HTTP/1.1 400 X\r\n\r\n").await.ok();
            return;
        }
    };
    let text = String::from_utf8_lossy(&read[..head]).into_owned();
    let mut lines = text.lines();
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (first.next().unwrap(), first.next().unwrap_or_default());
    let headers: BTreeMap<String, String> = lines
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.to_string()))
        .collect();
    let length: usize = headers
        .get("content-length")
        .map_or(0, |length| length.parse().unwrap());
    while read.len() < head + 4 + length {
        if stream.read_buf(&mut read).await.unwrap_or(0) == 0 {
            return;
        }
    }
    let request = Request {
        method: method.into(),
        target: target.into(),
        body: serde_json::from_slice(&read[head + 4..]).unwrap_or_default(),
        headers,
    };
    let reply = answers(&request);
    log.lock().push(request);
    for piece in reply.pieces {
        if stream.write_all(&piece).await.is_err() {
            return;
        }
        // Lets it arrive on its own.
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    if reply.hangs {
        std::future::pending::<()>().await;
    }
}

fn result(id: u64, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn hello() -> Value {
    result(
        1,
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "假服务器", "version": "1.2.3"},
        }),
    )
}

/// Answers in JSON, with one tool.
fn good(request: &Request) -> Reply {
    match request.body["method"].as_str() {
        Some("initialize") => Reply::json(hello()),
        Some("tools/list") => Reply::json(result(2, json!({"tools": [{"name": "one"}]}))),
        _ => Reply::new(202, "", ""),
    }
}

fn server(url: &str, headers: &[(&str, &str)]) -> PackServer {
    PackServer {
        name: "fake".into(),
        url: Some(url.into()),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        enabled: true,
        ..PackServer::default()
    }
}

async fn run_in(server: &PackServer, env: &[(String, String)], limit: Duration) -> ServerTest {
    let (_keep, cancel) = watch::channel(false);
    let home = std::env::temp_dir();
    let test = super::super::probe(server, env, &home, limit, cancel).await;
    let shown = serde_json::to_string(&test).unwrap();
    assert!(!shown.contains("secret"), "a key is shown: {shown}");
    test
}

async fn run(server: &PackServer) -> ServerTest {
    run_in(server, &[], LONG).await
}

fn failed(test: ServerTest, stage: TestStage) -> String {
    assert!(!test.ok && !test.cancelled, "{test:?}");
    assert_eq!(test.stage, stage, "{test:?}");
    test.error.expect("a reason")
}

/// The whole way in JSON: every request carries the headers, the session and
/// the version the server chose, two pages of tools are listed, the session is
/// given up, and a key the server repeats is masked wherever it lands.
#[tokio::test]
async fn a_server_that_answers_in_json_lists_its_tools() {
    let fake = Fake::new(|request| match request.body["method"].as_str() {
        Some("initialize") => {
            let mut hello = hello();
            hello["result"]["serverInfo"]["version"] = json!(format!("1 for {KEY}"));
            let headers = "Content-Type: application/json\r\nMcp-Session-Id: s-42\r\n";
            Reply::new(200, headers, &hello.to_string())
        }
        Some("tools/list") if request.body["params"]["cursor"] == "b" => {
            Reply::json(result(3, json!({"tools": [{"name": "two"}]})))
        }
        Some("tools/list") => Reply::json(result(
            2,
            json!({"nextCursor": "b", "tools": [
                {"name": "one", "description": format!("你的 key 是 {KEY}，Bearer t-secret-2")}
            ]}),
        )),
        _ => Reply::new(202, "", ""),
    })
    .await;
    let server = server(
        &fake.url(),
        &[("Authorization", "Bearer t-secret-2"), ("X-Key", KEY)],
    );
    let test = run(&server).await;
    assert!(test.ok, "{test:?}");
    assert_eq!((test.stage, &test.error), (TestStage::Done, &None));
    assert_eq!(test.server_name.as_deref(), Some("假服务器"));
    assert_eq!(test.server_version.as_deref(), Some("1 for ••••••••"));
    let names: Vec<&str> = test.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["one", "two"]);
    assert_eq!(test.tools[0].description, "你的 key 是 ••••••••，••••••••");

    let heard = fake.heard();
    let methods: Vec<&str> = heard
        .iter()
        .map(|r| r.body["method"].as_str().unwrap_or(&r.method))
        .collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/list",
            "DELETE"
        ]
    );
    for (at, request) in heard.iter().enumerate() {
        assert_eq!(request.target, "/mcp");
        assert_eq!(request.header("authorization"), "Bearer t-secret-2");
        assert_eq!(request.header("x-key"), KEY);
        assert_eq!(
            request.header("accept"),
            "application/json, text/event-stream"
        );
        assert!(!request.headers.contains_key("cookie"));
        assert!(!request.headers.contains_key("accept-encoding"));
        let (session, version) = match at {
            0 => ("", ""),
            _ => ("s-42", "2025-03-26"),
        };
        assert_eq!(request.header("mcp-session-id"), session);
        assert_eq!(request.header("mcp-protocol-version"), version);
    }
    assert_eq!(heard[0].body["params"]["protocolVersion"], PROTOCOL);
}

/// The whole way in event streams, a byte at a time: comments, an answer over
/// several data lines, both line endings, and the server's own questions,
/// which are answered while its stream is open.
#[tokio::test]
async fn a_server_that_answers_in_events_lists_its_tools() {
    let bytes = |text: &str| text.bytes().map(|b| vec![b]).collect::<Vec<_>>();
    let fake = Fake::new(move |request| match request.body["method"].as_str() {
        Some("initialize") => {
            let hello = serde_json::to_string_pretty(&hello()).unwrap();
            let hello = hello.replace('\n', "\r\ndata: ");
            Reply::events(bytes(&format!(
                ": hi\r\n\r\nid: 1\r\ndata:\r\n\r\n\
                 event: other\r\ndata: {{\"id\":1,\"result\":{{}}}}\r\n\r\n\
                 data: {{\"method\":\"notifications/message\"}}\r\n\r\n\
                 data: {{\"id\":\"p\",\"method\":\"ping\"}}\r\n\r\n\
                 data: {{\"id\":1,\"method\":\"roots/list\"}}\r\n\r\n\
                 event: message\r\ndata: {hello}\r\n\r\n"
            )))
            // It keeps the stream open after its answer.
            .then_silence()
        }
        Some("tools/list") => {
            let page = result(2, json!({"tools": [{"name": "一"}]}));
            Reply::events(bytes(&format!("data:{page}\n\n")))
        }
        _ => Reply::new(202, "", ""),
    })
    .await;
    let test = run(&server(&fake.url(), &[])).await;
    assert!(test.ok, "{test:?}");
    assert_eq!(test.server_name.as_deref(), Some("假服务器"));
    assert_eq!(test.tools[0].name, "一");
    let heard = fake.heard();
    let reply = |id: Value| {
        let mut found = heard.iter().map(|r| &r.body);
        let found = found.find(|m| m["id"] == id && m.get("method").is_none());
        found.expect("a reply").clone()
    };
    assert_eq!(reply(json!("p"))["result"], json!({}));
    assert_eq!(reply(json!(1))["error"]["code"], json!(-32601));
    // No session was opened, so none is given up.
    assert!(heard.iter().all(|r| r.method == "POST"));
}

#[test]
fn events_are_put_together_from_any_pieces() {
    let text = "data: a\rdata: b\r\r: c\n\ndata\ndata:  d\n\nevent: x\ndata: no\n\ndata: cut";
    let wanted = [b"a\nb".to_vec(), b" d".to_vec()];
    for size in 1..text.len() {
        let mut events = Events::default();
        let mut found = Vec::new();
        for piece in text.as_bytes().chunks(size) {
            found.extend(events.feed(piece));
        }
        assert_eq!(found, wanted, "in pieces of {size}");
    }
}

/// Refused for want of a key: what to do depends on whether one was given.
#[tokio::test]
async fn a_refused_login_says_whether_headers_were_filled_in() {
    for status in [401, 403] {
        let fake = Fake::new(move |request| {
            let given = request
                .header("authorization")
                .trim_start_matches("Bearer ");
            let body = format!("{{\n \"error\": {{\"message\": \"bad token '{given}'\"}}}}");
            Reply::new(status, "Content-Type: application/json\r\n", &body)
        })
        .await;
        let given = server(&fake.url(), &[("Authorization", "Bearer t-secret-2")]);
        let said = failed(run(&given).await, TestStage::Initialize);
        assert!(
            said.ends_with(&format!(
                "没有接受填的请求头（{status}）：bad token '••••••••'"
            )),
            "{said}"
        );
        let said = failed(run(&server(&fake.url(), &[])).await, TestStage::Initialize);
        assert!(
            said.contains("要登录：") && said.contains("网页登录暂不支持"),
            "{said}"
        );
        assert!(!said.contains("bad token"), "{said}");
        // A refusal is final: it is asked once.
        assert_eq!(fake.heard().len(), 2);
    }
}

#[tokio::test]
async fn an_address_that_is_no_mcp_server_says_so() {
    let page = "<!DOCTYPE html><title>Not here</title>";
    for (status, kind, body, why) in [
        (404, "text/plain", "Cannot POST /mcp", "（404）"),
        (405, "text/plain", "", "（405）"),
        (
            200,
            "text/html; charset=utf-8",
            page,
            "（回的是 text/html）",
        ),
        (200, "application/json", r#"{"ok": true}"#, "没有答案"),
        (200, "application/json", "[1", "没有答案"),
    ] {
        let headers = format!("Content-Type: {kind}\r\n");
        let fake = Fake::new(move |_| Reply::new(status, &headers, body)).await;
        let test = run(&server(&fake.url(), &[("X-Key", KEY)])).await;
        let said = failed(test, TestStage::Initialize);
        assert!(
            said.starts_with("这个网址不像 MCP 服务器") && said.contains(why),
            "{said}"
        );
    }
}

/// One that takes only the old way is named for what it is.
#[tokio::test]
async fn an_old_sse_server_is_named() {
    for status in [404, 405] {
        let fake = Fake::new(move |request| match request.method.as_str() {
            "GET" => {
                Reply::events(vec![b"event: endpoint\ndata: /messages\n\n".to_vec()]).then_silence()
            }
            _ => Reply::new(status, "", ""),
        })
        .await;
        let test = run(&server(&fake.url(), &[("X-Key", KEY)])).await;
        let said = failed(test, TestStage::Initialize);
        assert!(said.contains("SSE") && said.contains("暂不支持"), "{said}");
        let methods: Vec<String> = fake.heard().into_iter().map(|r| r.method).collect();
        assert_eq!(methods, ["POST", "GET"]);
    }
}

/// Another status shows the first line of its body, masked before it is cut;
/// a web page is not shown.
#[tokio::test]
async fn another_status_shows_the_first_line() {
    let long = format!("\n{}{KEY} and more\nsecond", "x".repeat(LINE_CHARS - 5));
    let cut = format!("：{}•••••…", "x".repeat(LINE_CHARS - 5));
    for (body, wanted) in [
        (
            format!("no luck with {KEY}\nstack"),
            "：no luck with ••••••••",
        ),
        (format!(r#"{{"why": "{KEY}"}}"#), r#"：{"why":"••••••••"}"#),
        (long, cut.as_str()),
        ("<html>oops</html>".into(), ""),
        (String::new(), ""),
    ] {
        let fake = Fake::new(move |_| Reply::new(500, "", &body)).await;
        let test = run(&server(&fake.url(), &[("X-Key", KEY)])).await;
        let said = failed(test, TestStage::Initialize);
        assert_eq!(said, format!("对 initialize 回了 500{wanted}"));
    }
    // One that stops in the middle of a key.
    let fake = Fake::new(|_| {
        let head = "HTTP/1.1 500 X\r\nContent-Length: 99\r\n\r\nyour key is k-secr";
        Reply {
            pieces: vec![head.into()],
            hangs: false,
        }
    })
    .await;
    let said = run(&server(&fake.url(), &[("X-Key", KEY)])).await;
    assert!(!said.error.unwrap().contains("k-se"));
}

/// A later step that fails is named, and is not taken for a wrong address.
#[tokio::test]
async fn a_failure_after_the_hello_names_its_step() {
    let fake = Fake::good(|r| {
        r.asks("tools/list")
            .then(|| Reply::new(404, "", "no session"))
    })
    .await;
    let said = failed(run(&server(&fake.url(), &[])).await, TestStage::Tools);
    assert_eq!(said, "对 tools/list 回了 404：no session");

    let error = json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32000, "message": KEY}});
    let fake = Fake::good(move |r| r.asks("tools/list").then(|| Reply::json(error.clone()))).await;
    let test = run(&server(&fake.url(), &[("X-Key", KEY)])).await;
    assert_eq!(
        failed(test, TestStage::Tools),
        "对 tools/list 回了错误：••••••••（代码 -32000）"
    );

    let fake = Fake::good(|r| {
        r.asks("notifications/initialized")
            .then(|| Reply::new(500, "", ""))
    })
    .await;
    let said = failed(run(&server(&fake.url(), &[])).await, TestStage::Tools);
    assert_eq!(said, "对 notifications/initialized 回了 500");

    let fake = Fake::good(|r| {
        r.asks("tools/list")
            .then(|| Reply::events(vec![b": bye\n\n".to_vec()]))
    })
    .await;
    let said = failed(run(&server(&fake.url(), &[])).await, TestStage::Tools);
    assert!(said.contains("还没有回答 tools/list 就断开了"), "{said}");
}

fn to(status: u16, location: &str) -> Reply {
    Reply::new(status, &format!("Location: {location}\r\n"), "")
}

/// The headers never go to another origin, not even another port of the same
/// host; the answer names only the host it wanted to go to.
#[tokio::test]
async fn a_redirect_elsewhere_is_not_followed() {
    let other = Fake::new(good).await;
    let elsewhere = format!("{}?token=t-secret-9", other.url());
    let fake = Fake::new(move |_| to(307, &elsewhere)).await;
    let test = run(&server(&fake.url(), &[("X-Key", KEY)])).await;
    let said = failed(test, TestStage::Initialize);
    let place = format!("要转到 127.0.0.1:{}，没有跟过去", other.port);
    assert!(said.contains(&place) && !said.contains("/mcp"), "{said}");
    assert!(other.heard().is_empty());

    let fake = Fake::new(|_| to(301, "https://127.0.0.1/mcp")).await;
    let said = failed(run(&server(&fake.url(), &[])).await, TestStage::Initialize);
    assert!(said.contains("把网址开头改成 https://"), "{said}");
}

#[tokio::test]
async fn a_redirect_within_the_origin_is_followed_a_few_times() {
    let fake = Fake::new(|request| match request.target.as_str() {
        "/mcp" => to(307, "/mcp/"),
        "/mcp/" => to(308, "v1"),
        _ => good(request),
    })
    .await;
    let test = run(&server(&fake.url(), &[("X-Key", KEY)])).await;
    assert!(test.ok, "{test:?}");
    let arrived = fake.heard();
    let arrived: Vec<&Request> = arrived.iter().filter(|r| r.target == "/mcp/v1").collect();
    assert_eq!(arrived.len(), 3);
    assert!(arrived[0].asks("initialize") && arrived[0].header("x-key") == KEY);

    let fake = Fake::new(|_| to(307, "/mcp")).await;
    let said = failed(run(&server(&fake.url(), &[])).await, TestStage::Initialize);
    assert!(said.contains("转来转去"), "{said}");
    assert_eq!(fake.heard().len(), HOPS + 1);

    // A session's client would go there with a GET.
    let fake = Fake::new(|_| to(302, "/other")).await;
    let said = failed(run(&server(&fake.url(), &[])).await, TestStage::Initialize);
    assert!(
        said.contains("（302）") && said.contains("直接填"),
        "{said}"
    );
}

/// Silence ends at the limit, at the step it fell on; a session that was
/// opened is given up even then.
#[tokio::test]
async fn silence_ends_at_the_limit_and_names_the_step() {
    let limit = Duration::from_millis(700);
    let session = "Content-Type: application/json\r\nMcp-Session-Id: s-1\r\n";
    let begun = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n: wait\n\n";
    for (silent, stage, why) in [
        ("initialize", TestStage::Start, "没有答话"),
        ("stream", TestStage::Initialize, "没有回答 initialize"),
        ("tools/list", TestStage::Tools, "没有回答 tools/list"),
    ] {
        let fake = Fake::new(move |request| match request.body["method"].as_str() {
            Some("initialize") if silent == "stream" => Reply {
                pieces: vec![begun.into()],
                hangs: true,
            },
            Some(method) if method == silent => Reply::silence(),
            Some("initialize") => Reply::new(200, session, &hello().to_string()),
            _ => Reply::new(202, "", ""),
        })
        .await;
        let test = run_in(&server(&fake.url(), &[("X-Key", KEY)]), &[], limit).await;
        assert!(test.elapsed_ms >= 600, "{test:?}");
        let said = failed(test, stage);
        assert!(said.contains(why) && !said.contains("/mcp"), "{said}");
        let given_up = fake.heard().iter().any(|r| r.method == "DELETE");
        assert_eq!(given_up, stage == TestStage::Tools);
    }
}

#[tokio::test]
async fn a_cancelled_test_ends_at_once() {
    for (silent, stage) in [
        ("initialize", TestStage::Start),
        ("tools/list", TestStage::Tools),
    ] {
        let fake = Fake::good(move |r| r.asks(silent).then(Reply::silence)).await;
        let server = server(&fake.url(), &[]);
        let (stop, cancel) = watch::channel(false);
        let home = std::env::temp_dir();
        let (test, ()) = tokio::join!(
            super::super::probe(&server, &[], &home, LONG, cancel),
            async {
                fake.until(|r| r.asks(silent)).await;
                stop.send(true).unwrap();
            }
        );
        assert!(test.cancelled && !test.ok, "{test:?}");
        assert_eq!((test.stage, test.error), (stage, None));
        assert!(test.elapsed_ms < 15_000);
    }
}

#[tokio::test]
async fn an_endless_answer_is_cut_short() {
    let piece = vec![b'x'; 1024 * 1024];
    let many = |first: &str| {
        let pieces = std::iter::repeat_n(piece.clone(), 2 + LINE_LIMIT / piece.len());
        std::iter::once(first.as_bytes().to_vec())
            .chain(pieces)
            .collect::<Vec<_>>()
    };
    let json = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n\"";
    let events = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: ";
    for pieces in [many(json), many(events)] {
        let fake = Fake::new(move |_| Reply {
            pieces: pieces.clone(),
            hangs: true,
        })
        .await;
        let said = failed(run(&server(&fake.url(), &[])).await, TestStage::Initialize);
        assert!(said.contains("太多"), "{said}");
    }
    // Small events without end count together.
    let mut talk = Talk::new(
        &server("http://127.0.0.1:1/mcp", &[]),
        "http://x/",
        &[],
        &[],
    )
    .unwrap();
    talk.read = OUTPUT_LIMIT;
    let fake = Fake::new(good).await;
    talk.url = Url::parse(&fake.url()).unwrap();
    assert!(matches!(talk.run().await, Err(Stop::Said(why)) if why == TOO_MUCH));
}

#[tokio::test]
async fn an_address_that_cannot_be_reached_says_why() {
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    // Too long for a name, so it is refused without asking the network.
    let nowhere = format!("http://{}.test/mcp", "a".repeat(64));
    let plain = Fake::new(good).await;
    let shut = Fake::new(|_| Reply::default()).await;
    for (url, why) in [
        (format!("http://127.0.0.1:{port}/mcp"), "拒绝了连接"),
        (nowhere, "找不到 aaa"),
        (plain.url().replace("http:", "https:"), "可能只支持 http://"),
        ("ftp://127.0.0.1/mcp".into(), "http:// 或 https://"),
        ("docs.example/mcp".into(), "http:// 或 https://"),
    ] {
        let test = run(&server(&url, &[("X-Key", KEY)])).await;
        let said = failed(test, TestStage::Start);
        assert!(said.contains(why) && !said.contains("/mcp"), "{said}");
    }
    let said = failed(run(&server(&shut.url(), &[])).await, TestStage::Start);
    assert!(said.contains("没有答话就断开了"), "{said}");

    let bad = run(&server(&plain.url(), &[("X-Key", "k-secret-1\n2")])).await;
    assert_eq!(
        failed(bad, TestStage::Start),
        "请求头 X-Key 的值里有不能用的字符"
    );
    assert!(plain.heard().is_empty());
}

fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// The shell's proxy is used as a session would, but not for this Mac.
#[tokio::test]
async fn the_shells_proxy_is_used() {
    let proxy = Fake::new(good).await;
    let there = format!("http://user:p-secret-3@127.0.0.1:{}", proxy.port);
    let far = server("http://docs.test/mcp", &[("X-Key", KEY)]);
    let shell = env(&[
        ("HTTPS_PROXY", "http://127.0.0.1:1"),
        ("HTTP_PROXY", &there),
    ]);
    let test = run_in(&far, &shell, LONG).await;
    assert!(test.ok, "{test:?}");
    assert_eq!(proxy.heard()[0].target, "http://docs.test/mcp");

    let near = Fake::new(good).await;
    let test = run_in(&server(&near.url(), &[]), &shell, LONG).await;
    assert!(test.ok && !near.heard().is_empty(), "{test:?}");

    // Asked for directly, the name is looked up here, and is too long to be one.
    let direct = server(&format!("http://{}.test/", "a".repeat(64)), &[]);
    assert!(run_in(&direct, &shell, LONG).await.ok);
    let mut without = shell.clone();
    without.extend(env(&[("no_proxy", "other.test, .test")]));
    let said = failed(run_in(&direct, &without, LONG).await, TestStage::Start);
    assert!(said.contains("找不到 aaa"), "{said}");

    // One that is not running is named, by its variable only.
    let shell = env(&[("all_proxy", "http://user:p-secret-3@127.0.0.1:1")]);
    let said = failed(run_in(&far, &shell, LONG).await, TestStage::Start);
    assert!(said.contains("shell 里设了 all_proxy"), "{said}");
}

#[test]
fn the_proxy_is_chosen_by_the_url() {
    let shell = env(&[
        ("HTTPS_PROXY", " "),
        ("https_proxy", "http://a"),
        ("ALL_PROXY", "socks5://b"),
    ]);
    let chosen = |url: &str| proxy_for(&Url::parse(url).unwrap(), &shell);
    assert_eq!(chosen("https://x.test/"), Some(("https_proxy", "http://a")));
    assert_eq!(chosen("http://x.test/"), Some(("ALL_PROXY", "socks5://b")));
    for here in ["localhost", "a.localhost", "127.0.0.2", "[::1]"] {
        assert_eq!(chosen(&format!("https://{here}:8/")), None, "{here}");
    }
}

/// Everything filled in, in the forms a server may repeat it.
#[test]
fn each_header_value_is_known_as_a_secret() {
    let url = "https://docs.test/s/abcdefghijklmnopqrst/mcp";
    let found = secrets(
        &server(
            url,
            &[("Authorization", "Bearer x1y2"), ("X-Team", "a\"b c\"")],
        ),
        url,
        &[],
    );
    for wanted in [
        "Bearer x1y2",
        "x1y2",
        "a\"b c\"",
        "a\\\"b c\\\"",
        "abcdefghijklmnopqrst",
    ] {
        assert!(found.iter().any(|s| s == wanted), "{wanted} of {found:?}");
    }
    assert!(!found.iter().any(|s| s == "mcp"));
}
