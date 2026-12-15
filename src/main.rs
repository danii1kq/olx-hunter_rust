use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use clap::{Parser, Subcommand};
use olx_hunter::analysis::{HttpAnalyser, llm_api_key};
use olx_hunter::api;
use olx_hunter::config::Config;
use olx_hunter::olx::OlxCollector;
use olx_hunter::service::{self, ScanRequest};
use olx_hunter::storage;
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(
    name = "olx-hunter",
    version,
    about = "Быстрый сборщик и анализатор объявлений OLX.kz"
)]
struct Cli {
    #[arg(long, global = true, default_value = "data/hunter.sqlite3")]
    db: PathBuf,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Запустить локальный веб-интерфейс
    Serve {
        #[arg(long, default_value = "127.0.0.1:8765")]
        bind: String,
    },
    /// Выполнить один поиск и анализ
    Scan {
        #[arg(long, default_value = "config.local.toml")]
        config: PathBuf,
        /// Импортировать JSON вместо поиска на OLX
        #[arg(long)]
        input: Option<PathBuf>,
        /// Ограничить число подходящих карточек
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long)]
        ai: bool,
        #[arg(long)]
        retry_failed: bool,
    },
    /// Продолжить анализ сохранённой очереди
    Resume {
        #[arg(long)]
        run_id: i64,
        #[arg(long)]
        retry_failed: bool,
    },
    /// Следить за новыми объявлениями в фоне
    Watch {
        #[arg(long, default_value = "config.local.toml")]
        config: PathBuf,
        /// Пауза между проверками, секунды
        #[arg(long)]
        interval: Option<u64>,
        #[arg(long)]
        ai: bool,
    },
    /// Показать историю запусков
    History {
        #[arg(long)]
        run_id: Option<i64>,
    },
    /// Выгрузить подборку запуска в CSV
    Export {
        #[arg(long)]
        run_id: i64,
        #[arg(long)]
        output: PathBuf,
    },
    /// Создать резервную копию базы SQLite
    Backup {
        #[arg(long)]
        output: PathBuf,
    },
    /// Управление доступом пользователей Telegram
    Access {
        #[command(subcommand)]
        action: AccessAction,
    },
    /// Команды Telegram-бота
    Telegram {
        #[command(subcommand)]
        action: TelegramAction,
    },
}

#[derive(Subcommand)]
enum AccessAction {
    /// Показать всех пользователей и их доступ
    List,
    /// Показать пользователей без доступа
    Pending,
    /// Выдать доступ по Telegram ID
    Grant { user_id: i64 },
    /// Забрать доступ по Telegram ID
    Revoke { user_id: i64 },
}

