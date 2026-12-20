# OLX Hunter (Rust)

[Русская версия](README-ru.md) · [Original Python project](https://github.com/danii1kq/olx-hunter)

A fast OLX.kz listing collector and analyzer. This is a Rust port of the original Python application: the same search profile, local SQLite history, LLM scoring and local web interface, but collection goes through the public OLX JSON API with no browser.

## Why the Rust version is faster

- Listings are collected from the public OLX JSON API (`/api/v1/offers/`) instead of Playwright. Each card already carries price, city, date, description, parameters and photos, so detail pages are never opened.
- The async HTTP client (Tokio + reqwest) keeps several requests in flight and pages through the search feed concurrently.
- LLM analysis runs on a worker pool while SQLite writes go through short transactions on a blocking pool.
- Validation and filtering run on typed structs, with no interpreter in between.

## Performance

Local card processing: 20,000 synthetic listings through validation, local filters, contact redaction, model payload building and the SHA-256 cache key. Network time is excluded. Median of three runs on the same Windows machine:

| Runtime | Time | Cards per second |
| --- | --- | --- |
| Python 3.12 (original, pydantic v2) | 1.84 s | ~10,900 |
| Rust (release build) | 0.20 s | ~101,000 |

The Rust pipeline is about **9x faster** on this workload. Collection is faster for a different reason: the JSON API returns complete cards, so one run can cover up to 2,000 listings (`max_pages = 50` x 40 per page) without opening a browser.

Reproduce with `cargo run --release --example bench`; the Python counterpart is `bench/bench_python.py`, run inside the original project's virtualenv.

## Build and run

```powershell
cargo build --release
.\target\release\olx-hunter.exe serve
```

The interface opens at `http://127.0.0.1:8765`. Before the first run, set up a search profile in `config.local.toml` (template: `config.example.toml`) and the model key in `.env`:

```text
LLM_API_KEY=...
```

The compiled frontend lives in `frontend/dist`. If you change the interface sources, rebuild it with `npm ci && npm run build` inside `frontend`. After building, run `npx playwright install chromium webkit` once and `npm test` to check both themes, navigation, filters, and watch controls against a simulated Telegram client and API. The browser tests use a local preview on port 4187.

## Command line

```powershell
olx-hunter scan --ai
olx-hunter scan --ai --limit 3
olx-hunter scan --input data/import/listings.json --ai
olx-hunter watch --ai
olx-hunter watch --ai --interval 300
olx-hunter resume --run-id 1
olx-hunter history
olx-hunter history --run-id 1
olx-hunter export --run-id 1 --output data/reports/run-1.csv
cargo test
```

Without `--ai` the run performs local filtering and reuses cached scores. By default the model receives at most 20 requests per start or manual resume and 50 per UTC day. Price, text and criteria are part of the cache key. Every run's results and queue are stored separately. `watch` keeps checking the feed, appends to the same run until stopped and persists its schedule, status and provider cooldown in SQLite so it resumes after a restart. Required-keyword, condition, accessory and damaged-listing filters run locally before any model call; cards rejected inside the collector are counted in `skipped_reasons`.

To import instead of searching, save a JSON array with `url`, `title`, `price_kzt`, `city`, `published_at`, `description` and `attributes` to `data/import/listings.json`. An example lives in `tests/fixtures/listing.json`. Dates must include a timezone.

## Configuration

`config.local.toml`:

```toml
query = "ThinkPad T14"
city = "Алматы"
max_price_kzt = 200000
max_age_hours = 72
min_score = 8
desired = ["16 ГБ оперативной памяти"]
red_flags = ["дефекты", "после ремонта"]
request_delay_seconds = 0.2
max_pages = 50
max_navigations = 500
watch_interval_seconds = 120

[ai]
model = "hy4-flash"
# Optional fallback_model must name a different model. Omit it to disable fallback.
max_per_run = 20
max_per_day = 50
workers = 6
```

## Telegram Mini App

Set `OLX_HUNTER_MODE=telegram` together with `TELEGRAM_BOT_TOKEN`, `TELEGRAM_WEBHOOK_SECRET`, `TELEGRAM_SESSION_SECRET` and an HTTPS `PUBLIC_BASE_URL`. The web UI then runs as a Mini App:

- `initData` is validated with HMAC-SHA256, `auth_date` is time-limited and `query_id` is single-use; sessions last 15 minutes.
- Only users granted access can open the app. The owner manages access with `olx-hunter access grant <id>`, `access revoke <id>`, `access list` and `access pending`.
- Each user has a private workspace: own profile in the database, own runs, own favorites, own watch job; price history and previous-price comparisons are scoped to the owner.
- The catalog supports filters for condition, price drop, new listings (48 hours) and minimum score, plus a persisted market comparison, price history chart and detail comparison.
- Admin stats show outbox/webhook state, attempts by outcome/model/fallback, average model latency, pending queue and active watches.
- `/start`, `/id`, `/help` and `/app` work in the bot's private chat.

## Notifications

Shortlisted listings are delivered to the run owner's Telegram chat (or `TELEGRAM_CHAT_ID` for local CLI runs) as photo cards with price, summary, why it matched, risks and the regional median. A JSON webhook can be enabled with `OLX_HUNTER_WEBHOOK`.

Telegram deliveries use a durable `telegram_outbox` keyed by user and analysis version (`url`, content hash, price, result), so retries never resend an already delivered card and stale versions are blocked. A single background worker claims rows atomically with a lease, retries with backoff and rechecks access before sending. JSON-webhook delivery has its own `webhook_outbox` and statuses, independent of Telegram. Items are marked delivered only after a successful response.

## Documentation

- [Specification](docs/SPEC.md)
- [Architecture](docs/ARCHITECTURE.md)
- [LLM contract](docs/AI_PROMPTING.md)
- [Roadmap](docs/ROADMAP.md)

OLX may change its markup or throttle automated access. Respect the site's terms and `robots.txt`.
