//! Optional notifications about newly shortlisted listings.
//!
//! Two transports are supported through environment variables:
//! - Telegram: `TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID`
//! - Generic webhook: `OLX_HUNTER_WEBHOOK` receives a JSON POST
//!
//! Items are marked as notified only after a successful delivery.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use crate::config::Config;
use crate::market::MarketStats;
use crate::service::db_call;
use crate::storage;
use crate::telegram::BotClient;

/// One shortlisted listing ready for delivery.
#[derive(Debug, Clone, Serialize)]
pub struct NotifyItem {
    pub id: i64,
    pub title: String,
    pub price_kzt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_price_kzt: Option<i64>,
    pub score: u8,
    pub verdict: String,
    pub summary: String,
    pub url: String,
    pub image_url: Option<String>,
    pub city: Option<String>,
    pub pros: Vec<String>,
    pub risks: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub market: Option<MarketStats>,
    pub analysis_key: String,
    pub attributes: serde_json::Map<String, Value>,
}

/// Requests a large CDN variant so Telegram does not get a thumbnail.
fn large_photo_url(value: &str) -> String {
    match value.rfind(";s=") {
        Some(index) => {
            let rest = &value[index + 3..];
            let end = rest
                .find(|character: char| !character.is_ascii_digit() && character != 'x')
                .unwrap_or(rest.len());
            format!("{};s=1000x750{}", &value[..index], &rest[end..])
        }
        None => value.to_string(),
    }
}

fn valid_photo_url(value: &str) -> bool {
    let Ok(parsed) = url::Url::parse(value) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or_default();
    parsed.scheme() == "https"
        && (host == "olxcdn.com" || host.ends_with(".olxcdn.com"))
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.port().is_none_or(|port| port == 443)
}

fn listing_markup(run_id: i64, item: &NotifyItem) -> Value {
    let mut rows = Vec::new();
    if item.url.starts_with("https://") {
        rows.push(json!([{"text": "Открыть на OLX", "url": item.url}]));
    }
    rows.push(json!([{
        "text": "В избранное",
        "callback_data": format!("fav:{run_id}:{}", item.id)
    }]));
    json!({"inline_keyboard": rows})
}

/// Human-readable price drop line for notifications, when the card was
/// previously delivered at a higher price.
fn price_drop_line(item: &NotifyItem) -> Option<String> {
    let (Some(previous), Some(current)) = (item.previous_price_kzt, item.price_kzt) else {
        return None;
    };
    if previous <= current || previous <= 0 || current * 100 > previous * 95 {
        return None;
    }
    let percent = (((previous - current) * 100 + previous / 2) / previous).max(1);
    Some(format!(
        "Цена снизилась на {percent}%: было {previous} ₸, стало {current} ₸"
    ))
}

/// Notification threshold: first hit in the shortlist always notifies,
/// later versions only when the price dropped at least 5% below the last
/// delivered price.
fn should_notify_price(last_delivered: Option<Option<i64>>, price: Option<i64>) -> bool {
    match (last_delivered, price) {
        (None, _) => true,
        (Some(Some(previous)), Some(current)) => previous > 0 && current * 100 <= previous * 95,
        _ => false,
    }
}

/// Photo caption (Telegram allows 1024 characters).
pub fn photo_caption(item: &NotifyItem) -> String {
    let price = item
        .price_kzt
        .map(|price| format!("{price} ₸"))
        .unwrap_or_else(|| "цена не указана".into());
    let city = item.city.as_deref().unwrap_or("город не указан");
    let mut caption = String::new();
    if let Some(drop_line) = price_drop_line(item) {
        caption.push_str(&format!("📉 {drop_line}\n\n"));
    }
    caption.push_str(&format!(
        "🔥 Оценка {}/10 · {price}\n{} ({city})",
        item.score, item.title
    ));
    if !item.summary.trim().is_empty() {
        caption.push_str(&format!("\n\n{}", item.summary.trim()));
    }
    if !item.pros.is_empty() {
        caption.push_str(&format!("\n\nПочему: {}", item.pros.join("; ")));
    }
    if !item.risks.is_empty() {
        caption.push_str(&format!("\nРиски: {}", item.risks.join("; ")));
    }
    if let Some(market) = &item.market {
        let scope_note = market.scope_label();
        caption.push_str(&format!(
            "\n📊 Медиана {scope_note}: ~{} ₸ ({}–{}, выборка {}, сопоставимость {})",
            market.median,
            market.low,
            market.high,
            market.count,
            market.comparability_label()
        ));
        if let Some(price) = item.price_kzt
            && market.median > 0
            && price < market.median
        {
            let percent = (market.median - price) * 100 / market.median;
            caption.push_str(&format!("\nЦена ниже медианы на {percent}%."));
        }
    }
    if caption.chars().count() > 1020 {
        caption = format!("{}…", caption.chars().take(1019).collect::<String>());
    }
    caption
}

