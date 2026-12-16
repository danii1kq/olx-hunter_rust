//! Telegram Bot API client, Mini App authentication and webhook commands.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::service::db_call;
use crate::storage;

/// Server-side Telegram configuration loaded from the environment.
#[derive(Debug, Clone)]
pub struct TelegramSettings {
    pub bot_token: String,
    pub webhook_secret: Option<String>,
    pub session_secret: String,
    pub public_base_url: Option<String>,
    pub admin_ids: Vec<i64>,
    /// Users exempt from the per-run and per-day model request limits.
    pub unlimited_ids: Vec<i64>,
}

/// Telegram IDs exempt from model request limits, from the environment.
/// Read on demand so the service layer applies the same list as the API
/// settings, including for runs started before unlimited was granted.
pub fn env_unlimited_ids() -> Vec<i64> {
    parse_telegram_ids(std::env::var("UNLIMITED_TELEGRAM_IDS").ok())
}

/// Administrator Telegram IDs from the environment (owner-only access).
pub fn env_admin_ids() -> Vec<i64> {
    parse_telegram_ids(std::env::var("ADMIN_TELEGRAM_IDS").ok())
}

/// True when the user is listed in `ADMIN_TELEGRAM_IDS` right now.
pub fn is_env_admin(user_id: i64) -> bool {
    env_admin_ids().contains(&user_id)
}

/// Server-side model request limits for Telegram users from
/// `TELEGRAM_MAX_PER_RUN` / `TELEGRAM_MAX_PER_DAY`; defaults match the
/// built-in config defaults (20 per run, 50 per day).
pub fn server_model_limits() -> (u32, u32) {
    let parse = |name: &str, default: u32| -> u32 {
        std::env::var(name)
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(default)
    };
    (
        parse("TELEGRAM_MAX_PER_RUN", 20),
        parse("TELEGRAM_MAX_PER_DAY", 50),
    )
}

/// Enforces server-managed model limits for a Telegram workspace owner.
/// `UNLIMITED_TELEGRAM_IDS` users get `0/0`; everyone else is capped to
/// the server limits (a `0` = unlimited value in a saved profile is
/// treated as exceeding the limit, not as a bypass). Local runs (no
/// owner) keep whatever their config file says.
pub fn apply_server_model_limits(owner_user_id: Option<i64>, config: &mut crate::config::Config) {
    apply_model_limits(owner_user_id, config, &env_unlimited_ids());
}

pub(crate) fn apply_model_limits(
    owner_user_id: Option<i64>,
    config: &mut crate::config::Config,
    unlimited: &[i64],
) {
    let Some(user_id) = owner_user_id else {
        return;
    };
    if unlimited.contains(&user_id) {
        config.ai.max_per_run = 0;
        config.ai.max_per_day = 0;
        return;
    }
    let (max_run, max_day) = server_model_limits();
    let cap = |value: u32, limit: u32| {
        if value == 0 || value > limit {
            limit
        } else {
            value
        }
    };
    config.ai.max_per_run = cap(config.ai.max_per_run, max_run);
    config.ai.max_per_day = cap(config.ai.max_per_day, max_day);
}

/// Parses a comma-separated Telegram ID list from an environment variable.
fn parse_telegram_ids(value: Option<String>) -> Vec<i64> {
    value
        .unwrap_or_default()
        .split(',')
        .filter_map(|part| part.trim().parse::<i64>().ok())
        .collect()
}

