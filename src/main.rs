#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod config;
mod db;
mod tracker;

use clap::{Parser, Subcommand};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tracing::info;

/// Screen Tracker — 记录屏幕使用情况的桌面工具
#[derive(Parser)]
#[command(name = "screen-tracker", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// 启动追踪和 Web 服务
    Start {
        /// Web 服务端口
        #[arg(short, long, default_value = "3000")]
        port: u16,

        /// 采样间隔（秒）
        #[arg(short, long, default_value = "3")]
        interval: u64,
    },
    /// 安装开机自启
    Install,
    /// 卸载开机自启
    Uninstall,
    /// 查看运行状态
    Status,
}

#[tokio::main]
async fn main() {
    // 配置日志：文件 + 控制台（控制台在 GUI 模式下无输出）
    let log_dir = {
        let p = db::get_db_path();
        p.parent().unwrap().to_path_buf()
    };
    let file_appender = tracing_appender::rolling::never(&log_dir, "error.log");
    let (non_blocking, _guard) = tracing_appender::non_blocking(file_appender);

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "screen_tracker=info,tower_http=info".into()),
        )
        .with_writer(non_blocking)
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Start { port, interval } => {
            run(port, interval).await;
        }
        Commands::Install => {
            install_startup();
        }
        Commands::Uninstall => {
            uninstall_startup();
        }
        Commands::Status => {
            print_status();
        }
    }
}

/// 主运行逻辑：启动追踪器 + Web 服务
async fn run(requested_port: u16, interval_secs: u64) {
    let db_path = db::get_db_path();
    let db_path_str = db_path.to_string_lossy().to_string();
    info!("数据库路径: {}", db_path_str);

    // 打开数据库连接
    let conn = match db::open_db(&db_path) {
        Ok(c) => Arc::new(std::sync::Mutex::new(c)),
        Err(e) => {
            tracing::error!("无法打开数据库: {}", e);
            return;
        }
    };

    // 启动追踪器（后台线程）
    let running = Arc::new(AtomicBool::new(true));
    let tracker_running = running.clone();
    let tracker_handle = tracker::start_tracking(
        db_path_str.clone(),
        interval_secs,
        tracker_running,
    );

    // 端口绑定：重试 5 次，每次递增端口号
    let mut port = requested_port;
    let listener = loop {
        let addr = format!("0.0.0.0:{}", port);
        match tokio::net::TcpListener::bind(&addr).await {
            Ok(l) => break l,
            Err(e) => {
                if port < requested_port + 5 {
                    tracing::warn!("端口 {} 被占用 ({}), 尝试 {}", port, e, port + 1);
                    port += 1;
                } else {
                    tracing::error!("端口 {}~{} 均不可用，启动失败", requested_port, port);
                    running.store(false, Ordering::Relaxed);
                    let _ = tracker_handle.join();
                    return;
                }
            }
        }
    };

    info!("Web 仪表盘: http://localhost:{}", port);

    let state = conn.clone();
    let app = api::build_router(state);

    tokio::select! {
        result = axum::serve(listener, app) => {
            if let Err(e) = result {
                tracing::error!("Web 服务错误: {}", e);
            }
        }
        _ = tokio::signal::ctrl_c() => {
            info!("收到退出信号，正在停止...");
        }
    }

    running.store(false, Ordering::Relaxed);
    let _ = tracker_handle.join();
    info!("程序已退出");
}

/// 安装开机自启（在 Startup 目录创建快捷方式）
fn install_startup() {
    let startup_dir = get_startup_dir();
    let exe_path = get_exe_path();
    let lnk_path = startup_dir.join("screen-tracker.lnk");

    if lnk_path.exists() {
        info!("开机自启已存在: {}", lnk_path.display());
        return;
    }

    // 使用 PowerShell 创建快捷方式
    let ps_script = format!(
        r#"$WshShell = New-Object -ComObject WScript.Shell
$Shortcut = $WshShell.CreateShortcut("{}")
$Shortcut.TargetPath = "{}"
$Shortcut.Arguments = "start"
$Shortcut.WorkingDirectory = "{}"
$Shortcut.Save()"#,
        lnk_path.display(),
        exe_path.display(),
        exe_path.parent().unwrap_or(std::path::Path::new(".")).display(),
    );

    match std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps_script])
        .output()
    {
        Ok(output) if output.status.success() => {
            info!("开机自启已安装: {}", lnk_path.display());
        }
        Ok(output) => {
            tracing::error!(
                "安装开机自启失败: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Err(e) => {
            tracing::error!("无法运行 PowerShell: {}", e);
        }
    }
}

/// 卸载开机自启
fn uninstall_startup() {
    let startup_dir = get_startup_dir();
    let lnk_path = startup_dir.join("screen-tracker.lnk");

    if lnk_path.exists() {
        match std::fs::remove_file(&lnk_path) {
            Ok(_) => info!("开机自启已卸载: {}", lnk_path.display()),
            Err(e) => tracing::error!("卸载开机自启失败: {}", e),
        }
    } else {
        info!("开机自启未安装");
    }
}

/// 查看状态
fn print_status() {
    let lnk_path = get_startup_dir().join("screen-tracker.lnk");
    let db_path = db::get_db_path();

    println!("=== Screen Tracker 状态 ===");
    println!("数据库路径: {}", db_path.display());

    if db_path.exists() {
        let size = std::fs::metadata(&db_path)
            .map(|m| m.len())
            .unwrap_or(0);
        println!("数据库大小: {} bytes", size);
    } else {
        println!("数据库: 尚未创建");
    }

    println!(
        "开机自启: {}",
        if lnk_path.exists() {
            "已安装"
        } else {
            "未安装"
        }
    );

    let proc_name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| "screen-tracker.exe".to_string());

    match std::process::Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {}", proc_name), "/NH"])
        .output()
    {
        Ok(output) => {
            let out = String::from_utf8_lossy(&output.stdout);
            let count = out.lines().filter(|l| l.contains(&proc_name)).count();
            println!("运行实例数: {}", count);
        }
        Err(_) => {
            println!("运行实例数: 无法检测");
        }
    }

    println!("\n启动方式: screen-tracker start");
    println!("帮助: screen-tracker --help");
}

fn get_startup_dir() -> std::path::PathBuf {
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
    std::path::PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Startup")
}

fn get_exe_path() -> std::path::PathBuf {
    std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("screen-tracker.exe"))
}
