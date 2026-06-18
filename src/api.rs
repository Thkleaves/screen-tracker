use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Json},
    routing::{get, post},
    Router,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};

pub static PAUSED: AtomicBool = AtomicBool::new(false);

pub type AppState = Arc<Mutex<Connection>>;

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        let body = Json(serde_json::json!({ "error": self.1 }));
        (self.0, body).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

macro_rules! lock_db {
    ($db:expr) => {
        match $db.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                tracing::warn!("Mutex poisoned, recovered");
                poisoned.into_inner()
            }
        }
    };
}

#[derive(Deserialize)]
pub struct RangeQuery { pub from: Option<String>, pub to: Option<String> }

#[derive(Serialize)]
pub struct AppSummary { pub app_name: String, pub total_seconds: i64, pub sessions: i64 }

#[derive(Serialize)]
pub struct TimelineEntry {
    pub id: i64, pub app_name: String, pub window_title: String,
    pub start_time: String, pub end_time: Option<String>, pub duration_seconds: i64,
}

#[derive(Deserialize)]
pub struct DateQuery { pub date: Option<String> }

#[derive(Serialize)]
pub struct CurrentActivity { pub app_name: String, pub window_title: String, pub elapsed_seconds: i64, pub active: bool }

#[derive(Serialize)]
pub struct SummaryResponse { pub source: String, pub summary: String, pub usage: Option<UsageInfo> }

#[derive(Serialize)]
pub struct UsageInfo { pub prompt_tokens: u32, pub completion_tokens: u32 }

#[derive(Serialize)]
struct AiRequest { model: String, messages: Vec<AiMessage> }
#[derive(Serialize)]
struct AiMessage { role: String, content: String }
#[derive(Deserialize)]
struct AiResponse { choices: Vec<AiChoice>, usage: Option<AiUsage> }
#[derive(Deserialize)]
struct AiChoice { message: AiMessageContent }
#[derive(Deserialize)]
struct AiMessageContent { content: String }
#[derive(Deserialize)]
struct AiUsage { prompt_tokens: u32, completion_tokens: u32 }

async fn get_today(State(db): State<AppState>, Query(q): Query<DateQuery>) -> ApiResult<Vec<AppSummary>> {
    let db = lock_db!(db);
    let date_str = q.date.clone().unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
    let mut stmt = db.prepare(
        "SELECT app_name, SUM(duration_seconds), COUNT(*)
         FROM activity_log WHERE date(start_time) = ?1
         GROUP BY app_name ORDER BY SUM(duration_seconds) DESC",
    ).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("SQL: {}", e)))?;
    let rows = stmt.query_map(rusqlite::params![date_str], |row| {
        Ok(AppSummary { app_name: row.get(0)?, total_seconds: row.get(1)?, sessions: row.get(2)? })
    }).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("query: {}", e)))?;
    let result: Vec<AppSummary> = rows.filter_map(|r| r.ok()).collect();
    Ok(Json(result))
}

async fn get_range(State(db): State<AppState>, Query(params): Query<RangeQuery>) -> ApiResult<Vec<AppSummary>> {
    let from = params.from.unwrap_or_else(|| "1970-01-01".to_string());
    let to = params.to.unwrap_or_else(|| "2099-12-31".to_string());
    let db = lock_db!(db);
    let mut stmt = db.prepare(
        "SELECT app_name, SUM(duration_seconds), COUNT(*)
         FROM activity_log WHERE date(start_time) >= ?1 AND date(start_time) <= ?2
         GROUP BY app_name ORDER BY SUM(duration_seconds) DESC",
    ).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("SQL: {}", e)))?;
    let rows = stmt.query_map(rusqlite::params![from, to], |row| {
        Ok(AppSummary { app_name: row.get(0)?, total_seconds: row.get(1)?, sessions: row.get(2)? })
    }).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("query: {}", e)))?;
    let result: Vec<AppSummary> = rows.filter_map(|r| r.ok()).collect();
    Ok(Json(result))
}

async fn get_current(State(db): State<AppState>) -> ApiResult<CurrentActivity> {
    let db = lock_db!(db);
    match db.query_row(
        "SELECT app_name, window_title, duration_seconds
         FROM activity_log WHERE end_time IS NULL ORDER BY id DESC LIMIT 1",
        [], |row| Ok(CurrentActivity {
            app_name: row.get(0)?, window_title: row.get(1)?,
            elapsed_seconds: row.get(2)?, active: true,
        }),
    ) {
        Ok(a) => Ok(Json(a)),
        Err(_) => Ok(Json(CurrentActivity {
            app_name: "-".into(), window_title: "none".into(),
            elapsed_seconds: 0, active: false,
        })),
    }
}

