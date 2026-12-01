pub mod bot;
pub mod config;
pub mod mapping;
pub mod user;

#[cfg(test)]
mod tests;

pub use bot::{TelegramBotFactory, TelegramBotSession};
pub use config::{
    ConfigSource, DEFAULT_BOT_API_BASE_URL, GlobalTelegramConfig, ResolvedEndpoint,
    ResolvedTelegramApi, SharedGlobalTelegramConfig, TG_API_HASH_ENV, TG_API_ID_ENV,
    TG_BOT_API_URL_ENV, TG_PROXY_URL_ENV, TelegramBotSettings, TelegramUserSettings,
    extract_bot_id_from_token, resolve_bot_api_base_url, resolve_proxy_url, resolve_telegram_api,
};
pub use user::{
    ReadyTelegramUserAccount, TelegramUserFactory, TelegramUserLoginManager, TelegramUserSession,
    TgLoginStepResult, TgPhoneStartRequest, TgQrStartRequest, TgQrStartResult,
};
