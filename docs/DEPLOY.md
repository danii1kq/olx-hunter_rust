# Деплой на VDS: Docker + существующий Caddy

Приложение работает в двух режимах: `local` (только `127.0.0.1`) и `telegram` (публичный Mini App). На VDS используется режим `telegram`; HTTPS обеспечивает существующий Caddy на сервере, отдельный туннель не нужен. Quick Tunnel и `trycloudflare.com` не используются: случайный адрес ломает кнопку Mini App.

## 1. Домен и Caddy

Постоянный адрес приложения: `https://olx-hunter.srunal-kz.duckdns.org`.

В `/opt/srunal-superapp/deploy/Caddyfile` добавлен отдельный блок для этого поддомена, который проксирует запросы на `http://olx-hunter:8765`. Блок другого проекта `srunal-kz.duckdns.org` не изменяется. Перед правкой делается резервная копия Caddyfile; после перезагрузки Caddy проверяются оба адреса:

```bash
curl -fsS https://srunal-kz.duckdns.org/ -o /dev/null
curl -fsS https://olx-hunter.srunal-kz.duckdns.org/healthz
```

Контейнер приложения должен быть подключён к сети `deploy_default`, в которой работает Caddy. В репозитории для этого есть `docker-compose.caddy.yml`:

```bash
CADDY_NETWORK=deploy_default docker compose \
  -f docker-compose.yml -f docker-compose.caddy.yml up -d --no-build app
```

На VDS также можно использовать серверный `docker-compose.override.yml` (не входит в Git), который подключает сервис `app` к внешней сети `deploy_default`.

## 2. Бот в Telegram

