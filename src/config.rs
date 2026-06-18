use serde::Deserialize;
use std::sync::OnceLock;
use std::path::PathBuf;

/// AI 配置
#[derive(Clone, Debug)]
pub struct AiConfig {
    pub enabled: bool,
    pub api_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
}

impl AiConfig {
    /// 空配置（AI 功能关闭）
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            api_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            system_prompt: String::new(),
        }
    }

    /// 从配置目录加载
    pub fn load() -> Self {
        let config_path = get_config_path();
        if !config_path.exists() {
            return Self::disabled();
        }

        let content = match std::fs::read_to_string(&config_path) {
            Ok(c) => c,
            Err(_) => return Self::disabled(),
        };

        let raw: RawConfig = match toml::from_str(&content) {
            Ok(c) => c,
            Err(_) => return Self::disabled(),
        };

        let ai = raw.ai.unwrap_or_default();

        // api_key 优先级：环境变量 > 配置文件
        let api_key = std::env::var("SCREEN_TRACKER_AI_KEY")
            .ok()
            .filter(|k| !k.is_empty())
            .or_else(|| {
                let k = ai.api_key.unwrap_or_default();
                if k.is_empty() { None } else { Some(k) }
            })
            .unwrap_or_default();

        let enabled = ai.enabled.unwrap_or(false) && !api_key.is_empty();

        Self {
            enabled,
            api_url: ai.api_url.unwrap_or_else(|| "https://api.openai.com/v1/chat/completions".into()),
            api_key,
            model: ai.model.unwrap_or_else(|| "gpt-4o-mini".into()),
            system_prompt: ai.system_prompt.unwrap_or_else(|| {
                "你是用户的桌面活动分析助手。根据屏幕使用时间数据，简洁总结用户的今日活动，分析生产力并提出改进建议，200字以内。".into()
            }),
        }
    }
}

/// 原始 TOML 结构
#[derive(Deserialize)]
struct RawConfig {
    ai: Option<RawAiConfig>,
}

#[derive(Deserialize, Default)]
struct RawAiConfig {
    enabled: Option<bool>,
    api_url: Option<String>,
    api_key: Option<String>,
    model: Option<String>,
    system_prompt: Option<String>,
}

/// 配置文件路径：%APPDATA%/screen-tracker/config.toml
fn get_config_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("screen-tracker").join("config.toml")
    } else {
        PathBuf::from("config.toml")
    }
}

/// 全局 AI 配置（懒加载，首次调用时读取配置）
static AI_CONFIG: OnceLock<AiConfig> = OnceLock::new();

/// 获取 AI 配置引用
pub fn get_ai_config() -> &'static AiConfig {
    AI_CONFIG.get_or_init(|| {
        let config = AiConfig::load();
        tracing::info!("AI 总结功能: {}", if config.enabled { "已启用" } else { "未配置" });
        config
    })
}

/// 是否启用 AI 总结
pub fn is_ai_enabled() -> bool {
    get_ai_config().enabled
}
