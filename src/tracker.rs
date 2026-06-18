use chrono::Local;
use rusqlite::Connection;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tracing::{debug, error, info};

/// 窗口信息
#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    pub app_name: String,
    pub window_title: String,
}

/// 获取当前前台窗口的应用名和标题
///
/// 使用 Windows API：
/// 1. `GetForegroundWindow()` 获取前台窗口句柄
/// 2. `GetWindowTextW()` 获取窗口标题
/// 3. `GetWindowThreadProcessId()` + `OpenProcess()` + `QueryFullProcessImageNameW()` 获取进程路径
fn get_foreground_window_info() -> Option<WindowInfo> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
        use windows::core::PWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }

        // 获取窗口标题
        let mut title_buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, &mut title_buf);
        let window_title = if len > 0 {
            String::from_utf16_lossy(&title_buf[..len as usize])
        } else {
            String::new()
        };

        // 获取进程 ID
        let mut pid: u32 = 0;
        let _thread_id = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return Some(WindowInfo {
                app_name: "<Unknown>".to_string(),
                window_title,
            });
        }

        // 打开进程并获取完整路径
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
        if process.is_err() {
            return Some(WindowInfo {
                app_name: format!("<PID:{}>", pid),
                window_title,
            });
        }
        let process: HANDLE = process.unwrap();

        let mut path_buf = [0u16; 1024];
        let mut path_len: u32 = path_buf.len() as u32;
        let lpexename = PWSTR(path_buf.as_mut_ptr());
        if QueryFullProcessImageNameW(process, PROCESS_NAME_FORMAT(0), lpexename, &mut path_len).is_ok() {
            let path = String::from_utf16_lossy(&path_buf[..path_len as usize]);
            // 从路径中提取 EXE 文件名（如 "chrome.exe"）
            let app_name_raw = std::path::Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| format!("<PID:{}>", pid));
            let app_name = prettify_app_name(&app_name_raw);
            Some(WindowInfo {
                app_name,
                window_title,
            })
        } else {
            Some(WindowInfo {
                app_name: format!("<PID:{}>", pid),
                window_title,
            })
        }
    }
}


/// 不需要追踪的系统进程（后台噪音）
const SKIP_APPS: &[&str] = &[
    "explorer.exe",
    "SearchHost.exe",
    "ShellExperienceHost.exe",
    "TextInputHost.exe",
    "shellexperiencehost.exe",
];

/// 美化应用名：去 .exe 后缀 + 品牌名映射
fn prettify_app_name(raw: &str) -> String {
    // 去掉 .exe 后缀
    let name = raw.strip_suffix(".exe").unwrap_or(raw);
    
    match name.to_lowercase().as_str() {
        "msedge" => "Edge",
        "chrome" => "Chrome",
        "firefox" => "Firefox",
        "devenv" => "Visual Studio",
        "code" => "VS Code",
        "notepad" => "记事本",
        "explorer" => "文件资源管理器",
        _ => name,
    }.to_string()
}