async fn get_timeline(State(db): State<AppState>, Query(q): Query<DateQuery>) -> ApiResult<Vec<TimelineEntry>> {
    let db = lock_db!(db);
    let date_str = q.date.clone().unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
    let mut stmt = db.prepare(
        "SELECT id, app_name, window_title, start_time, end_time, duration_seconds
         FROM activity_log WHERE date(start_time) = ?1
         ORDER BY start_time DESC LIMIT 500",
    ).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("SQL: {}", e)))?;
    let rows = stmt.query_map(rusqlite::params![date_str], |row| {
        Ok(TimelineEntry {
            id: row.get(0)?, app_name: row.get(1)?, window_title: row.get(2)?,
            start_time: row.get(3)?, end_time: row.get(4)?, duration_seconds: row.get(5)?,
        })
    }).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("query: {}", e)))?;
    let result: Vec<TimelineEntry> = rows.filter_map(|r| r.ok()).collect();
    Ok(Json(result))
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn post_summary(State(db): State<AppState>) -> ApiResult<SummaryResponse> {
    let (apps, timeline) = {
        let db = lock_db!(db);
        let mut stmt = db.prepare(
            "SELECT app_name, SUM(duration_seconds), COUNT(*)
             FROM activity_log WHERE date(start_time) = date('now', 'localtime')
             GROUP BY app_name ORDER BY SUM(duration_seconds) DESC",
        ).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("SQL: {}", e)))?;
        let apps: Vec<AppSummary> = stmt.query_map([], |row| {
            Ok(AppSummary { app_name: row.get(0)?, total_seconds: row.get(1)?, sessions: row.get(2)? })
        }).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{}", e)))?
        .filter_map(|r| r.ok()).collect();

        let mut stmt2 = db.prepare(
            "SELECT id, app_name, window_title, start_time, end_time, duration_seconds
             FROM activity_log WHERE date(start_time) = date('now', 'localtime')
             ORDER BY start_time DESC LIMIT 200",
        ).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("SQL: {}", e)))?;
        let timeline: Vec<TimelineEntry> = stmt2.query_map([], |row| {
            Ok(TimelineEntry {
                id: row.get(0)?, app_name: row.get(1)?, window_title: row.get(2)?,
                start_time: row.get(3)?, end_time: row.get(4)?, duration_seconds: row.get(5)?,
            })
        }).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{}", e)))?
        .filter_map(|r| r.ok()).collect();
        (apps, timeline)
    };

    if crate::config::is_ai_enabled() {
        match call_ai_summary(crate::config::get_ai_config(), &apps, &timeline).await {
            Ok((summary, usage)) => {
                return Ok(Json(SummaryResponse {
                    source: "ai".into(), summary,
                    usage: Some(UsageInfo { prompt_tokens: usage.prompt_tokens, completion_tokens: usage.completion_tokens }),
                }));
            }
            Err(e) => tracing::warn!("AI failed: {}", e),
        }
    }
    Ok(Json(SummaryResponse {
        source: "local".into(), summary: generate_local_summary(&apps, &timeline), usage: None,
    }))
}

async fn call_ai_summary(
    config: &'static crate::config::AiConfig,
    apps: &[AppSummary], timeline: &[TimelineEntry],
) -> Result<(String, AiUsage), Box<dyn std::error::Error>> {
    let total: i64 = apps.iter().map(|a| a.total_seconds).sum();
    let app_lines: Vec<String> = apps.iter().map(|a| {
        let h = a.total_seconds / 3600; let m = (a.total_seconds % 3600) / 60;
        format!("- {}: {}h{}m ({}sessions)", a.app_name, h, m, a.sessions)
    }).collect();
    let tl_lines: Vec<String> = timeline.iter().take(50).map(|t| {
        let ts = t.start_time.get(11..19).unwrap_or("??:??:??");
        let title = if t.window_title.is_empty() { "-" } else { &t.window_title };
        format!("  {} | {} | {}", ts, t.app_name, title)
    }).collect();
    let prompt = format!(
        "Today user screen time: total {}h{}m\nApps:\n{}\nTimeline:\n{}\nSummarize in Chinese 200 chars.",
        total / 3600, (total % 3600) / 60, app_lines.join("\n"), tl_lines.join("\n"),
    );
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20)).build()?;
    let body = AiRequest {
        model: config.model.clone(),
        messages: vec![
            AiMessage { role: "system".into(), content: config.system_prompt.clone() },
            AiMessage { role: "user".into(), content: prompt },
        ],
    };
    let resp = client.post(&config.api_url)
        .header("Authorization", format!("Bearer {}", config.api_key))
        .json(&body).send().await?;
    let ai: AiResponse = resp.json().await?;
    let content = ai.choices.into_iter().next().ok_or("empty AI response")?.message.content;
    let usage = ai.usage.unwrap_or(AiUsage { prompt_tokens: 0, completion_tokens: 0 });
    Ok((content, usage))
}

fn generate_local_summary(apps: &[AppSummary], _tl: &[TimelineEntry]) -> String {
    if apps.is_empty() { return "No activity today.".into(); }
    let total: i64 = apps.iter().map(|a| a.total_seconds).sum();
    let t = &apps[0];
    let mut s = format!("Today {}h{}m, {} apps. Top: {} ({}h{}m, {} sessions).\n",
        total / 3600, (total % 3600) / 60, apps.len(),
        t.app_name, t.total_seconds / 3600, (t.total_seconds % 3600) / 60, t.sessions);
    if apps.len() > 1 {
        s.push_str("Others: ");
        s.push_str(&apps[1..].iter().map(|a| {
            format!("{} {}h{}m", a.app_name, a.total_seconds / 3600, (a.total_seconds % 3600) / 60)
        }).collect::<Vec<_>>().join(", "));
    }
    s
}
async fn get_paused() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "paused": PAUSED.load(Ordering::Relaxed) }))
}

async fn post_toggle_pause() -> Json<serde_json::Value> {
    let was = PAUSED.load(Ordering::Relaxed);
    PAUSED.store(!was, Ordering::Relaxed);
    tracing::info!("Tracker {}", if !was { "paused" } else { "resumed" });
    Json(serde_json::json!({ "paused": !was }))
}


pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/today", get(get_today))
        .route("/api/paused", get(get_paused))
        .route("/api/pause", post(post_toggle_pause))
        .route("/api/summary", post(post_summary))
        .route("/api/range", get(get_range))
        .route("/api/current", get(get_current))
        .route("/api/timeline", get(get_timeline))
        .route("/api/health", get(health))
        .route("/", get(index_handler))
        .layer(tower_http::cors::CorsLayer::permissive())
        .with_state(state)
}

async fn index_handler() -> Result<axum::response::Html<&'static str>, StatusCode> {
    Ok(axum::response::Html(include_str!("../static/index.html")))
}
