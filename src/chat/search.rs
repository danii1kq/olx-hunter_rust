//! Read-only research. Hosts, paths and output links are all server-selected.
//! Only a normalized product identifier is sent to the search API.
use std::time::{Duration, Instant};

use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::Mutex;

use super::{Card, bounded, clean};

const BENCHMARKS: &str = "https://www.tomshardware.com/reviews/gpu-hierarchy,4388.html";
const WIKI: &str = "https://en.wikipedia.org/w/api.php";

#[derive(Debug, Serialize)]
pub struct Source {
    pub title: String,
    pub url: String,
    pub evidence: String,
}

static GPU: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(rtx|gtx|rx)\s*[- ]?(\d{3,4})\s*(xtx|gre|xt|ti\s*super|ti|super)?\b")
        .unwrap()
});

fn chip(text: &str) -> Option<String> {
    let m = GPU.captures(text)?;
    Some(
        format!(
            "{} {} {}",
            &m[1],
            &m[2],
            m.get(3).map_or("", |v| v.as_str())
        )
        .trim()
        .to_uppercase()
        .replace("TISUPER", "TI SUPER"),
    )
}

#[derive(Clone, Debug)]
struct Score {
    name: String,
    chip: String,
    fps: [f32; 3],
}

static TAGS: Lazy<Regex> = Lazy::new(|| Regex::new("<[^>]+>").unwrap());
static FPS: Lazy<Regex> = Lazy::new(|| Regex::new(r"%\s*\(([0-9.]+)\)").unwrap());

fn scores(html: &str) -> Vec<Score> {
    // Only the rasterization table. Reject a changed table layout instead of
    // assigning the wrong resolution or mixing in ray tracing benchmarks.
    let Some((_, section)) = html.split_once("Rasterization GPU Benchmarks Rankings") else {
        return vec![];
    };
    let Some((_, tail)) = section.split_once("<table") else {
        return vec![];
    };
    let Some((table, _)) = tail.split_once("</table>") else {
        return vec![];
    };
    let mut rows = table.split("</tr>");
    let header = rows.next().unwrap_or_default();
    let mut tail = header;
    for name in ["1080p Ultra", "1440p Ultra", "4K Ultra"] {
        let Some((_, after)) = tail.split_once(name) else {
            return vec![];
        };
        tail = after;
    }
    rows.filter_map(|row| {
        let label = TAGS.replace_all(row.split_once("</td>")?.0, "");
        let label = label.trim().replace("&nbsp;", " ");
        if label.len() > 60
            || !label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " -".contains(c))
        {
            return None;
        }
        let fps: Vec<f32> = FPS
            .captures_iter(row)
            .filter_map(|c| c[1].parse().ok())
            .filter(|n: &f32| n.is_finite() && *n > 0. && *n < 2000.)
            .collect();
        Some(Score {
            chip: chip(&label)?,
            name: label,
            fps: fps.try_into().ok()?,
        })
    })
    .collect()
}

type Cache = Mutex<Option<(Instant, Vec<Score>)>>;
static RESULTS: Lazy<Cache> = Lazy::new(|| Mutex::new(None));

async fn benchmark(client: &reqwest::Client, card: &Card, question: &str) -> Option<Source> {
    if !card.desktop_gpu {
        return None;
    }
    let model = chip(&card.topic)?;
    let mut cache = RESULTS.lock().await;
    if cache.as_ref().is_none_or(|(t, rows)| {
        t.elapsed().as_secs() >= if rows.is_empty() { 300 } else { 6 * 3600 }
    }) {
        let body = bounded(
            client.get(BENCHMARKS).timeout(Duration::from_secs(6)),
            5_000_000,
        )
        .await;
        *cache = Some((
            Instant::now(),
            body.map_or_else(Vec::new, |html| scores(&html)),
        ));
    }
    comparison(&cache.as_ref()?.1, &model, card.vram, question)
}