fn telegram_token() -> Option<String> {
    std::env::var("TELEGRAM_BOT_TOKEN")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn webhook_url() -> Option<String> {
    let url = std::env::var("OLX_HUNTER_WEBHOOK").ok()?.trim().to_string();
    if url.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(&url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    Some(url)
}

/// Builds the Telegram message body without HTML or Markdown.
pub fn telegram_text(run_id: i64, items: &[NotifyItem]) -> String {
    let mut text = format!(
        "OLX Hunter: новых объявлений в подборке - {} (запуск {run_id}).",
        items.len()
    );
    for item in items {
        text.push_str(&telegram_item_block(item));
    }
    text
}

fn telegram_item_block(item: &NotifyItem) -> String {
    let mut block = String::new();
    if let Some(drop_line) = price_drop_line(item) {
        block.push_str(&format!("\n📉 {drop_line}\n"));
    }
    block.push_str(&format!(
        "\n• {}/10 {} - {}",
        item.score,
        item.title,
        item.price_kzt
            .map(|price| format!("{price} ₸"))
            .unwrap_or_else(|| "цена не указана".into())
    ));
    if !item.url.is_empty() {
        block.push_str(&format!("\n  {}", item.url));
    }
    if let Some(market) = &item.market {
        block.push_str(&format!(
            "\n  Медиана по региону: ~{} ₸ (выборка {}, сопоставимость {})",
            market.median,
            market.count,
            market.comparability_label()
        ));
    }
    block
}

/// Telegram rejects messages longer than 4096 characters, so split greedy
/// batches below that limit; items are only marked after every chunk lands.
pub fn telegram_messages(run_id: i64, items: &[NotifyItem]) -> Vec<String> {
    const LIMIT: usize = 4000;
    let header = format!(
        "OLX Hunter: новых объявлений в подборке - {} (запуск {run_id}).",
        items.len()
    );
    let mut messages = Vec::new();
    let mut current = header.clone();
    let mut current_has_items = false;
    for item in items {
        let block = telegram_item_block(item);
        if current_has_items && current.chars().count() + block.chars().count() > LIMIT {
            messages.push(current);
            current = header.clone();
        }
        current.push_str(&block);
        current_has_items = true;
        if current.chars().count() > LIMIT {
            current = current.chars().take(LIMIT).collect();
        }
    }
    messages.push(current);
    messages
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.to_string())
}

fn message_id(result: &Value) -> i64 {
    result
        .get("message_id")
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

async fn send_one(
    client: &BotClient,
    chat_id: i64,
    run_id: i64,
    item: &NotifyItem,
) -> Result<i64, crate::telegram::TelegramError> {
    if let Some(photo_url) = item
        .image_url
        .as_deref()
        .filter(|url| valid_photo_url(url))
        .map(large_photo_url)
    {
        match client
            .send_photo(
                chat_id,
                &photo_url,
                &photo_caption(item),
                Some(listing_markup(run_id, item)),
            )
            .await
        {
            Ok(result) => return Ok(message_id(&result)),
            Err(error) => {
                // Flood control or a blocked chat will fail the text
                // fallback too; only photo-specific errors fall through.
                if error.blocked || error.retry_after.is_some() {
                    return Err(error);
                }
            }
        }
    }
    let result = client
        .send_message(
            chat_id,
            telegram_item_block(item).trim(),
            Some(listing_markup(run_id, item)),
        )
        .await?;
    Ok(message_id(&result))
}

async fn send_webhook(url: &str, run_id: i64, items: &[NotifyItem]) -> Result<(), String> {
    let response = http_client()?
        .post(url)
        .json(&json!({"run_id": run_id, "items": items}))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(format!("Webhook вернул HTTP {}", response.status()))
    }
}

/// Drains due JSON-webhook deliveries. Webhook state/retries live in
/// `webhook_outbox` and never share status with Telegram deliveries.
pub async fn deliver_webhook_outbox(db_path: &Path, worker_id: &str) -> Result<usize, String> {
    let Some(url) = webhook_url() else {
        return Ok(0);
    };
    let worker = worker_id.to_string();
    let prepared: Vec<(storage::WebhookRow, NotifyItem)> = {
        let db = db_path.to_path_buf();
        db_call(&db, move |connection| {
            let due = storage::claim_due_webhook_outbox(connection, &worker, 100)?;
            if due.is_empty() {
                return Ok(Vec::new());
            }
            let snapshots = storage::market_snapshots(connection)?;
            let index = crate::market::MarketIndex::from_snapshots(&snapshots);
            let mut run_configs: std::collections::HashMap<i64, Option<Config>> =
                std::collections::HashMap::new();
            let mut prepared = Vec::new();
            for row in due {
                let Some(mut item) = storage::notify_item(connection, row.run_id, row.listing_id)?
                else {
                    storage::block_webhook_row(
                        connection,
                        row.id,
                        "Объявление удалено или не в подборке",
                    )?;
                    continue;
                };
                if item.analysis_key != row.analysis_key {
                    storage::block_webhook_row(connection, row.id, "Версия объявления устарела")?;
                    continue;
                }
                let config = run_configs
                    .entry(row.run_id)
                    .or_insert_with(|| {
                        storage::find_run(connection, row.run_id)
                            .ok()
                            .flatten()
                            .and_then(|run| Config::from_profile_json(&run.profile).ok())
                    })
                    .clone();
                if let Some(config) = config {
                    item.market = index.stats_for(
                        &config.city,
                        &config.query,
                        &item.title,
                        &item.attributes,
                        &item.url,
                    );
                }
                prepared.push((row, item));
            }
            Ok(prepared)
        })
        .await
        .map_err(|error| error.to_string())?
    };
    let mut groups: std::collections::BTreeMap<i64, Vec<(storage::WebhookRow, NotifyItem)>> =
        std::collections::BTreeMap::new();
    for (row, item) in prepared {
        groups.entry(row.run_id).or_default().push((row, item));
    }
    let mut sent = 0usize;
    let mut first_error: Option<String> = None;
    for (run_id, group) in groups {
        let payload: Vec<NotifyItem> = group.iter().map(|(_, item)| item.clone()).collect();
        match send_webhook(&url, run_id, &payload).await {
            Ok(()) => {
                for (row, _) in group {
                    let id = row.id;
                    let _ = db_call(db_path, move |connection| {
                        storage::mark_webhook_sent(connection, id)?;
                        Ok(())
                    })
                    .await;
                    sent += 1;
                }
            }
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error.clone());
                }
                for (row, _) in group {
                    let id = row.id;
                    let text = error.clone();
                    let _ = db_call(db_path, move |connection| {
                        storage::record_webhook_failure(connection, id, &text, None)?;
                        Ok(())
                    })
                    .await;
                }
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(sent),
    }
}