/// 判断是否应跳过该窗口（系统后台噪音）
fn should_skip(window: &WindowInfo) -> bool {
    // explorer.exe 且标题为空 → 桌面空闲，跳过
    if window.app_name.eq_ignore_ascii_case("explorer.exe") && window.window_title.is_empty() {
        return true;
    }
    // 其他明确的系统噪音
    if SKIP_APPS.iter().any(|a| window.app_name.eq_ignore_ascii_case(a)) {
        return true;
    }
    false
}
pub fn start_tracking(
    db_path: String,
    interval_secs: u64,
    running: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let conn = match Connection::open(&db_path) {
            Ok(c) => {
                // 启用 WAL 模式
                let _ = c.execute_batch("PRAGMA journal_mode=WAL;");
                c
            }
            Err(e) => {
                error!("无法打开数据库 {}: {}", db_path, e);
                return;
            }
        };

        // 确保表存在
        if let Err(e) = crate::db::init_db(&conn) {
            error!("数据库初始化失败: {}", e);
            return;
        }

        info!(
            "追踪器已启动，间隔 {} 秒，数据库: {}",
            interval_secs, db_path
        );

        let mut current_record_id: Option<i64> = None;
        let mut last_window: Option<WindowInfo> = None;

        while running.load(Ordering::Relaxed) {
            // Pause: close current record, sleep 1s
            if crate::api::PAUSED.load(Ordering::Relaxed) {
                if let Some(record_id) = current_record_id.take() {
                    let now = Local::now().format("%Y-%m-%dT%H:%M:%S%.3f").to_string();
                    let _ = conn.execute(
                        "UPDATE activity_log SET end_time = ?1 WHERE id = ?2",
                        rusqlite::params![now, record_id],
                    );
                    last_window = None;
                }
                thread::sleep(Duration::from_secs(1));
                continue;
            }

            let now = Local::now().format("%Y-%m-%dT%H:%M:%S%.3f").to_string();

            match get_foreground_window_info() {
                Some(window) => {
                    // 跳过系统噪音窗口（explorer 桌面等）
                    if should_skip(&window) {
                        thread::sleep(Duration::from_secs(interval_secs));
                        continue;
                    }
                    // 窗口未变化：更新当前记录的持续时间和结束时间
                    if last_window.as_ref() == Some(&window) {
                        if let Some(record_id) = current_record_id {
                            if let Err(e) = conn.execute(
                                "UPDATE activity_log SET duration_seconds = duration_seconds + ?1 WHERE id = ?2",
                                rusqlite::params![interval_secs as i64, record_id],
                            ) {
                                debug!("更新记录失败: {}", e);
                            }
                        }
                    } else {
                        // 窗口变化：结束旧记录，创建新记录
                        // 关闭旧记录
                        if let Some(record_id) = current_record_id {
                            let _ = conn.execute(
                                "UPDATE activity_log SET end_time = ?1 WHERE id = ?2",
                                rusqlite::params![now, record_id],
                            );
                        }

                        // 插入新记录
                        match conn.execute(
                            "INSERT INTO activity_log (app_name, window_title, start_time, end_time, duration_seconds) VALUES (?1, ?2, ?3, NULL, 0)",
                            rusqlite::params![window.app_name, window.window_title, now],
                        ) {
                            Ok(_) => {
                                current_record_id = Some(conn.last_insert_rowid());
                            }
                            Err(e) => {
                                debug!("插入记录失败: {}", e);
                                current_record_id = None;
                            }
                        }

                        last_window = Some(window);
                    }
                }
                None => {
                    // 无法获取前台窗口（如锁屏时），结束当前记录
                    if let Some(record_id) = current_record_id {
                        let _ = conn.execute(
                            "UPDATE activity_log SET end_time = ?1 WHERE id = ?2",
                            rusqlite::params![now, record_id],
                        );
                        current_record_id = None;
                        last_window = None;
                    }
                }
            }

            thread::sleep(Duration::from_secs(interval_secs));
        }

        // 退出前结束当前活跃记录
        if let Some(record_id) = current_record_id {
            let now = Local::now().format("%Y-%m-%dT%H:%M:%S%.3f").to_string();
            let _ = conn.execute(
                "UPDATE activity_log SET end_time = ?1 WHERE id = ?2",
                rusqlite::params![now, record_id],
            );
        }

        info!("追踪器已停止");
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_window_info_equality() {
        let a = WindowInfo {
            app_name: "chrome.exe".into(),
            window_title: "GitHub".into(),
        };
        let b = WindowInfo {
            app_name: "chrome.exe".into(),
            window_title: "GitHub".into(),
        };
        assert_eq!(a, b);

        let c = WindowInfo {
            app_name: "chrome.exe".into(),
            window_title: "Different".into(),
        };
        assert_ne!(a, c);
    }
}
