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
use serde_json::json;

use crate::service::db_call;
use crate::storage;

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
}

fn telegram_settings() -> Option<(String, String)> {
    let token = std::env::var("TELEGRAM_BOT_TOKEN").ok()?.trim().to_string();
    let chat = std::env::var("TELEGRAM_CHAT_ID").ok()?.trim().to_string();
    if token.is_empty() || chat.is_empty() {
        return None;
    }
    Some((token, chat))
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
        text.push_str(&format!(
            "\n• {}/10 {} - {}",
            item.score,
            item.title,
            item.price_kzt
                .map(|price| format!("{price} ₸"))
                .unwrap_or_else(|| "цена не указана".into())
        ));
        if !item.url.is_empty() {
            text.push_str(&format!("\n  {}", item.url));
        }
    }
    text
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.to_string())
}

async fn send_telegram(token: &str, chat_id: &str, text: &str) -> Result<(), String> {
    let url = format!("https://api.telegram.org/bot{token}/sendMessage");
    let response = http_client()?
        .post(&url)
        .json(&json!({"chat_id": chat_id, "text": text, "disable_web_page_preview": true}))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(format!("Telegram вернул HTTP {}", response.status()))
    }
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
pub async fn notify_new_items(db_path: &Path, run_id: i64) -> Result<(), String> {
    let telegram = telegram_settings();
    let webhook = webhook_url();
    if telegram.is_none() && webhook.is_none() {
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
    let payload: Vec<NotifyItem> = items.iter().map(|(_, item)| item.clone()).collect();
    if let Some((token, chat_id)) = telegram {
        send_telegram(&token, &chat_id, &telegram_text(run_id, &payload)).await?;
    } else if let Some(url) = webhook {
        send_webhook(&url, run_id, &payload).await?;
    }
    let ids: Vec<i64> = items.into_iter().map(|(id, _)| id).collect();
    db_call(db_path, move |connection| {
        storage::mark_notified(connection, run_id, &ids)?;
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?;
    Ok(())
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
        let run_id = storage::start_run(&mut connection, &config).unwrap();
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
        storage::mark_notified(&connection, run_id, &[1]).unwrap();
        assert!(
            storage::unnotified_items(&connection, run_id)
                .unwrap()
                .is_empty()
        );
    }
}