struct PreparedDelivery {
    row: storage::OutboxRow,
    chat_id: i64,
    item: NotifyItem,
}

/// Drains due outbox rows: verifies the recipient's access right before
/// every send, confirms each delivery atomically and schedules temporary
/// failures with exponential backoff (honouring Telegram Retry-After).
pub async fn deliver_outbox(
    db_path: &Path,
    run_id_filter: Option<i64>,
    worker_id: &str,
) -> Result<usize, String> {
    let Some(token) = telegram_token() else {
        return Ok(0);
    };
    let client = BotClient::new(&token)?;
    let worker = worker_id.to_string();
    let prepared: Vec<PreparedDelivery> = {
        let db = db_path.to_path_buf();
        db_call(&db, move |connection| {
            let due = storage::claim_due_outbox(connection, &worker, run_id_filter, 100)?;
            if due.is_empty() {
                return Ok(Vec::new());
            }
            let snapshots = storage::market_snapshots(connection)?;
            let market_index = crate::market::MarketIndex::from_snapshots(&snapshots);
            let mut prepared = Vec::new();
            let mut blocked: std::collections::HashSet<i64> = std::collections::HashSet::new();
            let mut run_configs: std::collections::HashMap<i64, Option<Config>> =
                std::collections::HashMap::new();
            for row in due {
                if blocked.contains(&row.recipient_user_id) {
                    continue;
                }
                let chat_id = if row.recipient_user_id == 0 {
                    std::env::var("TELEGRAM_CHAT_ID")
                        .ok()
                        .and_then(|value| value.trim().parse::<i64>().ok())
                } else {
                    match storage::telegram_user(connection, row.recipient_user_id)? {
                        Some(user)
                            if user.access || crate::telegram::is_env_admin(user.user_id) =>
                        {
                            Some(user.chat_id)
                        }
                        _ => {
                            storage::block_outbox_recipient(
                                connection,
                                row.recipient_user_id,
                                "Доступ отозван или пользователь не найден",
                            )?;
                            blocked.insert(row.recipient_user_id);
                            continue;
                        }
                    }
                };
                let Some(chat_id) = chat_id else {
                    storage::block_outbox_recipient(
                        connection,
                        row.recipient_user_id,
                        "Чат Telegram не настроен",
                    )?;
                    blocked.insert(row.recipient_user_id);
                    continue;
                };
                let Some(mut item) = storage::notify_item(connection, row.run_id, row.listing_id)?
                else {
                    storage::block_outbox_row(
                        connection,
                        row.id,
                        "Объявление удалено или больше не в подборке",
                    )?;
                    continue;
                };
                if item.analysis_key != row.analysis_key {
                    storage::block_outbox_row(connection, row.id, "Версия объявления устарела")?;
                    continue;
                }
                let config = run_configs
                    .entry(row.run_id)
                    .or_insert_with(|| {
                        storage::find_run(connection, row.run_id)
                            .ok()
                            .flatten()
                            .and_then(|run| Config::from_profile_json(&run.profile).ok())
                    })
                    .clone();
                if let Some(config) = config {
                    item.market = market_index.stats_for(
                        &config.city,
                        &config.query,
                        &item.title,
                        &item.attributes,
                        &item.url,
                    );
                }
                if let Some(previous) = storage::last_delivered_price(
                    connection,
                    row.recipient_user_id,
                    row.listing_id,
                )?
                .flatten()
                    && let Some(current) = item.price_kzt
                    && previous > current
                    && current * 100 <= previous * 95
                {
                    item.previous_price_kzt = Some(previous);
                }
                prepared.push(PreparedDelivery { row, chat_id, item });
            }
            Ok(prepared)
        })
        .await
        .map_err(|error| error.to_string())?
    };
    let mut sent = 0usize;
    let mut first_error: Option<String> = None;
    for delivery in prepared {
        match send_one(
            &client,
            delivery.chat_id,
            delivery.row.run_id,
            &delivery.item,
        )
        .await
        {
            Ok(message_id) => {
                let row = delivery.row;
                let confirm = db_call(db_path, move |connection| {
                    storage::mark_outbox_sent(
                        connection,
                        row.id,
                        message_id,
                        row.run_id,
                        row.listing_id,
                    )?;
                    Ok(())
                })
                .await;
                if let Err(error) = confirm {
                    eprintln!("Не удалось подтвердить доставку: {error}");
                } else {
                    sent += 1;
                }
            }
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error.message.clone());
                }
                let outbox_id = delivery.row.id;
                let message = error.message;
                let blocked = error.blocked;
                let retry_after = error.retry_after;
                let _ = db_call(db_path, move |connection| {
                    storage::record_outbox_failure(
                        connection,
                        outbox_id,
                        &message,
                        blocked,
                        retry_after,
                    )?;
                    Ok(())
                })
                .await;
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(sent),
    }
}