#[derive(Subcommand)]
enum TelegramAction {
    /// Установить webhook из PUBLIC_BASE_URL
    SetWebhook,
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    let cli = Cli::parse();
    let db = cli.db;
    match cli.command.unwrap_or(Command::Serve {
        bind: "127.0.0.1:8765".into(),
    }) {
        Command::Serve { bind } => {
            let root = std::env::current_dir()?;
            api::serve(root, &bind).await
        }
        Command::Scan {
            config,
            input,
            limit,
            ai,
            retry_failed,
        } => {
            if limit == Some(0) {
                return Err(anyhow!("--limit должен быть положительным"));
            }
            let config = Config::load(&config).map_err(|error| anyhow!(error))?;
            if ai && llm_api_key().is_none() {
                return Err(anyhow!("Добавьте LLM_API_KEY в .env"));
            }
            let mut request = ScanRequest::new(config, db.clone());
            request.input_path = input;
            request.limit = limit;
            request.use_ai = ai;
            request.retry_failed = retry_failed;
            service::prepare_database(db.clone(), false).await?;
            let outcome = service::run_scan(
                request,
                Arc::new(OlxCollector::new()),
                Arc::new(HttpAnalyser::new()),
                None,
            )
            .await?;
            if let Some(message) = &outcome.message {
                println!("{message}");
            }
            println!(
                "Запуск {}. Прочитано: {}, ошибок карточек: {}.",
                outcome.run_id, outcome.processed, outcome.errors
            );
            print_run(&db, outcome.run_id, true).await?;
            if outcome.partial {
                std::process::exit(1);
            }
            Ok(())
        }
        Command::Resume {
            run_id,
            retry_failed,
        } => {
            if llm_api_key().is_none() {
                return Err(anyhow!("Добавьте LLM_API_KEY в .env"));
            }
            service::prepare_database(db.clone(), false).await?;
            let (partial, message) = service::resume_analysis(
                db.clone(),
                run_id,
                retry_failed,
                Arc::new(HttpAnalyser::new()),
                None,
            )
            .await?;
            if let Some(message) = message {
                println!("{message}");
            }
            print_run(&db, run_id, true).await?;
            if partial {
                std::process::exit(1);
            }
            Ok(())
        }
        Command::Watch {
            config,
            interval,
            ai,
        } => {
            if let Some(interval) = interval
                && !(15..=3600).contains(&interval)
            {
                return Err(anyhow!("--interval должен быть от 15 до 3600 секунд"));
            }
            let config = Config::load(&config).map_err(|error| anyhow!(error))?;
            if ai && llm_api_key().is_none() {
                return Err(anyhow!("Добавьте LLM_API_KEY в .env"));
            }
            service::prepare_database(db.clone(), true).await?;
            println!("Слежу за новыми объявлениями. Для остановки нажмите Ctrl+C.");
            let stop = CancellationToken::new();
            let signal = stop.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    signal.cancel();
                }
            });
            service::run_watch(
                config,
                db,
                Arc::new(OlxCollector::new()),
                Arc::new(HttpAnalyser::new()),
                None,
                stop,
                service::WatchOptions {
                    interval_seconds: interval,
                    use_ai: ai,
                    ..Default::default()
                },
                None,
            )
            .await?;
            Ok(())
        }
        Command::History { run_id } => {
            service::prepare_database(db.clone(), false).await?;
            if let Some(run_id) = run_id {
                print_run(&db, run_id, false).await?;
            } else {
                for run in service::summaries(&db, None, 100, None).await? {
                    println!("{}  {}  {}", run.id, run.started_at, run.status);
                }
            }
            Ok(())
        }
        Command::Export { run_id, output } => {
            service::prepare_database(db.clone(), false).await?;
            let rows = service::db_call(&db, move |connection| {
                if !storage::run_exists(connection, run_id)? {
                    return Err(service::ServiceError::Message("Запуск не найден".into()));
                }
                Ok(storage::export_rows(connection, run_id)?)
            })
            .await?;
            let csv = api::export_csv(&rows).map_err(|error| anyhow!(error))?;
            if let Some(parent) = output.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let temporary = output.with_extension(format!(
                "{}tmp",
                output
                    .extension()
                    .map(|extension| format!("{}.", extension.to_string_lossy()))
                    .unwrap_or_default()
            ));
            std::fs::write(&temporary, csv)?;
            std::fs::rename(&temporary, &output)?;
            println!("Отчёт сохранён: {}", output.display());
            Ok(())
        }
        Command::Backup { output } => {
            service::prepare_database(db.clone(), false).await?;
            let backup_path = output.clone();
            service::db_call(&db, move |connection| {
                storage::backup_to(connection, &backup_path)?;
                Ok(())
            })
            .await?;
            println!("Резервная копия сохранена: {}", output.display());
            Ok(())
        }
        Command::Access { action } => {
            service::prepare_database(db.clone(), false).await?;
            match action {
                AccessAction::List | AccessAction::Pending => {
                    let pending = matches!(action, AccessAction::Pending);
                    let users = service::db_call(&db, move |connection| {
                        Ok(storage::list_telegram_users(connection, pending)?)
                    })
                    .await?;
                    if users.is_empty() {
                        println!("Пользователи не найдены.");
                    }
                    for user in users {
                        let name = user
                            .username
                            .as_deref()
                            .map(|username| format!("@{username}"))
                            .unwrap_or_default();
                        println!(
                            "{} {} {} доступ={}",
                            user.user_id,
                            user.first_name.as_deref().unwrap_or_default(),
                            name,
                            if user.access || user.is_admin {
                                "да"
                            } else {
                                "нет"
                            }
                        );
                    }
                }
                AccessAction::Grant { user_id } => {
                    let changed = service::db_call(&db, move |connection| {
                        Ok(storage::set_telegram_access(connection, user_id, true)?)
                    })
                    .await?;
                    println!(
                        "{}",
                        if changed {
                            format!("Доступ выдан: {user_id}")
                        } else {
                            format!(
                                "Пользователь не найден: {user_id}. Сначала он должен написать боту /start."
                            )
                        }
                    );
                }
                AccessAction::Revoke { user_id } => {
                    let changed = service::db_call(&db, move |connection| {
                        Ok(storage::set_telegram_access(connection, user_id, false)?)
                    })
                    .await?;
                    println!(
                        "{}",
                        if changed {
                            format!("Доступ отозван: {user_id}")
                        } else {
                            format!("Пользователь не найден: {user_id}")
                        }
                    );
                }
            }
            Ok(())
        }
        Command::Telegram { action } => {
            let settings = olx_hunter::telegram::TelegramSettings::from_env()
                .map_err(|error| anyhow!(error))?
                .ok_or_else(|| anyhow!("Заданы TELEGRAM_BOT_TOKEN в .env"))?;
            match action {
                TelegramAction::SetWebhook => {
                    let base = settings
                        .public_base_url
                        .clone()
                        .ok_or_else(|| anyhow!("Задан PUBLIC_BASE_URL в .env"))?;
                    let client = olx_hunter::telegram::BotClient::new(&settings.bot_token)
                        .map_err(|error| anyhow!(error))?;
                    client
                        .set_webhook(
                            &format!("{base}/telegram/webhook"),
                            settings.webhook_secret.as_deref(),
                        )
                        .await
                        .map_err(|error| anyhow!(error))?;
                    println!("Webhook установлен: {base}/telegram/webhook");
                }
            }
            Ok(())
        }
    }
}

