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
use crate::service::db_call;
use crate::storage;
use crate::telegram::BotClient;

/// One shortlisted listing ready for delivery.
#[derive(Debug, Clone, Serialize)]
pub struct NotifyItem {
    pub id: i64,
    pub title: String,
    pub price_kzt: Option<i64>,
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

/// Local price statistics over comparable listings; never model-invented.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MarketStats {
    pub median: i64,
    pub low: i64,
    pub high: i64,
    pub count: usize,
    /// `"spec"` when attributes matched, otherwise the wider `"city"` sample.
    pub scope: String,
}

/// Median and interquartile range over IQR-filtered prices; `None` below
/// ten comparable samples after outlier removal.
pub fn market_stats(prices: &[i64], scope: &str) -> Option<MarketStats> {
    if prices.len() < 10 {
        return None;
    }
    let mut sorted = prices.to_vec();
    sorted.sort_unstable();
    let percentile = |sorted: &[i64], p: f64| -> i64 {
        let index = ((sorted.len() - 1) as f64 * p).round() as usize;
        sorted[index.min(sorted.len() - 1)]
    };
    let q1 = percentile(&sorted, 0.25);
    let q3 = percentile(&sorted, 0.75);
    let iqr = q3 - q1;
    let filtered: Vec<i64> = sorted
        .iter()
        .copied()
        .filter(|price| *price >= q1 - 2 * iqr && *price <= q3 + 2 * iqr)
        .collect();
    if filtered.len() < 10 {
        return None;
    }
    let median = if filtered.len() % 2 == 1 {
        filtered[filtered.len() / 2]
    } else {
        (filtered[filtered.len() / 2 - 1] + filtered[filtered.len() / 2]) / 2
    };
    Some(MarketStats {
        median,
        low: percentile(&filtered, 0.25),
        high: percentile(&filtered, 0.75),
        count: filtered.len(),
        scope: scope.to_string(),
    })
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

/// Photo caption (Telegram allows 1024 characters).
pub fn photo_caption(item: &NotifyItem) -> String {
    let price = item
        .price_kzt
        .map(|price| format!("{price} ₸"))
        .unwrap_or_else(|| "цена не указана".into());
    let city = item.city.as_deref().unwrap_or("город не указан");
    let mut caption = format!(
        "🔥 Оценка {}/10 · {price}\n{} ({city})",
        item.score, item.title
    );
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
        let scope_note = if market.scope == "spec" {
            "похожих с теми же характеристиками"
        } else {
            "по запросу в регионе"
        };
        caption.push_str(&format!(
            "\n📊 Медиана {scope_note}: ~{} ₸ ({}–{}, выборка {})",
            market.median, market.low, market.high, market.count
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
    let mut block = format!(
        "\n• {}/10 {} - {}",
        item.score,
        item.title,
        item.price_kzt
            .map(|price| format!("{price} ₸"))
            .unwrap_or_else(|| "цена не указана".into())
    );
    if !item.url.is_empty() {
        block.push_str(&format!("\n  {}", item.url));
    }
    if let Some(market) = &item.market {
        block.push_str(&format!(
            "\n  Медиана по региону: ~{} ₸ (выборка {})",
            market.median, market.count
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

async fn send_one(
    client: &BotClient,
    chat_id: i64,
    run_id: i64,
    item: &NotifyItem,
) -> Result<i64, String> {
    if let Some(photo_url) = item
        .image_url
        .as_deref()
        .filter(|url| valid_photo_url(url))
        .map(large_photo_url)
        && let Ok(result) = client
            .send_photo(
                chat_id,
                &photo_url,
                &photo_caption(item),
                Some(listing_markup(run_id, item)),
            )
            .await
    {
        return Ok(result
            .get("message_id")
            .and_then(Value::as_i64)
            .unwrap_or(0));
    }
    let result = client
        .send_message(
            chat_id,
            telegram_item_block(item).trim(),
            Some(listing_markup(run_id, item)),
        )
        .await?;
    Ok(result
        .get("message_id")
        .and_then(Value::as_i64)
        .unwrap_or(0))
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

/// Delivers pending shortlist items, if a transport is configured.
/// Delivers pending shortlist items through a per-recipient outbox, so a
/// retry never resends an already delivered card. In Telegram mode the
/// recipient is the run owner; locally the legacy TELEGRAM_CHAT_ID is used.
pub async fn notify_new_items(
    db_path: &Path,
    run_id: i64,
    owner_user_id: Option<i64>,
) -> Result<(), String> {
    let token = telegram_token();
    let webhook = webhook_url();
    let mut recipients: Vec<(i64, i64)> = Vec::new();
    if token.is_some() {
        match owner_user_id {
            Some(user_id) => {
                let row = db_call(db_path, move |connection| {
                    Ok(storage::telegram_user(connection, user_id)?)
                })
                .await
                .map_err(|error| error.to_string())?;
                if let Some(row) = row {
                    recipients.push((user_id, row.chat_id));
                }
            }
            None => {
                if let Ok(chat_id) = std::env::var("TELEGRAM_CHAT_ID")
                    .unwrap_or_default()
                    .trim()
                    .parse::<i64>()
                {
                    recipients.push((0, chat_id));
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
    let mut payload: Vec<NotifyItem> = items.iter().map(|(_, item)| item.clone()).collect();
    // Regional median comes from local comparable listings, never from the model.
    let markets: Vec<Option<MarketStats>> = {
        let targets = payload.clone();
        let market_db = db_path.to_path_buf();
        db_call(&market_db, move |connection| {
            let Some(run) = storage::find_run(connection, run_id)? else {
                return Ok(Vec::new());
            };
            let Ok(config) = Config::from_profile_json(&run.profile) else {
                return Ok(Vec::new());
            };
            let mut stats = Vec::new();
            for item in &targets {
                let (prices, scope) = storage::market_sample(
                    connection,
                    &config.city,
                    &config.query,
                    &item.attributes,
                )?;
                stats.push(market_stats(&prices, scope));
            }
            Ok(stats)
        })
        .await
        .unwrap_or_default()
    };
    for (item, market) in payload.iter_mut().zip(markets) {
        item.market = market;
    }

    let mut first_error: Option<String> = None;
    if let Some(token) = &token {
        let client = BotClient::new(token)?;
        for (recipient_key, chat_id) in &recipients {
            let enqueue_items = payload.clone();
            let key = *recipient_key;
            let already_sent: Vec<i64> = db_call(db_path, move |connection| {
                let mut sent = Vec::new();
                for item in &enqueue_items {
                    if !storage::enqueue_outbox(
                        connection,
                        key,
                        &item.analysis_key,
                        run_id,
                        item.id,
                    )? {
                        sent.push(item.id);
                    }
                }
                Ok(sent)
            })
            .await
            .map_err(|error| error.to_string())?;
            if !already_sent.is_empty() {
                db_call(db_path, move |connection| {
                    storage::mark_notified(connection, run_id, &already_sent)?;
                    Ok(())
                })
                .await
                .map_err(|error| error.to_string())?;
            }
            let pending_db = db_path.to_path_buf();
            let pending = db_call(&pending_db, move |connection| {
                Ok(storage::pending_outbox(connection, key, run_id)?)
            })
            .await
            .map_err(|error| error.to_string())?;
            for row in pending {
                let Some(item) = payload
                    .iter()
                    .find(|item| item.id == row.listing_id)
                    .cloned()
                else {
                    continue;
                };
                match send_one(&client, *chat_id, run_id, &item).await {
                    Ok(message_id) => {
                        let outbox_id = row.id;
                        let listing_id = row.listing_id;
                        db_call(db_path, move |connection| {
                            storage::mark_outbox_sent(connection, outbox_id, message_id)?;
                            storage::mark_notified(connection, run_id, &[listing_id])?;
                            Ok(())
                        })
                        .await
                        .map_err(|error| error.to_string())?;
                    }
                    Err(error) => {
                        let blocked = error.contains("bot was blocked")
                            || error.contains("user is deactivated")
                            || error.contains("chat not found");
                        let outbox_id = row.id;
                        let error_text = error.clone();
                        let _ = db_call(db_path, move |connection| {
                            storage::record_outbox_failure(
                                connection,
                                outbox_id,
                                &error_text,
                                blocked,
                            )?;
                            Ok(())
                        })
                        .await;
                        if !blocked && first_error.is_none() {
                            first_error = Some(error);
                        }
                    }
                }
            }
        }
    }
    if let Some(url) = &webhook
        && let Err(error) = send_webhook(url, run_id, &payload).await
        && first_error.is_none()
    {
        first_error = Some(error);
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
        assert!(market_stats(&[100; 9], "city").is_none());
        let prices: Vec<i64> = (1..=10).map(|value| value * 10_000).collect();
        let stats = market_stats(&prices, "spec").unwrap();
        assert_eq!(stats.median, 55_000);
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