/// Delivers pending shortlist items, if a transport is configured.
/// Telegram deliveries go through a durable per-recipient outbox, so a
/// retry never resends an already delivered card and a temporary outage
/// keeps the card queued for the background worker. In Telegram mode the
/// recipient is the run owner; locally the legacy TELEGRAM_CHAT_ID is used.
pub async fn notify_new_items(
    db_path: &Path,
    run_id: i64,
    owner_user_id: Option<i64>,
) -> Result<(), String> {
    let token = telegram_token();
    let webhook = webhook_url();
    let mut recipients: Vec<i64> = Vec::new();
    if token.is_some() {
        match owner_user_id {
            Some(user_id) => {
                let row = db_call(db_path, move |connection| {
                    Ok(storage::telegram_user(connection, user_id)?)
                })
                .await
                .map_err(|error| error.to_string())?;
                if row.is_some() {
                    recipients.push(user_id);
                }
            }
            None => {
                if std::env::var("TELEGRAM_CHAT_ID")
                    .unwrap_or_default()
                    .trim()
                    .parse::<i64>()
                    .is_ok()
                {
                    recipients.push(0);
                }
            }
        }
    }
    if recipients.is_empty() && webhook.is_none() {
        return Ok(());
    }
    let items = db_call(db_path, move |connection| {
        Ok(storage::unnotified_items(connection, run_id)?)
    })
    .await
    .map_err(|error| error.to_string())?;
    if items.is_empty() {
        return Ok(());
    }
    let mut first_error: Option<String> = None;
    if token.is_some() && !recipients.is_empty() {
        let entries: Vec<(i64, String, Option<i64>)> = items
            .iter()
            .map(|(id, item)| (*id, item.analysis_key.clone(), item.price_kzt))
            .collect();
        let enqueue_recipients = recipients.clone();
        let enqueued = db_call(db_path, move |connection| {
            let mut skipped: Vec<i64> = Vec::new();
            for recipient in &enqueue_recipients {
                for (listing_id, key, price) in &entries {
                    let last = storage::last_delivered_price(connection, *recipient, *listing_id)?;
                    if !should_notify_price(last, *price) {
                        skipped.push(*listing_id);
                        continue;
                    }
                    storage::enqueue_outbox(
                        connection,
                        *recipient,
                        key,
                        run_id,
                        *listing_id,
                        *price,
                    )?;
                }
            }
            if !skipped.is_empty() {
                storage::mark_notified(connection, run_id, &skipped)?;
            }
            Ok(())
        })
        .await;
        // Delivery is performed by the single background outbox worker;
        // scanning only enqueues durable rows.
        if let Err(error) = enqueued {
            first_error = Some(error.to_string());
        }
    }
    if webhook.is_some() {
        // Webhook delivery has its own durable queue/state, independent of
        // Telegram outbox statuses and retries.
        let entries: Vec<(i64, String)> = items
            .iter()
            .map(|(id, item)| (*id, item.analysis_key.clone()))
            .collect();
        let queued = db_call(db_path, move |connection| {
            for (listing_id, key) in &entries {
                storage::enqueue_webhook_outbox(connection, run_id, *listing_id, key)?;
            }
            Ok(())
        })
        .await;
        if let Err(error) = queued
            && first_error.is_none()
        {
            first_error = Some(error.to_string());
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn item(index: i64) -> NotifyItem {
        NotifyItem {
            id: index,
            title: format!("ThinkPad {index}"),
            price_kzt: Some(170_000),
            previous_price_kzt: None,
            score: 8,
            verdict: "inspect".into(),
            summary: "Проверить".into(),
            url: format!("https://www.olx.kz/d/obyavlenie/x-ID{index}.html"),
            image_url: None,
            city: Some("Алматы".into()),
            pros: vec!["SSD 512".into()],
            risks: vec![],
            market: None,
            analysis_key: format!("key-{index}"),
            attributes: serde_json::Map::new(),
        }
    }

    #[test]
    fn telegram_text_is_plain_and_complete() {
        let text = telegram_text(7, &[item(1), item(2)]);
        assert!(text.starts_with("OLX Hunter: новых объявлений в подборке - 2 (запуск 7)."));
        assert!(text.contains("8/10 ThinkPad 1 - 170000 ₸"));
        assert!(text.contains("https://www.olx.kz/d/obyavlenie/x-ID2.html"));
        assert!(!text.contains('<'));
    }

    #[test]
    fn notification_threshold_is_five_percent_below_last_delivered() {
        assert!(should_notify_price(None, Some(100_000)));
        assert!(should_notify_price(None, None));
        assert!(should_notify_price(Some(Some(100_000)), Some(95_000)));
        assert!(!should_notify_price(Some(Some(100_000)), Some(95_001)));
        assert!(!should_notify_price(Some(Some(100_000)), Some(100_000)));
        assert!(!should_notify_price(Some(Some(100_000)), Some(120_000)));
        assert!(!should_notify_price(Some(None), Some(100_000)));
    }

    #[test]
    fn price_drop_caption_and_text_include_percentage() {
        let mut dropped = item(1);
        dropped.price_kzt = Some(158_000);
        dropped.previous_price_kzt = Some(180_000);
        let caption = photo_caption(&dropped);
        assert!(caption.contains("Цена снизилась на 12%"), "{caption}");
        assert!(
            caption.contains("было 180000 ₸, стало 158000 ₸"),
            "{caption}"
        );
        let text = telegram_text(7, std::slice::from_ref(&dropped));
        assert!(text.contains("Цена снизилась на 12%"), "{text}");
        assert!(!photo_caption(&item(2)).contains("снизилась"));
        // Drops smaller than 5% are not advertised as a drop line.
        let mut tiny = item(1);
        tiny.price_kzt = Some(170_000);
        tiny.previous_price_kzt = Some(171_000);
        assert!(!photo_caption(&tiny).contains("снизилась"));
    }

    #[test]
    fn telegram_messages_stay_below_the_platform_limit() {
        let items: Vec<NotifyItem> = (0..30)
            .map(|index| NotifyItem {
                title: format!("{} {index}", "Заголовок ".repeat(30)),
                ..item(index)
            })
            .collect();
        let messages = telegram_messages(3, &items);
        assert!(messages.len() > 1);
        for message in &messages {
            assert!(message.chars().count() <= 4000);
        }
        let joined = messages.join("\n");
        for index in 0..30 {
            assert!(joined.contains(&format!(" {index} -")));
        }
    }

    #[test]
    fn market_stats_needs_ten_samples_and_caption_fits() {
        assert!(crate::market::market_stats(&[100; 9], "city").is_none());
        let prices: Vec<i64> = (2..=11).map(|value| value * 10_000).collect();
        let stats = crate::market::market_stats(&prices, "spec_city").unwrap();
        assert_eq!(stats.median, 65_000);
        assert_eq!(stats.count, 10);
        let mut rich = item(1);
        rich.market = Some(stats);
        let caption = photo_caption(&rich);
        assert!(caption.contains("Медиана"));
        let mut long = item(1);
        long.summary = "x".repeat(2000);
        assert!(photo_caption(&long).chars().count() <= 1024);
        assert!(valid_photo_url(
            "https://frankfurt.apollo.olxcdn.com:443/v1/files/x/image;s=400x300"
        ));
        assert!(!valid_photo_url("https://evil.example/x.jpg"));
        assert!(!valid_photo_url("http://frankfurt.apollo.olxcdn.com/x.jpg"));
        assert_eq!(
            large_photo_url("https://frankfurt.apollo.olxcdn.com/v1/files/x/image;s=400x300"),
            "https://frankfurt.apollo.olxcdn.com/v1/files/x/image;s=1000x750"
        );
        assert_eq!(
            large_photo_url("https://frankfurt.apollo.olxcdn.com/v1/files/x/image"),
            "https://frankfurt.apollo.olxcdn.com/v1/files/x/image"
        );
    }

    #[test]
    fn captions_contain_no_double_encoded_text() {
        let mut sample = item(1);
        sample.market = Some(MarketStats {
            median: 100_000,
            low: 90_000,
            high: 110_000,
            count: 12,
            scope: "spec".into(),
            comparability: "medium".into(),
        });
        sample.summary = "Проверить состояние".into();
        for (text, expected) in [
            (photo_caption(&sample), "Оценка"),
            (
                telegram_text(1, std::slice::from_ref(&sample)),
                "новых объявлений",
            ),
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
            for marker in ['\u{00d0}', '\u{00d1}', '\u{00f0}', '\u{00c2}'] {
                assert!(!text.contains(marker), "mojibake marker {marker:?}: {text}");
            }
        }
    }
    #[tokio::test]
    async fn marks_items_only_after_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        storage::initialize(&db_path).unwrap();
        let mut connection = storage::connect(&db_path).unwrap();
        let config = crate::config::Config::from_toml(
            "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n",
        )
        .unwrap();
        let run_id = storage::start_run(&mut connection, &config, None).unwrap();
        let listing = crate::listing::Listing {
            url: "https://www.olx.kz/d/obyavlenie/x-ID1.html".into(),
            title: "ThinkPad".into(),
            price_kzt: Some(100),
            ..Default::default()
        };
        let result =
            json!({"score": 8, "summary": "ok", "pros": [], "risks": [], "verdict": "inspect"})
                .to_string();
        storage::save_item(
            &mut connection,
            run_id,
            &listing,
            None,
            None,
            Some(&result),
            true,
        )
        .unwrap();
        assert_eq!(
            storage::unnotified_items(&connection, run_id)
                .unwrap()
                .len(),
            1
        );
        storage::mark_notified(&mut connection, run_id, &[1]).unwrap();
        assert!(
            storage::unnotified_items(&connection, run_id)
                .unwrap()
                .is_empty()
        );
    }
}
