//! 连 helper App “Aeroric Computer Use” 的控制套接字（协议见 Swift 的 `AeroricComputerUseKit`）。
//!
//! helper 没在跑就用 `open -g -j` 在后台启动它：**全仓只有这里允许调用 `open`**（源码扫描测试钉住）。
//! 启动的是装到 `<data>/computer/` 的副本，不是包里那份（见 [`install_helper`]）。
//! 这是 Aeroric 自己的 helper，不是 Agent 要操作的目标 App；目标 App 只用 driver 的 `launch_app`。

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

pub const HELPER_APP_NAME: &str = "Aeroric Computer Use.app";

/// helper 的环境报告。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env {
    pub front: Option<String>,
    pub locked: bool,
    pub accessibility: bool,
    pub screen_recording: bool,
    pub stable_signature: bool,
    pub driver_present: bool,
}

impl Env {
    fn from_reply(v: &Value) -> Self {
        let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        Self {
            front: v.get("front").and_then(Value::as_str).map(str::to_string),
            locked: b("locked"),
            accessibility: b("accessibility"),
            screen_recording: b("screenRecording"),
            stable_signature: b("stableSignature"),
            driver_present: b("driverPresent"),
        }
    }
}

/// helper App 在哪：`AERORIC_COMPUTER_HELPER` 优先（开发和测试用），否则在宿主可执行文件旁边的
/// `../Helpers/Aeroric Computer Use.app`（宿主是 `Aeroric.app/Contents/MacOS/aeroric-cli`）。
pub fn helper_app() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AERORIC_COMPUTER_HELPER") {
        let p = PathBuf::from(p);
        return p.exists().then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let p = exe
        .parent()?
        .parent()?
        .join("Helpers")
        .join(HELPER_APP_NAME);
    p.exists().then_some(p)
}

/// helper 包里的 cua-driver（宿主拉 MCP 代理用；代理只转发，不执行工具）。
pub fn driver_binary(helper: &Path) -> PathBuf {
    helper.join("Contents/MacOS/cua-driver")
}

/// 判断副本和包里那份是不是同一次构建：签名清单（含 cua-driver 的 cdhash）和主程序都一样。
const SAME_BUILD_FILES: [&str; 2] = [
    "Contents/_CodeSignature/CodeResources",
    "Contents/MacOS/AeroricComputerUse",
];

/// 启动用的 helper 副本：`<data>/computer/Aeroric Computer Use.app`。
///
/// 嵌在 `Aeroric.app/Contents/Helpers` 里启动时，系统把屏幕录制算到外层 Aeroric.app 头上
/// （外层是 ad-hoc 签名、不在授权列表里），读出来永远是 false；同一个包拷到外面就是 true
/// （2026-12-06 Mac mini 实测，辅助功能两边都是 true）。所以每次用之前先把包里那份装到数据目录，
/// 启动的是副本。授权按 bundle id + 证书认，副本换了不丢。返回（副本路径，这次是否换了副本）。
pub fn install_helper(bundled: &Path, computer_dir: &Path) -> Result<(PathBuf, bool), String> {
    let dest = computer_dir.join(HELPER_APP_NAME);
    if bundled == dest {
        return Ok((dest, false));
    }
    let same = SAME_BUILD_FILES.iter().all(|f| {
        matches!((std::fs::read(bundled.join(f)), std::fs::read(dest.join(f))), (Ok(a), Ok(b)) if a == b)
    });
    if same {
        return Ok((dest, false));
    }
    std::fs::create_dir_all(computer_dir).map_err(|e| format!("建不了 helper 目录：{e}"))?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let tmp = computer_dir.join(format!(".helper-new-{id}"));
    // ditto 保留签名、扩展属性和符号链接（std 的逐个拷贝会弄坏代码签名）。
    let status = std::process::Command::new("/usr/bin/ditto")
        .arg(bundled)
        .arg(&tmp)
        .status()
        .map_err(|e| format!("装不了 Aeroric Computer Use：{e}"))?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!(
            "装不了 Aeroric Computer Use（ditto 退出码 {status}）"
        ));
    }
    // 网上下载的包带着隔离标记；副本也带着的话，后台启动 helper 时系统会弹窗要人确认，5 秒内
    // 连不上。ditto 的 `--noqtn` 去不干净（2026-12-22 实测，文件上的还在），所以拷完再去掉。
    // 去不掉也照装：最多就是弹那个窗。
    let _ = std::process::Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&tmp)
        .status();
    // 旧副本先挪开再删：还在跑的旧 helper 拿着的是文件本身，挪走不影响它退出。
    let old = computer_dir.join(format!(".helper-old-{id}"));
    if dest.exists() {
        std::fs::rename(&dest, &old).map_err(|e| format!("换不了旧的 helper：{e}"))?;
    }
    std::fs::rename(&tmp, &dest).map_err(|e| format!("装不了 Aeroric Computer Use：{e}"))?;
    let _ = std::fs::remove_dir_all(&old);
    Ok((dest, true))
}

