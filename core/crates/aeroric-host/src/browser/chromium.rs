//! 无头 Chromium 进程：找可执行文件、直接 spawn（不经 `open` / LaunchServices）、
//! 放进独立进程组、读 DevTools 端点、结束时杀整个进程组；宿主启动时清理
//! 上次遗留的进程（spike：daemon 死后 Chromium 的 14 个进程会一直留着）。

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// 记下 Chromium 主进程 pid 的文件（在 profile 目录里），用于清理遗留进程。
const PID_FILE: &str = "aeroric-chromium.pid";

/// 按顺序找：环境变量 `AERORIC_CHROMIUM`，然后系统里装的 Chromium 系浏览器。
/// 只用它的可执行文件，profile 是 Aeroric 自己的目录，不碰用户日常的浏览器数据。
pub fn find_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("AERORIC_CHROMIUM").map(PathBuf::from) {
        if path.is_file() {
            return Some(path);
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let candidates = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    ];
    candidates
        .iter()
        .map(PathBuf::from)
        .chain(
            candidates
                .iter()
                .map(|c| home.join(c.trim_start_matches('/'))),
        )
        .find(|p| p.is_file())
}

/// 启动参数。`--headless=new` 必须在（守卫：没有它就不启动）。
pub fn args(profile: &Path, width: u32, height: u32) -> Vec<String> {
    vec![
        "--headless=new".into(),
        "--remote-debugging-port=0".into(),
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-background-networking".into(),
        "--disable-component-update".into(),
        "--disable-default-apps".into(),
        "--disable-sync".into(),
        "--disable-features=Translate,MediaRouter".into(),
        "--password-store=basic".into(),
        "--use-mock-keychain".into(),
        "--hide-scrollbars".into(),
        "--mute-audio".into(),
        format!("--window-size={width},{height}"),
        "about:blank".into(),
    ]
}

pub struct Chromium {
    child: Child,
    pub ws_url: String,
    profile: PathBuf,
}

#[derive(Debug)]
pub struct LaunchError(pub String);

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Chromium {
    pub fn launch(binary: &Path, profile: &Path, downloads: &Path) -> Result<Self, LaunchError> {
        std::fs::create_dir_all(profile)
            .map_err(|e| LaunchError(format!("建不了浏览器数据目录：{e}")))?;
        std::fs::create_dir_all(downloads)
            .map_err(|e| LaunchError(format!("建不了下载目录：{e}")))?;
        reap_leftover(profile);
        let port_file = profile.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&port_file);
        let args = args(profile, 1280, 800);
        assert_headless(&args).map_err(LaunchError)?;
        let mut command = Command::new(binary);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // 独立进程组：结束时连同渲染、GPU 等子进程一起杀掉。
            command.process_group(0);
        }
        let child = command
            .spawn()
            .map_err(|e| LaunchError(format!("启动浏览器失败（{}）：{e}", binary.display())))?;
        let _ = std::fs::write(profile.join(PID_FILE), child.id().to_string());
        let mut chromium = Self {
            child,
            ws_url: String::new(),
            profile: profile.to_path_buf(),
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(text) = std::fs::read_to_string(&port_file) {
                let mut lines = text.lines();
                if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                    chromium.ws_url = format!("ws://127.0.0.1:{}{}", port.trim(), path.trim());
                    return Ok(chromium);
                }
            }
            if let Ok(Some(status)) = chromium.child.try_wait() {
                return Err(LaunchError(format!(
                    "浏览器启动后立刻退出了（{status}）；可能这个 profile 正被另一个浏览器占用"
                )));
            }
            if Instant::now() > deadline {
                return Err(LaunchError("浏览器 20 秒内没有就绪".into()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Chromium {
    fn drop(&mut self) {
        kill_group(self.child.id());
        let _ = self.child.wait();
        let _ = std::fs::remove_file(self.profile.join(PID_FILE));
    }
}

/// 守卫：没有 `--headless=new` 不启动。
pub fn assert_headless(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--headless=new") {
        Ok(())
    } else {
        Err("浏览器只能以无头方式启动".into())
    }
}

#[cfg(unix)]
fn kill_group(pid: u32) {
    // SAFETY: 向自己 spawn 的进程组发信号；pid 来自 Child。
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGTERM);
    }
    std::thread::sleep(Duration::from_millis(300));
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn kill_group(_pid: u32) {}

/// 上次宿主退出时留下的 Chromium：按 profile 里记的 pid 杀它的进程组，
/// 再删掉 Chromium 的单例锁。只杀命令行里带着这个 profile 目录的进程，
/// 不会误杀 pid 被复用的别的程序。
pub fn reap_leftover(profile: &Path) {
    let pid_file = profile.join(PID_FILE);
    if let Some(pid) = std::fs::read_to_string(&pid_file)
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
    {
        if command_line_mentions(pid, profile) {
            kill_group(pid);
        }
        let _ = std::fs::remove_file(&pid_file);
    }
    for lock in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
        let _ = std::fs::remove_file(profile.join(lock));
    }
}

fn command_line_mentions(pid: u32, profile: &Path) -> bool {
    let Ok(out) = Command::new("/bin/ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&out.stdout).contains(&profile.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_args_are_headless_and_use_our_profile() {
        let a = args(Path::new("/tmp/p"), 1280, 800);
        assert!(assert_headless(&a).is_ok());
        assert!(a.contains(&"--user-data-dir=/tmp/p".to_string()));
        assert!(assert_headless(&["--remote-debugging-port=0".into()]).is_err());
    }

    /// 源码守卫：端口实现里不出现经 LaunchServices 打开的调用。
    #[test]
    fn the_browser_port_never_goes_through_launch_services() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/browser");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            for banned in [
                concat!("NSWork", "space"),
                concat!("Command::new(\"", "open\")"),
                concat!("\"/usr/bin/", "open\""),
            ] {
                assert!(
                    !text.contains(banned),
                    "{} 里出现了 {banned}",
                    path.display()
                );
            }
        }
    }
}