async fn print_run(db: &std::path::Path, run_id: i64, only_top: bool) -> Result<()> {
    let runs = service::summaries(db, Some(run_id), 1, None).await?;
    let Some(run) = runs.into_iter().next() else {
        return Err(anyhow!("Запуск не найден"));
    };
    println!(
        "Запуск {run_id} ({}). Сохранено: {}, оценено: {}, в подборке: {}, в очереди: {}.",
        run.status, run.saved, run.analyzed, run.included, run.pending
    );
    let stats_line = run
        .stats
        .as_ref()
        .map(|stats| {
            let collection = stats
                .get("collection_seconds")
                .and_then(|value| value.as_f64())
                .unwrap_or_default();
            let model = stats
                .get("model_seconds")
                .and_then(|value| value.as_f64())
                .unwrap_or_default();
            format!("Время: сбор {collection:.1} с, модель {model:.1} с.")
        })
        .unwrap_or_default();
    if !stats_line.is_empty() {
        println!("{stats_line}");
    }
    let rows = service::db_call(db, move |connection| {
        Ok(storage::listing_rows(
            connection,
            &storage::ListingQuery {
                run_id: Some(run_id),
                included_only: only_top,
                limit: 500,
                sort: if only_top {
                    storage::ListingSort::Score
                } else {
                    storage::ListingSort::Newest
                },
                ..Default::default()
            },
        )?)
    })
    .await?;
    if rows.is_empty() {
        println!(
            "Подходящих оценённых объявлений нет. Причины отбора видны в history без фильтра."
        );
        return Ok(());
    }
    for row in rows {
        let score = row
            .analysis
            .as_ref()
            .and_then(|analysis| analysis.get("score"))
            .map(|score| score.to_string())
            .unwrap_or_else(|| "-".into());
        let verdict = row
            .analysis
            .as_ref()
            .and_then(|analysis| analysis.get("verdict"))
            .and_then(|verdict| verdict.as_str())
            .unwrap_or("-");
        let title = row
            .listing
            .get("title")
            .and_then(|title| title.as_str())
            .unwrap_or_default();
        let city = row
            .listing
            .get("city")
            .and_then(|city| city.as_str())
            .unwrap_or("-");
        let url = row
            .listing
            .get("url")
            .and_then(|url| url.as_str())
            .unwrap_or_default();
        println!("{score:>3}  {city:<12}  {verdict:<8}  {title}\n     {url}");
    }
    Ok(())
}