pub struct HelperClient {
    dir: PathBuf,
    app: PathBuf,
    conn: tokio::sync::Mutex<Option<BufReader<UnixStream>>>,
}

impl HelperClient {
    /// `computer_dir` 是 `<data>/computer`。
    pub fn new(computer_dir: &Path, app: PathBuf) -> Self {
        Self {
            dir: computer_dir.to_path_buf(),
            app,
            conn: tokio::sync::Mutex::new(None),
        }
    }

    pub fn app(&self) -> &Path {
        &self.app
    }

    /// 控制套接字放每用户临时目录（路径上限 104 字节，数据目录可能太长），启动时用参数告诉 helper。
    fn socket(&self) -> PathBuf {
        std::env::temp_dir().join("aeroric-cu").join("helper.sock")
    }

    /// 令牌：每次启动 helper 前写一个新的（0600）。helper 读这个文件核对第一条消息。
    fn token(&self) -> std::io::Result<String> {
        let path = self.dir.join("helper.token");
        if let Ok(t) = std::fs::read_to_string(&path) {
            if !t.trim().is_empty() {
                return Ok(t.trim().to_string());
            }
        }
        std::fs::create_dir_all(&self.dir)?;
        let t = uuid::Uuid::new_v4().simple().to_string();
        std::fs::write(&path, &t)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(t)
    }

