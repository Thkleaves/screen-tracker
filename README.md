# Screen Tracker

低占用、后台运行的 Windows 屏幕使用时间追踪器，带 Web 仪表盘。

## 特性

- **自动追踪** — 记录哪个应用在前台以及窗口标题
- **低占用** — 默认每 3 秒采样一次，单次采样 <1ms，仅需 ~5MB 内存
- **本地存储** — 数据存储在 `%APPDATA%/screen-tracker/activity.db`，不上传任何信息
- **Web 仪表盘** — 浏览器访问 `http://localhost:3000` 查看实时统计
- **重启不丢失** — SQLite 持久化存储，程序重启数据依然存在
- **开机自启** — 可选安装开机自动启动

## 系统要求

- Windows 10 / Windows 11
- Visual Studio 2022 Build Tools（仅编译时需要，运行时无需）
- Rust 工具链（仅编译时需要）

## 快速开始

### 1. 编译

```bash
# 设置 MSVC 编译环境
call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat"

# 编译发布版本
cargo build --release
```

或直接双击 `start.bat`（会自动设置 VS 环境）。

### 2. 运行

```bash
# 启动追踪 + Web 服务（默认端口 3000）
screen-tracker start

# 指定端口和采样间隔
screen-tracker start --port 8080 --interval 5
```

### 3. 查看仪表盘

打开浏览器访问 [http://localhost:3000](http://localhost:3000)

## 使用方式

### 命令

| 命令 | 说明 |
|------|------|
| `screen-tracker start` | 启动追踪和 Web 服务 |
| `screen-tracker install` | 安装开机自启 |
| `screen-tracker uninstall` | 卸载开机自启 |
| `screen-tracker status` | 查看运行状态 |

### `start` 选项

| 选项 | 默认值 | 说明 |
|------|--------|------|
| `-p, --port` | 3000 | Web 仪表盘端口 |
| `-i, --interval` | 3 | 采样间隔（秒），越小精度越高但 CPU 占用略增 |

### 数据存储

- **数据库位置**: `%APPDATA%\screen-tracker\activity.db`
- **表结构**: `activity_log` 包含 `app_name`（应用名）、`window_title`（窗口标题）、`start_time`、`end_time`、`duration_seconds`
- 所有数据仅存储在本地，不会上传

## API 接口

运行时可访问以下 RESTful API：

| 方法 | 路径 | 说明 |
|------|------|------|
| GET | `/api/today` | 今日各应用使用时长汇总 |
| GET | `/api/range?from=2024-01-01&to=2024-01-31` | 指定日期范围统计 |
| GET | `/api/current` | 当前活跃窗口信息 |
| GET | `/api/timeline` | 今日时间线（最近 500 条） |
| GET | `/api/health` | 健康检查 |

## AI 每日总结

仪表盘提供"生成总结"按钮，可以汇总今日活动记录。

### 本地模式（默认，无需配置）
- 无 AI 配置时自动使用规则引擎生成文本摘要
- 统计总使用时长、应用分布、最常使用的应用

### AI 模式（需配置 API Key）
- 复制 `config.example.toml` 到 `%APPDATA%\screen-tracker\config.toml`
- 填写 `api_key`（或设置环境变量 `SCREEN_TRACKER_AI_KEY`）
- 支持 OpenAI、DeepSeek、Ollama 等兼容 Chat Completions 的 API

### API 端点

| 方法 | 路径 | 说明 |
|------|------|------|
| POST | `/api/summary` | 生成今日活动总结（本地或 AI） |


## 技术架构

```
┌─────────────────────────────────────────────────┐
│                   screen-tracker                  │
│                                                   │
│  ┌────────────┐   ┌───────────┐   ┌──────────┐   │
│  │  Tracker    │   │  SQLite    │   │  Web API  │   │
│  │  (轮询线程) │──▶│  (存储)    │◀──│  (Axum)   │   │
│  │             │   │           │   │           │   │
│  └────────────┘   └───────────┘   └─────┬─────┘   │
│       │                                  │         │
│       ▼                                  ▼         │
│  Windows API                     Browser Dashboard │
│  (GetForegroundWindow)           (Chart.js + HTML) │
└─────────────────────────────────────────────────┘
```

- **语言**: Rust（单二进制，无运行时依赖）
- **窗口追踪**: Windows API (`GetForegroundWindow`, `GetWindowTextW`, `QueryFullProcessImageNameW`)
- **数据存储**: SQLite（WAL 模式，支持并发读写）
- **Web 框架**: Axum（异步、高性能）
- **前端**: 纯 HTML + Chart.js（无构建步骤，嵌入二进制）

## 开发

```bash
# 运行测试
cargo test

# 调试构建
cargo build

# 发布构建（优化 + 无控制台窗口）
cargo build --release
```

### 模块结构

```
src/
├── main.rs      # 入口、CLI 解析、启动逻辑
├── db.rs        # 数据库初始化与操作
├── tracker.rs   # 活动追踪器（窗口轮询）
├── api.rs       # Web API 路由
static/
└── index.html   # 前端仪表盘
```

## 注意事项

- 若采样间隔设为 1 秒，精度更高但会增加 CPU 占用（约 0.1-0.5%）
- 默认 3 秒间隔在精度和性能之间取得了良好平衡
- 程序在 Release 模式下编译为无窗口应用（后台运行，无控制台）

## License

MIT
