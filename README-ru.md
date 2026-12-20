# OLX Hunter (Rust)

[English version](README.md) · [Оригинальный проект на Python](https://github.com/danii1kq/olx-hunter)

Быстрый сборщик и анализатор объявлений OLX.kz. Rust-порт оригинального Python-приложения: тот же профиль поиска, локальная история SQLite, оценка карточек через LLM и локальный веб-интерфейс, но сбор идёт через публичный JSON API OLX, без браузера.

## Почему Rust-версия быстрее

- Сбор объявлений идёт через публичный JSON API OLX (`/api/v1/offers/`), а не через Playwright. Карточка приходит сразу с ценой, городом, датой, описанием, характеристиками и фото, поэтому детальные страницы не открываются.
- Асинхронный HTTP-клиент (Tokio + reqwest) держит несколько запросов одновременно и тянет страницы выдачи параллельно.
- Анализ LLM выполняется пулом воркеров, а запись в SQLite идёт короткими транзакциями в отдельном блокирующем пуле.
- Валидация и фильтры работают на типизированных структурах, без интерпретатора.

## Скорость

Локальная обработка карточек: 20 000 синтетических объявлений через валидацию, локальные фильтры, очистку контактов, сборку payload для модели и SHA-256 ключ кэша. Сетевое время не входит. Медиана трёх прогонов на одной машине с Windows:

| Среда | Время | Карточек в секунду |
| --- | --- | --- |
| Python 3.12 (оригинал, pydantic v2) | 1,84 с | ~10 900 |
| Rust (release-сборка) | 0,20 с | ~101 000 |

Rust-конвейер примерно в **9 раз** быстрее на этой нагрузке. Сбор быстрее по другой причине: JSON API отдаёт уже полные карточки, поэтому один запуск покрывает до 2000 объявлений (`max_pages = 50` x 40 на страницу) без открытия браузера.

Воспроизвести: `cargo run --release --example bench`; Python-версия лежит в `bench/bench_python.py` и запускается из виртуального окружения оригинального проекта.

## Сборка и запуск

```powershell
cargo build --release
.\target\release\olx-hunter.exe serve
```

Интерфейс открывается по адресу `http://127.0.0.1:8765`. Перед первым запуском задайте профиль поиска в `config.local.toml` (шаблон - `config.example.toml`) и ключ модели в `.env`:

```text
LLM_API_KEY=...
```

Собранный фронтенд лежит в `frontend/dist`. Если меняли исходники интерфейса, пересоберите его командой `npm ci && npm run build` в папке `frontend`.

## Командная строка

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

Без `--ai` выполняется локальный отбор и используются найденные в кэше оценки. По умолчанию модель получает до 20 запросов за один старт или ручное продолжение и до 50 в сутки UTC. Цена, текст и критерии входят в ключ кэша. Итоги и очередь каждого запуска сохраняются отдельно. `watch` продолжает проверять выдачу и пополнять тот же запуск, пока его не остановят.

Для импорта вместо поиска сохраните в `data/import/listings.json` массив JSON с полями `url`, `title`, `price_kzt`, `city`, `published_at`, `description` и `attributes`. Пример находится в `tests/fixtures/listing.json`. Дата должна включать часовой пояс.

## Конфигурация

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
# Запасная модель выключена. Для её включения укажите другую модель в fallback_model.
max_per_run = 20
max_per_day = 50
workers = 6
```

## Telegram Mini App

Установите `OLX_HUNTER_MODE=telegram` вместе с `TELEGRAM_BOT_TOKEN`, `TELEGRAM_WEBHOOK_SECRET`, `TELEGRAM_SESSION_SECRET` и HTTPS-адресом `PUBLIC_BASE_URL`. Веб-интерфейс тогда работает как Mini App:

- `initData` проверяется по HMAC-SHA256, `auth_date` ограничен по времени, а `query_id` одноразовый; сессия живёт 15 минут.
- Открыть приложение могут только пользователи с выданным доступом. Владелец управляет им командами `olx-hunter access grant <id>`, `access revoke <id>`, `access list`, `access pending`.
- У каждого пользователя своё пространство: профиль в БД, запуски, избранное и watch-задача.
- В личном чате бота работают `/start`, `/id`, `/help`, `/app`.

## Уведомления

Объявления из подборки приходят в Telegram-чат владельца запуска (или в `TELEGRAM_CHAT_ID` для локальных CLI-запусков) фото-карточками: цена, краткое описание, почему подошло, риски и медиана по региону. JSON-webhook включается переменной `OLX_HUNTER_WEBHOOK`.

Отправка идёт через outbox с ключом «пользователь + анализ», поэтому повтор не отправляет уже доставленную карточку. Отметка о доставке ставится только после успешного ответа.

## Документация

- [Спецификация](docs/SPEC.md)
- [Архитектура](docs/ARCHITECTURE.md)
- [Контракт LLM](docs/AI_PROMPTING.md)
- [План разработки](docs/ROADMAP.md)

OLX может изменить разметку или ограничить автоматический доступ. Соблюдайте условия сайта и `robots.txt`.
