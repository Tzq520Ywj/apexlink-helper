use std::process::{Child, Command};

/// Windows 子进程窗口控制：
/// - `hide()`：CREATE_NO_WINDOW，完全隐藏控制台/窗口（工具检测、MCP 测试等后台命令用）
/// - `detached()`：CREATE_NEW_PROCESS_GROUP + DETACHED_PROCESS，不留可见窗口、也不占父进程控制台
///   （打开资源管理器、启动安装脚本等需要独立存活但不闪黑窗的场景）
pub trait NoWindowExt {
    fn hide(&mut self) -> &mut Self;
    fn detached(&mut self) -> &mut Self;
}

impl NoWindowExt for Command {
    fn hide(&mut self) -> &mut Self {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW = 0x08000000
            self.creation_flags(0x0800_0000);
        }
        self
    }

    fn detached(&mut self) -> &mut Self {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            // DETACHED_PROCESS = 0x00000008, CREATE_NEW_PROCESS_GROUP = 0x00000200,
            // CREATE_NO_WINDOW = 0x08000000
            self.creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000);
        }
        self
    }
}

/// 启动后台命令并等待输出（带超时），全程不创建窗口
pub fn output_with_timeout(cmd: &mut Command, timeout: std::time::Duration) -> Result<std::process::Output, String> {
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    cmd.hide();
    let mut child: Child = cmd.spawn().map_err(|e| e.to_string())?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    return Err("timeout".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    child.wait_with_output().map_err(|e| e.to_string())
}
