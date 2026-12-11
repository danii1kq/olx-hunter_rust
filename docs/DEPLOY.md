# Деплой на VDS: Docker + Cloudflare Tunnel

Приложение работает в двух режимах: `local` (только `127.0.0.1`) и `telegram` (публичный Mini App). На VDS используется режим `telegram`, HTTPS бесплатно выдаёт Cloudflare Tunnel, домен не обязан быть на хостинге - достаточно бесплатной зоны в Cloudflare.

## 1. Бот в Telegram

1. Напишите [@BotFather](https://t.me/BotFather): `/newbot`, получите токен.
2. `/setmenubutton` - укажите URL будущего публичного адреса (например `https://hunter.example.com`).

## 2. Cloudflare Tunnel (бесплатно)

1. Зарегистрируйте бесплатный аккаунт Cloudflare и добавьте свой домен.
2. Zero Trust -> Networks -> Tunnels -> Create a tunnel (remotely managed).
3. Публичный маршрут: hostname `hunter.example.com` -> Service `http://app:8765` (имя сервиса Compose).
4. Скопируйте токен туннеля в `CLOUDFLARE_TUNNEL_TOKEN` на сервере.

Quick Tunnel (`cloudflared tunnel --url ...`) даёт случайный адрес и не подходит для постоянной ссылки Mini App.

## 3. Серверные секреты

На VDS в папке проекта создайте `.env` (не в Git):

```text
LLM_API_KEY=...
OLX_HUNTER_MODE=telegram
TELEGRAM_BOT_TOKEN=...
TELEGRAM_WEBHOOK_SECRET=<случайная строка>
TELEGRAM_SESSION_SECRET=<случайная строка>
PUBLIC_BASE_URL=https://hunter.example.com
ADMIN_TELEGRAM_IDS=<ваш Telegram ID>
UNLIMITED_TELEGRAM_IDS=<ваш Telegram ID>,<ID второго пользователя>
CLOUDFLARE_TUNNEL_TOKEN=...
```

Свой ID можно узнать командой `/id` этому же боту в личном чате.

Пользователи из `UNLIMITED_TELEGRAM_IDS` не ограничены лимитами `ai.max_per_run` и `ai.max_per_day`: сервер подставляет для них нулевые бюджеты (без лимита) при каждом запуске, независимо от сохранённого профиля. В локальном конфиге `0` в этих полях тоже означает безлимит.

## 4. Первый запуск и обновления по SSH

Первый запуск выполните на сервере:

```bash
git clone https://github.com/danii1kq/olx-hunter_rust.git ~/olx-hunter_rust
cd ~/olx-hunter_rust
docker compose --profile tunnel up -d --build
docker compose exec app ./olx-hunter telegram set-webhook
curl -fsS http://127.0.0.1:8765/healthz
```

Обновления существующего приложения запускайте из корня локального репозитория (нужны Git, Bash, SSH и SCP):

```bash
bash scripts/deploy.sh vds /root/olx-hunter_rust <проверенный-SHA>
```

Скрипт собирает образ из указанного коммита, сохраняет SQLite и образ текущего контейнера, затем обновляет сервис `app`. Если проверка готовности или публичного адреса не проходит, скрипт возвращает предыдущий образ. Статусы и данные запусков хранятся в SQLite. Активное наблюдение после перезапуска можно включить снова в Mini App.

Порт наружу не открывается: только loopback `127.0.0.1:8765` и туннель Cloudflare.

## 5. Первый доступ

1. Напишите боту `/start`, затем `/id`.
2. Отправьте полученный ID владельцу.
3. Владелец выдаёт доступ на сервере:

```bash
docker compose exec app ./olx-hunter access grant 123456789
docker compose exec app ./olx-hunter access pending   # кто ещё ждёт
docker compose exec app ./olx-hunter access revoke 123456789
```

Отзыв доступа также завершает все активные сессии пользователя.

## 6. Первый запуск в Mini App

После выдачи доступа Mini App открывает мастер настройки: запрос, город, бюджет, свежесть, порог, характеристики и красные флаги. LLM-ключ остаётся серверным и пользователям не показывается.

## 7. Бэкап

```bash
docker compose exec app ./olx-hunter backup --output data/backups/hunter.sqlite3
docker cp olx-hunter:/app/data/backups/hunter.sqlite3 ./hunter-backup.sqlite3
```

Восстановление: остановите приложение, замените файл БД в volume (`docker cp` в контейнер после остановки) и запустите снова. Миграция схемы выполнится автоматически при старте.

## Локальный режим без сервера

```bash
OLX_HUNTER_MODE=local docker compose up -d --build
# интерфейс: http://127.0.0.1:8765
```
