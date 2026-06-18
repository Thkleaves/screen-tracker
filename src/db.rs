use rusqlite::{Connection, Result};
use std::path::PathBuf;

/// 获取数据库文件路径
/// 优先使用 %APPDATA%/screen-tracker/activity.db
pub fn get_db_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let dir = PathBuf::from(appdata).join("screen-tracker");
        std::fs::create_dir_all(&dir).ok();
        dir.join("activity.db")
    } else {
        PathBuf::from("activity.db")
    }
}

/// 初始化数据库，创建表结构
pub fn init_db(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS activity_log (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            app_name        TEXT NOT NULL,
            window_title    TEXT NOT NULL DEFAULT '',
            start_time      TEXT NOT NULL,
            end_time        TEXT,
            duration_seconds INTEGER NOT NULL DEFAULT 0
        );

        CREATE INDEX IF NOT EXISTS idx_activity_log_start_time
            ON activity_log(start_time);

        CREATE INDEX IF NOT EXISTS idx_activity_log_end_time
            ON activity_log(end_time);
        ",
    )?;
    Ok(())
}

/// 打开数据库连接并初始化
pub fn open_db(db_path: &std::path::Path) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    // 启用 WAL 模式，提高并发读写性能
    conn.execute_batch("PRAGMA journal_mode=WAL;")?;
    init_db(&conn)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_init_db() {
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();

        // 验证表存在
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='activity_log'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }
}