1. Напишите [@BotFather](https://t.me/BotFather): `/newbot`, получите токен.
2. `/setmenubutton` - укажите `https://olx-hunter.srunal-kz.duckdns.org`.
3. После запуска сервера установите webhook:

```bash
docker compose exec app ./olx-hunter telegram set-webhook
```

## 3. Серверные секреты

На VDS в папке проекта создайте `.env` (не в Git):

```text
LLM_API_KEY=...
OLX_HUNTER_MODE=telegram
TELEGRAM_BOT_TOKEN=...
TELEGRAM_WEBHOOK_SECRET=<случайная строка>
TELEGRAM_SESSION_SECRET=<случайная строка>
PUBLIC_BASE_URL=https://olx-hunter.srunal-kz.duckdns.org
ADMIN_TELEGRAM_IDS=<ваш Telegram ID>
UNLIMITED_TELEGRAM_IDS=<ваш Telegram ID>,<ID второго пользователя>
# необязательно, значения по умолчанию 20 и 50:
# TELEGRAM_MAX_PER_RUN=20
# TELEGRAM_MAX_PER_DAY=50
```

Свой ID можно узнать командой `/id` этому же боту в личном чате.

Пользователи из `UNLIMITED_TELEGRAM_IDS` не ограничены лимитами `ai.max_per_run` и `ai.max_per_day`: сервер подставляет для них нулевые бюджеты (без лимита) при каждом запуске. Ограничение провайдера модели (`analysis_retry_at`) действует на всех, включая безлимитных пользователей. В локальном конфиге `0` в этих полях тоже означает безлимит.

## 4. Сборка образа и обновление

VDS ограничен по памяти, поэтому образ удобнее собирать локально и передавать готовым:

```bash
docker build -t olx-hunter:local .
docker save olx-hunter:local | gzip > olx-hunter-local.tar.gz
scp olx-hunter-local.tar.gz vds:/tmp/
ssh vds 'gunzip -c /tmp/olx-hunter-local.tar.gz | docker load'
ssh vds 'cd /root/olx-hunter_rust && docker compose up -d --no-build app'
```

Альтернатива из корня локального репозитория (сборка на сервере, нужны Git, Bash, SSH и SCP):

```bash
bash scripts/deploy.sh vds /root/olx-hunter_rust <проверенный-SHA>
```

Скрипт:

1. Собирает образ из указанного коммита с меткой ревизии.
2. Делает резервную копию SQLite внутри volume (`data/backups/pre-<sha>-<id>.sqlite3`) и проверяет, что файл не пустой.
3. Обновляет сервис `app` и проверяет `/healthz` (включая версию схемы и heartbeat фонового обработчика), локальную и публичную страницу и все ассеты.
4. Если проверка не прошла, возвращает предыдущий образ **и** восстанавливает совместимую резервную копию БД до релиза (удаляя `-wal`/`-shm`), затем снова проверяет готовность.

Перед обновлением VDS убедитесь, что миграция проверена на копии рабочей БД: скопируйте `data/hunter.sqlite3`, откройте копию новой версией на отдельном порту или через `olx-hunter backup`/`serve`, проверьте `PRAGMA user_version`, количество записей в `listing_history` и `delivered_listings`, затем выполняйте деплой.

## 5. Миграция и откат

- Текущая версия схемы `SCHEMA_VERSION = 18`. При старте выполняется автоматическая миграция с резервной копией `<db>.v<версия>.bak`, проверкой целостности `PRAGMA integrity_check` и атомарной заменой файла копии.
- Миграция v8 -> v9 заполняет `listing_history` из сохранённых снимков `run_items` и `delivered_listings` из подтверждённых отправок `telegram_outbox` без дублей (`NOT EXISTS`/`INSERT OR IGNORE`).
- v10 разделяет доставку Telegram и JSON-webhook: `webhook_outbox` со своими статусами, ретраями и подтверждением.
- v11 добавляет `run_items.market_json` (сохранённая медиана), `attempts.duration_ms`, аренду строк outbox (`locked_by`/`locked_until`) и поля наблюдения (`use_ai`, `last_success_at`, `last_status`).
- v12 добавляет таблицу `saved_profiles` для именованных профилей поиска (изоляция по владельцу).
- v13 добавляет независимые рыночные наблюдения `market_observations`, общий кэш `market_cache`, журнал лимита дополнительных поисков `market_refresh_log` и версии алгоритма/оценки в `run_items` (`market_version`, `result_revision`). При первом запуске выполняется бэкфилл наблюдений из существующих снимков, пересчёт медиан и пометка старых оценок как устаревших; повторные Telegram-уведомления из-за перерасчёта не отправляются.
- v14 добавляет `run_items.result_stale` и `analysis_market_hash`, пересоздаёт `market_cache` как маркер свежести запроса наблюдений по базовой модели и городу (старый кэш готовых оценок удаляется как восстановимый), добавляет индекс `market_observations_base` и помечает старые результаты ИИ устаревшими. История, избранное, профили, наблюдения и подтверждённые доставки сохраняются; версия рынка 4 и ревизия промпта 8 пересчитывают медианы и требуют явного/планового пересчёта оценок без повторных уведомлений.
- v15 добавляет индексированные `run_items.base_model_key`, `model_key`, `category`, перераспознаёт сохранённые наблюдения (видеокарты NVIDIA/AMD, смешанные варианты смартфонов, ThinkPad без ложного года/памяти), пересчитывает медианы в версии рынка 5, помечает старые ответы ИИ (`result_revision < 9`) устаревшими и сохраняет историю, доставки, избранное, профили и настройки без массового платного пересчёта архива. При старте также восстанавливаются наблюдения, остановленные временной блокировкой SQLite, а `/healthz` отражает состояние наблюдений, доставки и рыночного воркера.
- v16 добавляет типизированные характеристики и распознавание (`product_type`, `category_id`, `specs_json`, `identity_json`, `recognition_version`) в `run_items` и `market_observations`, постоянную очередь `market_jobs` и индексы. При бэкфилле сохранённые карточки и наблюдения повторно распознаются по всем 88 категориям, устаревшие ключи моделей удаляются, медианы пересчитываются в версии рынка 6, старые ответы ИИ (`result_revision < 10`) помечаются устаревшими без массового платного пересчёта архива. История, доставки, избранное, профили, настройки и подтверждённые отправки сохраняются; `market_backfill_version` не даёт пропустить переиндексацию.
- По умолчанию сервер выполняет до 10 рыночных поисков в час (`OLX_MARKET_REFRESH_PER_HOUR`), до 3 страниц за поиск (`OLX_MARKET_REFRESH_PAGES`) и до 6 попыток (`OLX_MARKET_MAX_ATTEMPTS`). Задержка перед повтором начинается с 60 секунд (`OLX_MARKET_RETRY_BASE_SECONDS`). При HTTP 429/503, таймауте или частичном ответе OLX в очереди сохраняются ошибка и время повтора. При исчерпании лимита задание ждёт следующего окна.
- При пустой очереди сервер проверяет отложенные повторы раз в секунду (`OLX_MARKET_WORKER_POLL_MS=1000`). Новое задание будит обработчик сразу. Этот интервал не меняет расписание наблюдений.
- При проверке нагрузки сравнивайте несколько полных циклов с одинаковыми настройками. Измеряйте изменение счётчиков CPU и записанных байтов контейнера за одно и то же время. Учитывайте число страниц и успешных циклов. Разовый показатель Block I/O в Docker накопительный.
- После деплоя серверный Git в `/root/olx-hunter_rust` синхронизируется с развёрнутым SHA (`git fetch` и проверка `git rev-parse HEAD`), чтобы репозиторий и работающий образ совпадали. Проверьте `/healthz`, `PRAGMA user_version=16`, отсутствие заданий `running`/зависших `retry`, восстановление активных наблюдений, сохранность истории/доставок/профилей и рост наблюдений по категориям в `/api/admin/stats`.
- Повторный запуск миграции безопасен и не создаёт дублей.

Ручное восстановление после сбоя:

```bash
cd /root/olx-hunter_rust
docker compose stop app
docker compose run --rm --no-deps --entrypoint sh app -c \
  "cp /app/data/backups/<backup>.sqlite3 /app/data/hunter.sqlite3; rm -f /app/data/hunter.sqlite3-wal /app/data/hunter.sqlite3-shm"
docker image tag olx-hunter:rollback-<id> olx-hunter:local
docker compose up -d --no-deps --no-build app
```

Порт наружу не открывается: только loopback `127.0.0.1:8765` и прокси Caddy.

## 6. Первый доступ

1. Напишите боту `/start`, затем `/id`.
2. Отправьте полученный ID владельцу.
3. Владелец выдаёт доступ на сервере:

```bash
docker compose exec app ./olx-hunter access grant 123456789
docker compose exec app ./olx-hunter access pending   # кто ещё ждёт
docker compose exec app ./olx-hunter access revoke 123456789
```

Отзыв доступа также завершает все активные сессии пользователя и останавливает наблюдение при следующей проверке.

## 7. Первый запуск в Mini App

После выдачи доступа Mini App открывает мастер настройки: запрос, город, бюджет, свежесть, порог, характеристики и красные флаги. LLM-ключ остаётся серверным и пользователям не показывается. При активном наблюдении в настройках доступна кнопка «Сохранить и перезапустить наблюдение».

## 8. Бэкап

```bash
docker compose exec app ./olx-hunter backup --output data/backups/hunter.sqlite3
docker cp olx-hunter:/app/data/backups/hunter.sqlite3 ./hunter-backup.sqlite3
```

Приложение также делает ежедневную копию с хранением 7 дней в `data/backups` внутри volume. Восстановление: остановите приложение, замените файл БД в volume и запустите снова - миграция схемы выполнится автоматически при старте.

## Локальный режим без сервера

```bash
OLX_HUNTER_MODE=local docker compose up -d --build
# интерфейс: http://127.0.0.1:8765
```

## 9. v7: схема 17 и режим питомцев

- Миграция v17 создаёт таблицы `pet_searches`, `pet_cards`, `pet_search_cards`, `pet_marks` одной транзакцией, сохраняет наблюдение #39 и все существующие данные. На копии рабочей БД перед выкладкой проверяются `PRAGMA user_version=17` и `PRAGMA integrity_check=ok`.
- Эндпоинты `/api/pets/*` не требуют LLM-ключа, работают вне `scan.lock` и не создают записей в `runs`, `watches`, `market_observations`, `market_jobs`, `market_cache` или Telegram outbox.
- После деплоя проверяются `/healthz`, продвижение активного наблюдения и отсутствие побочных записей от тестового поиска питомцев.

## 10. Переход на hy4-flash

Миграция v18 заменяет отключённую `muse-ember-1.1-free` на `hy4-flash` в настройках, именованных профилях, наблюдениях и запусках активных наблюдений. Дублирующая запасная модель удаляется. Архивные профили остаются в исходном виде. При возобновлении старого запуска или чтении TOML приложение применяет те же правила в памяти.

Перед обновлением проверьте миграцию на копии базы. После запуска ожидаются `schema:18`, `watches:ok`, `worker:ok` и новый успешный цикл. Для отката на v17 восстановите прежний образ вместе с резервной копией базы до обновления.