impl TelegramSettings {
    /// Returns `None` when no bot token is configured (local mode).
    pub fn from_env() -> Result<Option<Self>, String> {
        let bot_token = std::env::var("TELEGRAM_BOT_TOKEN")
            .unwrap_or_default()
            .trim()
            .to_string();
        if bot_token.is_empty() {
            return Ok(None);
        }
        if !bot_token.contains(':') {
            return Err("TELEGRAM_BOT_TOKEN выглядит некорректно".into());
        }
        let webhook_secret = std::env::var("TELEGRAM_WEBHOOK_SECRET")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        // Never derive the session secret from the bot token: a leaked
        // token must not double as a session forgery key. Without an
        // explicit secret each process gets an ephemeral random one
        // (sessions simply restart with the app; initData re-auth is
        // transparent to users).
        let session_secret = std::env::var("TELEGRAM_SESSION_SECRET")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| {
                eprintln!("TELEGRAM_SESSION_SECRET не задан: используется эфемерный секрет сессии");
                format!(
                    "{}{}",
                    uuid::Uuid::new_v4().simple(),
                    uuid::Uuid::new_v4().simple()
                )
            });
        let public_base_url = std::env::var("PUBLIC_BASE_URL")
            .ok()
            .map(|value| value.trim().trim_end_matches('/').to_string())
            .filter(|value| !value.is_empty());
        if let Some(url) = &public_base_url {
            let parsed =
                url::Url::parse(url).map_err(|_| "PUBLIC_BASE_URL некорректен".to_string())?;
            if parsed.scheme() != "https" {
                return Err("PUBLIC_BASE_URL должен быть HTTPS".into());
            }
        }
        let admin_ids = parse_telegram_ids(std::env::var("ADMIN_TELEGRAM_IDS").ok());
        let unlimited_ids = env_unlimited_ids();
        Ok(Some(Self {
            bot_token,
            webhook_secret,
            session_secret,
            public_base_url,
            admin_ids,
            unlimited_ids,
        }))
    }

    pub fn is_admin(&self, user_id: i64) -> bool {
        self.admin_ids.contains(&user_id)
    }

    /// Unlimited users bypass the per-run and per-day model request limits.
    pub fn is_unlimited(&self, user_id: i64) -> bool {
        self.unlimited_ids.contains(&user_id)
    }
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