    /// 在后台启动 helper（不激活）。全仓唯一的 `open` 调用。
    fn launch(&self, app: &Path) -> Result<(), String> {
        let data_dir = self.dir.parent().unwrap_or(&self.dir);
        let status = std::process::Command::new("/usr/bin/open")
            .arg("-g")
            .arg("-j")
            .arg("-a")
            .arg(app)
            .arg("--args")
            .arg("--data-dir")
            .arg(data_dir)
            .arg("--control-socket")
            .arg(self.socket())
            .status()
            .map_err(|e| format!("启动 Aeroric Computer Use 失败：{e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "启动 Aeroric Computer Use 失败（open 退出码 {status}）"
            ))
        }
    }

    async fn connect(&self) -> Result<BufReader<UnixStream>, String> {
        let token = self
            .token()
            .map_err(|e| format!("写不了 helper 令牌：{e}"))?;
        if let Some(dir) = self.socket().parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let (installed, replaced) = install_helper(&self.app, &self.dir)?;
        if replaced {
            // 副本换成了新构建：还在跑的旧 helper 先退掉（它退出时会停掉自己的 driver），再拉新的。
            if let Ok(stream) = UnixStream::connect(self.socket()).await {
                if let Ok(mut old) = Self::hello(stream, &token).await {
                    let _ = old.get_mut().write_all(b"{\"op\":\"shutdown\"}\n").await;
                }
                for _ in 0..30 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    if UnixStream::connect(self.socket()).await.is_err() {
                        break;
                    }
                }
            }
        }
        let stream = match UnixStream::connect(self.socket()).await {
            Ok(s) => s,
            Err(_) => {
                self.launch(&installed)?;
                let mut last = String::new();
                let mut connected = None;
                for _ in 0..50 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    match UnixStream::connect(self.socket()).await {
                        Ok(s) => {
                            connected = Some(s);
                            break;
                        }
                        Err(e) => last = e.to_string(),
                    }
                }
                connected.ok_or_else(|| format!("Aeroric Computer Use 5 秒内没有就绪：{last}"))?
            }
        };
        Self::hello(stream, &token).await
    }

    /// 第一条消息带令牌；helper 回 ok 才算连上。
    async fn hello(mut stream: UnixStream, token: &str) -> Result<BufReader<UnixStream>, String> {
        let hello = json!({"op": "hello", "token": token});
        stream
            .write_all(format!("{hello}\n").as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
            .await
            .map_err(|_| "Aeroric Computer Use 没有回应".to_string())?
            .map_err(|e| e.to_string())?;
        let reply: Value = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
        if reply.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err(format!(
                "Aeroric Computer Use 拒绝连接：{}",
                reply.get("error").and_then(Value::as_str).unwrap_or("?")
            ));
        }
        Ok(reader)
    }

    /// 发一条请求，读一行回答；连接断了重连一次。
    pub async fn request(&self, request: Value, timeout: Duration) -> Result<Value, String> {
        let mut slot = self.conn.lock().await;
        for attempt in 0..2 {
            if slot.is_none() {
                *slot = Some(self.connect().await?);
            }
            let reader = slot.as_mut().expect("connected above");
            let sent = reader
                .get_mut()
                .write_all(format!("{request}\n").as_bytes())
                .await;
            let mut line = String::new();
            let read = match sent {
                Ok(()) => tokio::time::timeout(timeout, reader.read_line(&mut line)).await,
                Err(_) => Ok(Ok(0)),
            };
            match read {
                Ok(Ok(n)) if n > 0 => {
                    let reply: Value =
                        serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
                    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
                        return Ok(reply);
                    }
                    return Err(reply
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("Aeroric Computer Use 出错")
                        .to_string());
                }
                Err(_) => return Err("Aeroric Computer Use 没有在时限内回应".into()),
                _ if attempt == 0 => *slot = None,
                _ => {}
            }
        }
        Err("和 Aeroric Computer Use 的连接断了".into())
    }

    pub async fn env(&self) -> Result<Env, String> {
        let v = self
            .request(json!({"op": "env"}), Duration::from_secs(5))
            .await?;
        Ok(Env::from_reply(&v))
    }

    pub async fn start(
        &self,
        task: &str,
        manifest: &Path,
        socket: &Path,
        foreground: bool,
        overlay: bool,
    ) -> Result<(), String> {
        self.request(
            json!({"op": "start", "task": task, "manifest": manifest, "socket": socket,
                   "foreground": foreground, "overlay": overlay}),
            Duration::from_secs(15),
        )
        .await
        .map(|_| ())
    }

    pub async fn stop(&self, task: &str) {
        let _ = self
            .request(json!({"op": "stop", "task": task}), Duration::from_secs(10))
            .await;
    }

    pub async fn status(&self, label: &str) {
        let _ = self
            .request(
                json!({"op": "status", "label": label}),
                Duration::from_secs(3),
            )
            .await;
    }

    /// 已经连上过才发（helper 没在跑就不为关它而把它拉起来）。
    pub async fn shutdown_if_connected(&self) {
        if self.conn.lock().await.is_some() {
            let _ = self
                .request(json!({"op": "shutdown"}), Duration::from_secs(3))
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_bundle(root: &Path, main: &str) -> PathBuf {
        let app = root.join(HELPER_APP_NAME);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::create_dir_all(app.join("Contents/_CodeSignature")).unwrap();
        std::fs::write(app.join("Contents/MacOS/AeroricComputerUse"), main).unwrap();
        std::fs::write(app.join("Contents/_CodeSignature/CodeResources"), "sig").unwrap();
        app
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_helper_is_installed_outside_the_bundle_and_replaced_only_on_a_new_build() {
        let root =
            std::env::temp_dir().join(format!("aeroric-helper-install-{}", uuid::Uuid::new_v4()));
        let bundled = fake_bundle(&root.join("Aeroric.app/Contents/Helpers"), "build-1");
        let dir = root.join("data/computer");

        let (installed, replaced) = install_helper(&bundled, &dir).unwrap();
        assert_eq!(installed, dir.join(HELPER_APP_NAME));
        assert!(replaced);
        assert_eq!(
            std::fs::read_to_string(installed.join("Contents/MacOS/AeroricComputerUse")).unwrap(),
            "build-1"
        );
        assert!(
            !install_helper(&bundled, &dir).unwrap().1,
            "同一次构建不重装"
        );

        std::fs::write(bundled.join("Contents/MacOS/AeroricComputerUse"), "build-2").unwrap();
        assert!(install_helper(&bundled, &dir).unwrap().1);
        assert_eq!(
            std::fs::read_to_string(installed.join("Contents/MacOS/AeroricComputerUse")).unwrap(),
            "build-2"
        );
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".helper-"))
            .count();
        assert_eq!(leftovers, 0, "临时目录和旧副本都清掉");
        assert!(
            !install_helper(&installed, &dir).unwrap().1,
            "指着副本本身就不动"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 从网上下载的 App，里面的 helper 也带隔离标记；装出来的副本不能带。
    #[cfg(target_os = "macos")]
    #[test]
    fn the_installed_helper_leaves_the_download_mark_behind() {
        let root =
            std::env::temp_dir().join(format!("aeroric-helper-qtn-{}", uuid::Uuid::new_v4()));
        let bundled = fake_bundle(&root.join("Aeroric.app/Contents/Helpers"), "build-1");
        // 直接调系统函数，不起 `xattr` 子进程：子进程会继承同时在跑的别的测试刚开的监听。
        const MARK: &std::ffi::CStr = c"com.apple.quarantine";
        let c_path = |path: &Path| {
            std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).expect("path")
        };
        let mark = |path: &Path| {
            let value = b"0081;00000000;Safari;";
            // SAFETY: 三个指针在调用期间都有效，长度如实。
            let rc = unsafe {
                libc::setxattr(
                    c_path(path).as_ptr(),
                    MARK.as_ptr(),
                    value.as_ptr().cast(),
                    value.len(),
                    0,
                    0,
                )
            };
            assert_eq!(rc, 0, "{}", std::io::Error::last_os_error());
        };
        let marked = |path: &Path| {
            // SAFETY: 不给缓冲区，只问长度。
            let length = unsafe {
                libc::getxattr(
                    c_path(path).as_ptr(),
                    MARK.as_ptr(),
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                )
            };
            length >= 0
        };
        let main = "Contents/MacOS/AeroricComputerUse";
        for path in [bundled.clone(), bundled.join(main)] {
            mark(&path);
            assert!(marked(&path));
        }
        let (installed, _) = install_helper(&bundled, &root.join("data/computer")).unwrap();
        for path in [installed.clone(), installed.join(main)] {
            assert!(path.exists());
            assert!(!marked(&path), "{}", path.display());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn env_reads_the_helper_wire_names() {
        let e = Env::from_reply(
            &json!({"ok": true, "front": "com.apple.TextEdit", "locked": false,
            "accessibility": true, "screenRecording": true, "stableSignature": true, "driverPresent": true}),
        );
        assert_eq!(e.front.as_deref(), Some("com.apple.TextEdit"));
        assert!(
            e.accessibility
                && e.screen_recording
                && e.stable_signature
                && e.driver_present
                && !e.locked
        );
    }
}
