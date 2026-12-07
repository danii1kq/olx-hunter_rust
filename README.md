# OLX Hunter (Rust)

[Русская версия](README-ru.md) · [Original Python project](https://github.com/danii1kq/olx-hunter)

A fast OLX.kz listing collector and analyzer. This is a Rust port of the original Python application: the same search profile, local SQLite history, LLM scoring and local web interface, but collection goes through the public OLX JSON API with no browser.

## Why the Rust version is faster

- Listings are collected from the public OLX JSON API (`/api/v1/offers/`) instead of Playwright. Each card already carries price, city, date, description, parameters and photos, so detail pages are never opened.
- The async HTTP client (Tokio + reqwest) keeps several requests in flight and pages through the search feed concurrently.
- LLM analysis runs on a worker pool while SQLite writes go through short transactions on a blocking pool.
- Validation and filtering run on typed structs, with no interpreter in between.

## Build and run

```powershell
cargo build --release
.\target\release\olx-hunter.exe serve
```

The interface opens at `http://127.0.0.1:8765`. Before the first run, set up a search profile in `config.local.toml` (template: `config.example.toml`) and the model key in `.env`:

```text
LLM_API_KEY=...
```

The compiled frontend lives in `frontend/dist`. If you change the interface sources, rebuild it with `npm ci && npm run build` inside `frontend`.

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

Without `--ai` the run performs local filtering and reuses cached scores. By default the model receives at most 20 requests per start or manual resume and 50 per UTC day. Price, text and criteria are part of the cache key. Every run's results and queue are stored separately. `watch` keeps checking the feed and appends to the same run until stopped.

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
max_per_run = 20
max_per_day = 50
workers = 6
```

## Documentation

- [Specification](docs/SPEC.md)
- [Architecture](docs/ARCHITECTURE.md)
- [LLM contract](docs/AI_PROMPTING.md)
- [Roadmap](docs/ROADMAP.md)

OLX may change its markup or throttle automated access. Respect the site's terms and `robots.txt`.