/// HMAC-SHA256 built on the already-used `sha2` crate.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut key_block = [0u8; BLOCK];
    if key.len() > BLOCK {
        let hashed = Sha256::digest(key);
        key_block[..hashed.len()].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    for byte in &key_block {
        inner.update([byte ^ 0x36]);
    }
    inner.update(message);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    for byte in &key_block {
        outer.update([byte ^ 0x5c]);
    }
    outer.update(inner_hash);
    outer.finalize().into()
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Verified identity extracted from Telegram `initData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitUser {
    pub user_id: i64,
    pub username: Option<String>,
    pub first_name: Option<String>,
    pub query_id: Option<String>,
    pub auth_date: i64,
}

#[derive(Debug, Deserialize)]
struct TelegramUserJson {
    id: i64,
    username: Option<String>,
    first_name: Option<String>,
}

/// Validates Mini App `initData` exactly as Telegram documents it.
pub fn validate_init_data(
    init_data: &str,
    bot_token: &str,
    now_unix: i64,
) -> Result<InitUser, String> {
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(init_data.as_bytes())
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let get = |name: &str| {
        pairs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let hash = get("hash").ok_or("initData без hash")?;
    let mut checked: Vec<&(String, String)> =
        pairs.iter().filter(|(key, _)| key != "hash").collect();
    checked.sort_by(|a, b| a.0.cmp(&b.0));
    let data_check = checked
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n");
    let secret = hmac_sha256(b"WebAppData", bot_token.as_bytes());
    let expected = hex_lower(&hmac_sha256(&secret, data_check.as_bytes()));
    if !constant_time_eq(&expected, &hash.to_lowercase()) {
        return Err("подпись initData не совпадает".into());
    }
    let auth_date: i64 = get("auth_date")
        .ok_or("initData без auth_date")?
        .parse()
        .map_err(|_| "auth_date некорректен".to_string())?;
    if auth_date > now_unix + 60 || now_unix - auth_date > 300 {
        return Err("initData устарел".into());
    }
    let user_text = get("user").ok_or("initData без пользователя")?;
    let user: TelegramUserJson = serde_json::from_str(&user_text)
        .map_err(|_| "пользователь в initData некорректен".to_string())?;
    Ok(InitUser {
        user_id: user.id,
        username: user.username,
        first_name: user.first_name,
        query_id: get("query_id"),
        auth_date,
    })
}

/// Issues a short-lived signed session token for the Mini App.
pub fn issue_session(user_id: i64, epoch: i64, secret: &str, now_unix: i64) -> String {
    let payload = format!("{user_id}.{}.{epoch}", now_unix + 900);
    let mac = hex_lower(&hmac_sha256(secret.as_bytes(), payload.as_bytes()));
    format!("{payload}.{mac}")
}

/// Verifies a session token and returns `(user_id, epoch)`.
pub fn verify_session(token: &str, secret: &str, now_unix: i64) -> Option<(i64, i64)> {
    let (payload, mac) = token.rsplit_once('.')?;
    let expected = hex_lower(&hmac_sha256(secret.as_bytes(), payload.as_bytes()));
    if !constant_time_eq(&expected, mac) {
        return None;
    }
    let mut fields = payload.split('.');
    let user_id: i64 = fields.next()?.parse().ok()?;
    let expires: i64 = fields.next()?.parse().ok()?;
    let epoch: i64 = fields.next()?.parse().ok()?;
    if fields.next().is_some() || expires <= now_unix {
        return None;
    }
    Some((user_id, epoch))
}

/// Classified Telegram Bot API failure. `retry_after` comes from the
/// platform's flood control, `blocked` marks recipients that will never
/// accept messages until they unblock the bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramError {
    pub message: String,
    pub retry_after: Option<u64>,
    pub blocked: bool,
}

impl std::fmt::Display for TelegramError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for TelegramError {}

impl From<TelegramError> for String {
    fn from(error: TelegramError) -> Self {
        error.message
    }
}

impl TelegramError {
    fn transient(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retry_after: None,
            blocked: false,
        }
    }
}

/// Minimal Telegram Bot API client; the token never reaches logs or errors.
#[derive(Clone)]
pub struct BotClient {
    client: reqwest::Client,
    token: String,
    base_url: String,
}

impl BotClient {
    pub fn new(token: &str) -> Result<Self, String> {
        Self::with_base_url("https://api.telegram.org", token)
    }

    /// Allows integration tests to route Bot API calls to a local fake
    /// Telegram server while keeping the real request handling.
    pub fn with_base_url(base_url: &str, token: &str) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            client,
            token: token.to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
        })
    }

    async fn call(&self, method: &str, body: Value) -> Result<Value, TelegramError> {
        let url = format!("{}/bot{}/{method}", self.base_url, self.token);
        Self::send(self.client.post(&url).json(&body)).await
    }

    async fn send(request: reqwest::RequestBuilder) -> Result<Value, TelegramError> {
        let mut response = request
            .send()
            .await
            .map_err(|_| TelegramError::transient("Telegram API недоступен"))?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| TelegramError::transient("Telegram API вернул неожиданный ответ"))?
        {
            if bytes.len() + chunk.len() > 256 * 1024 {
                return Err(TelegramError::transient(
                    "Telegram API вернул слишком большой ответ",
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| TelegramError::transient("Telegram API вернул неожиданный ответ"))?;
        if value.get("ok").and_then(Value::as_bool) != Some(true) {
            let description = value
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("ошибка Telegram API");
            let lowered = description.to_lowercase();
            let error_code = value.get("error_code").and_then(Value::as_i64);
            let retry_after = value
                .get("parameters")
                .and_then(|parameters| parameters.get("retry_after"))
                .and_then(Value::as_u64)
                .or_else(|| {
                    let marker = "retry after ";
                    lowered.find(marker).and_then(|index| {
                        lowered[index + marker.len()..]
                            .split_whitespace()
                            .next()
                            .and_then(|part| part.trim_matches('.').parse::<u64>().ok())
                    })
                });
            let blocked = error_code == Some(403)
                && (lowered.contains("bot was blocked")
                    || lowered.contains("user is deactivated")
                    || lowered.contains("chat not found"))
                || lowered.contains("chat not found");
            return Err(TelegramError {
                message: format!("Telegram API: {description}"),
                retry_after,
                blocked,
            });
        }
        Ok(value.get("result").cloned().unwrap_or(Value::Null))
    }

    pub async fn send_message(
        &self,
        chat_id: i64,
        text: &str,
        markup: Option<Value>,
    ) -> Result<Value, TelegramError> {
        let mut body = json!({"chat_id": chat_id, "text": text, "disable_web_page_preview": true});
        if let Some(markup) = markup {
            body["reply_markup"] = markup;
        }
        self.call("sendMessage", body).await
    }

    pub async fn send_photo(
        &self,
        chat_id: i64,
        photo_url: &str,
        caption: &str,
        markup: Option<Value>,
    ) -> Result<Value, TelegramError> {
        let mut body = json!({"chat_id": chat_id, "photo": photo_url, "caption": caption});
        if let Some(markup) = markup {
            body["reply_markup"] = markup;
        }
        self.call("sendPhoto", body).await
    }

    pub async fn send_document(
        &self,
        chat_id: i64,
        name: String,
        csv: String,
    ) -> Result<(), TelegramError> {
        let url = format!("{}/bot{}/sendDocument", self.base_url, self.token);
        let document = reqwest::multipart::Part::bytes(csv.into_bytes())
            .file_name(name)
            .mime_str("text/csv; charset=utf-8")
            .map_err(|_| TelegramError::transient("Не удалось подготовить CSV"))?;
        let form = reqwest::multipart::Form::new()
            .text("chat_id", chat_id.to_string())
            .part("document", document);
        Self::send(self.client.post(&url).multipart(form)).await?;
        Ok(())
    }

    pub async fn answer_callback(
        &self,
        callback_id: &str,
        text: &str,
    ) -> Result<Value, TelegramError> {
        self.call(
            "answerCallbackQuery",
            json!({"callback_query_id": callback_id, "text": text}),
        )
        .await
    }

    pub async fn set_webhook(
        &self,
        url: &str,
        secret: Option<&str>,
    ) -> Result<Value, TelegramError> {
        let mut body = json!({
            "url": url,
            "allowed_updates": ["message", "callback_query"],
            "drop_pending_updates": false,
        });
        if let Some(secret) = secret {
            body["secret_token"] = json!(secret);
        }
        self.call("setWebhook", body).await
    }
}

fn app_markup(settings: &TelegramSettings) -> Option<Value> {
    let url = settings.public_base_url.as_ref()?;
    Some(json!({
        "inline_keyboard": [[{"text": "Открыть приложение", "web_app": {"url": url}}]]
    }))
}

fn denied_text(user_id: i64) -> String {
    format!(
        "Доступ к приложению пока не выдан.\nВаш ID: {user_id}\nОтправьте его владельцу приложения, и он откроет доступ."
    )
}

fn command_name(text: &str) -> &str {
    let first = text.split_whitespace().next().unwrap_or_default();
    first.split('@').next().unwrap_or_default()
}

async fn load_user(
    db_path: &Path,
    user_id: i64,
) -> Result<Option<storage::TelegramUserRow>, String> {
    db_call(db_path, move |connection| {
        Ok(storage::telegram_user(connection, user_id)?)
    })
    .await
    .map_err(|error| error.to_string())
}

/// Handles one Telegram update (message commands and favorite callbacks).
pub async fn handle_update(
    settings: &TelegramSettings,
    db_path: &Path,
    update: &Value,
) -> Result<(), String> {
    let client = BotClient::new(&settings.bot_token)?;

    if let Some(callback) = update.get("callback_query") {
        let callback_id = callback
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let user_id = callback
            .get("from")
            .and_then(|from| from.get("id"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let data = callback
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(rest) = data.strip_prefix("fav:") else {
            return Ok(());
        };
        let parts: Vec<&str> = rest.split(':').collect();
        let parsed: Option<(i64, i64)> = if parts.len() == 2 {
            match (parts[0].parse::<i64>(), parts[1].parse::<i64>()) {
                (Ok(run), Ok(listing)) => Some((run, listing)),
                _ => None,
            }
        } else {
            None
        };
        let user = load_user(db_path, user_id).await?;
        let allowed = user
            .as_ref()
            .is_some_and(|user| user.access || settings.is_admin(user.user_id));
        if !allowed {
            client.answer_callback(&callback_id, "Нет доступа").await?;
            return Ok(());
        }
        let Some((run_id, listing_id)) = parsed else {
            client
                .answer_callback(&callback_id, "Не удалось сохранить")
                .await?;
            return Ok(());
        };
        let _ = run_id;
        let saved = db_call(db_path, move |connection| {
            Ok(storage::set_favorite(
                connection,
                listing_id,
                true,
                Some(user_id),
            )?)
        })
        .await
        .map_err(|error| error.to_string())?;
        let text = if saved.is_empty() {
            "Объявление не найдено"
        } else {
            "Добавлено в избранное"
        };
        client.answer_callback(&callback_id, text).await?;
        return Ok(());
    }

    let Some(message) = update.get("message") else {
        return Ok(());
    };
    let chat_id = message
        .get("chat")
        .and_then(|chat| chat.get("id"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let chat_type = message
        .get("chat")
        .and_then(|chat| chat.get("type"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let from = message.get("from").cloned().unwrap_or(Value::Null);
    let user_id = from.get("id").and_then(Value::as_i64).unwrap_or(0);
    if user_id == 0 || chat_id == 0 || chat_type != "private" {
        return Ok(());
    }
    let username = from
        .get("username")
        .and_then(Value::as_str)
        .map(str::to_string);
    let first_name = from
        .get("first_name")
        .and_then(Value::as_str)
        .map(str::to_string);
    let force_admin = settings.is_admin(user_id);
    let db_path_buf = db_path.to_path_buf();
    db_call(db_path, move |connection| {
        storage::upsert_telegram_user(
            connection,
            user_id,
            chat_id,
            username.as_deref(),
            first_name.as_deref(),
            force_admin,
        )?;
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?;
    let user = load_user(&db_path_buf, user_id).await?;
    let access = user
        .as_ref()
        .is_some_and(|user| user.access || settings.is_admin(user.user_id));

    let text = message
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match command_name(text) {
        "/start" => {
            if access {
                client
                    .send_message(
                        chat_id,
                        "OLX Hunter. Нажмите кнопку ниже, чтобы открыть приложение.",
                        app_markup(settings),
                    )
                    .await?;
            } else {
                client
                    .send_message(chat_id, &denied_text(user_id), None)
                    .await?;
            }
        }
        "/id" => {
            client
                .send_message(
                    chat_id,
                    &format!("Ваш Telegram ID: {user_id}\nChat ID: {chat_id}"),
                    None,
                )
                .await?;
        }
        "/app" => {
            if access {
                client
                    .send_message(
                        chat_id,
                        "Открываю подборку объявлений.",
                        app_markup(settings),
                    )
                    .await?;
            } else {
                client
                    .send_message(chat_id, &denied_text(user_id), None)
                    .await?;
            }
        }
        "/help" => {
            let help = if access {
                "Команды:\n/app - открыть приложение\n/id - показать ваш Telegram ID\n/help - эта справка"
            } else {
                "Доступ выдаёт владелец приложения по вашему ID из команды /id."
            };
            client
                .send_message(chat_id, help, app_markup(settings))
                .await?;
        }
        _ => {
            if access {
                client
                    .send_message(chat_id, "Используйте /app, чтобы открыть приложение.", None)
                    .await?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed_init_data(bot_token: &str, user_id: i64, auth_date: i64) -> String {
        let user = json!({"id": user_id, "first_name": "Test", "username": "tester"});
        let query_id = "query-1";
        let mut pairs = [
            ("auth_date".to_string(), auth_date.to_string()),
            ("query_id".to_string(), query_id.to_string()),
            ("user".to_string(), user.to_string()),
        ];
        pairs.sort();
        let data_check = pairs
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join("\n");
        let secret = hmac_sha256(b"WebAppData", bot_token.as_bytes());
        let hash = hex_lower(&hmac_sha256(&secret, data_check.as_bytes()));
        let mut encoded: Vec<String> = pairs
            .iter()
            .map(|(key, value)| {
                format!(
                    "{}={}",
                    url::form_urlencoded::byte_serialize(key.as_bytes()).collect::<String>(),
                    url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
                )
            })
            .collect();
        encoded.push(format!("hash={hash}"));
        encoded.join("&")
    }

    #[test]
    fn unlimited_ids_are_parsed_and_matched() {
        let settings = TelegramSettings {
            bot_token: "123:test".into(),
            webhook_secret: None,
            session_secret: "secret".into(),
            public_base_url: None,
            admin_ids: vec![42],
            unlimited_ids: parse_telegram_ids(Some("42, 5392159686, мусор,".into())),
        };
        assert!(settings.is_unlimited(42));
        assert!(settings.is_unlimited(5392159686));
        assert!(!settings.is_unlimited(7));
        assert!(parse_telegram_ids(None).is_empty());
    }

    #[test]
    fn hmac_sha256_matches_rfc4231() {
        let mac = hmac_sha256(&[0x0b; 20], b"Hi There");
        assert_eq!(
            hex_lower(&mac),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn validates_signed_init_data_and_rejects_tampering() {
        let now = 1_700_000_000;
        let raw = signed_init_data("123:secret", 42, now);
        let user = validate_init_data(&raw, "123:secret", now).unwrap();
        assert_eq!(user.user_id, 42);
        assert_eq!(user.username.as_deref(), Some("tester"));
        let tampered = raw.replace("auth_date=1700000000", "auth_date=1700000001");
        assert!(validate_init_data(&tampered, "123:secret", now).is_err());
        let expired = signed_init_data("123:secret", 42, now - 3600);
        assert!(validate_init_data(&expired, "123:secret", now).is_err());
        assert!(validate_init_data(&raw, "999:other", now).is_err());
    }

    #[test]
    fn session_roundtrip_rejects_expiry_and_tampering() {
        let token = issue_session(42, 3, "session-secret", 1000);
        assert_eq!(
            verify_session(&token, "session-secret", 1500),
            Some((42, 3))
        );
        assert_eq!(verify_session(&token, "session-secret", 2000), None);
        assert_eq!(verify_session(&token, "other-secret", 1500), None);
        let tampered = token.replacen("42.", "43.", 1);
        assert_eq!(verify_session(&tampered, "session-secret", 1500), None);
    }

    #[test]
    fn command_names_strip_bot_suffix() {
        assert_eq!(command_name("/id@OlxHunterBot please"), "/id");
        assert_eq!(command_name("hello"), "hello");
    }
}