fn comparison(rows: &[Score], model: &str, vram: Option<u32>, question: &str) -> Option<Source> {
    let resolution =
        if question.contains("1440") || question.contains("2к") || question.contains("2k") {
            1
        } else if question.contains("4k") || question.contains("4к") || question.contains("2160") {
            2
        } else {
            0
        };
    let mut matches = rows.iter().filter(|r| {
        r.chip == model
            && match r
                .name
                .to_lowercase()
                .split_whitespace()
                .find(|s| s.ends_with("gb"))
            {
                Some(gb) => gb.trim_end_matches("gb").parse::<u32>().ok() == vram,
                None => true,
            }
    });
    let target = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let other = GPU
        .find_iter(question)
        .filter_map(|m| chip(m.as_str()))
        .find(|c| c != model);
    let delta = |r: &Score| (r.fps[resolution] - target.fps[resolution]).abs();
    let alt = rows
        .iter()
        .filter(|r| {
            other.as_ref().map_or_else(
                || r.chip.starts_with("RX") != model.starts_with("RX"),
                |c| r.chip == *c,
            )
        })
        .min_by(|a, b| delta(a).total_cmp(&delta(b)));
    let mut evidence = format!(
        "Растеризация, {} Ultra, средний FPS в тесте. {}: {:.1}.",
        ["1080p", "1440p", "4K"][resolution],
        target.name,
        target.fps[resolution]
    );
    if let Some(alt) = alt {
        evidence.push_str(&format!(
            " {} {}: {:.1} FPS ({:+.0}% относительно первой).",
            if other.is_some() {
                "Для сравнения"
            } else {
                "Ближайшая из карт другого производителя в таблице"
            },
            alt.name,
            alt.fps[resolution],
            100. * (alt.fps[resolution] / target.fps[resolution] - 1.)
        ));
    }
    Some(Source {
        title: "Tom’s Hardware · тесты видеокарт".into(),
        url: BENCHMARKS.into(),
        evidence,
    })
}

async fn wiki(client: &reqwest::Client, topic: &str) -> Option<Source> {
    let query = chip(topic).unwrap_or_else(|| {
        topic
            .split_whitespace()
            .filter(|w| w.len() <= 30 && w.chars().all(|c| c.is_alphanumeric() || "-+".contains(c)))
            .take(6)
            .collect::<Vec<_>>()
            .join(" ")
    });
    if query.len() < 3 {
        return None;
    }
    let body = bounded(
        client.get(WIKI).timeout(Duration::from_secs(5)).query(&[
            ("action", "query"),
            ("list", "search"),
            ("srsearch", query.as_str()),
            ("format", "json"),
            ("srlimit", "4"),
            ("srprop", "snippet"),
        ]),
        100_000,
    )
    .await?;
    let data: Value = serde_json::from_str(&body).ok()?;
    let tokens: Vec<_> = query.split_whitespace().filter(|s| s.len() >= 3).collect();
    for item in data["query"]["search"].as_array()? {
        let id = item["pageid"].as_u64()?;
        let title = clean(item["title"].as_str()?, 90);
        let snippet = clean(&TAGS.replace_all(item["snippet"].as_str()?, ""), 400);
        let text = format!("{title} {snippet}").to_lowercase();
        if !tokens.iter().any(|w| text.contains(&w.to_lowercase())) || snippet.is_empty() {
            continue;
        }
        return Some(Source {
            title: format!("Wikipedia · {title}"),
            url: format!("https://en.wikipedia.org/?curid={id}"),
            evidence: snippet,
        });
    }
    None
}

pub async fn find(client: &reqwest::Client, card: &Card, question: &str) -> Vec<Source> {
    if card.topic.is_empty() {
        return Vec::new();
    }
    let question = question.to_lowercase();
    let (gpu, article) = tokio::join!(
        benchmark(client, card, &question),
        wiki(client, &card.topic)
    );
    gpu.into_iter().chain(article).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_same_resolution_and_revision_only() {
        let html = "Rasterization GPU Benchmarks Rankings<table><tr><th>1080p Ultra</th><th>1440p Ultra</th><th>4K Ultra</th></tr>
        <tr><td><a>Radeon RX 6700 XT</a></td><td>90% (90.0)</td><td>75% (60.0)</td><td>40% (35)</td></tr>
        <tr><td>GeForce RTX 4060 Ti 8GB</td><td>91% (91.0)</td><td>50% (48.0)</td><td>20% (18)</td></tr>
        <tr><td>GeForce RTX 3070</td><td>84% (84)</td><td>70% (61)</td><td>30% (25)</td></tr></table>";
        let scores = scores(html);
        assert_eq!(scores.len(), 3);
        let source = comparison(&scores, "RX 6700 XT", Some(12), "а в 1440p?").unwrap();
        assert!(source.evidence.contains("3070") && source.evidence.contains("61.0"));
        assert!(comparison(&scores, "RTX 4060 TI", Some(16), "").is_none());
        assert_eq!(chip("Radeon RX6700XT").as_deref(), Some("RX 6700 XT"));
    }
}
