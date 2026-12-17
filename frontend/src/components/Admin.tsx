import { useEffect, useState } from "react"
import { ChevronDown, RotateCcw } from "lucide-react"
import { excludedReasonLabel } from "../lib/listing"
import type { AccessUser, AdminStats } from "../types"

const statusLabels: Record<string, string> = {
  pending: "В очереди", blocked: "Заблокировано", sending: "Отправляется",
  sent: "Доставлено", failed: "Ошибки", success: "Успешно", completed: "Завершено",
  partial: "Частично", watching: "Наблюдение", running: "В работе", error: "Ошибка",
  interrupted: "Прервано", retry: "Повтор", reserved: "Зарезервировано",
  ok: "Надёжная медиана", insufficient: "Мало аналогов", unreliable: "Ненадёжная выборка",
  excluded: "Исключено", unknown_model: "Модель не распознана", missing: "Нет расчёта",
  legacy: "Старая база", search: "Обычный поиск", olx: "Доп. поиск", backfill: "Миграция",
  idle: "Ожидает", queued: "В очереди", retrying: "Повтор после ошибки", rate_limited: "Лимит модели",
  smartphone: "Смартфоны", feature_phone: "Кнопочные телефоны", tablet: "Планшеты", ebook: "Электронные книги",
  graphics_tablet: "Графические планшеты", laptop: "Ноутбуки", desktop_pc: "Готовые компьютеры", server: "Серверы",
  gpu: "Видеокарты", cpu: "Процессоры", motherboard: "Материнские платы", ram: "Оперативная память",
  ssd: "SSD", hdd: "HDD", psu: "Блоки питания", cooling: "Охлаждение", external_storage: "Внешние накопители",
  peripheral: "Периферия", monitor: "Мониторы", tv: "Телевизоры", projector: "Проекторы", console: "Приставки",
  game: "Игры", headphones: "Наушники", portable_speaker: "Портативные колонки", speakers: "Акустика",
  amplifier: "Усилители", turntable: "Проигрыватели", camera: "Фотоаппараты", lens: "Объективы",
  action_camera: "Экшн-камеры", camcorder: "Видеокамеры", refrigerator: "Холодильники",
  washing_machine: "Стиральные машины", vacuum_cleaner: "Пылесосы", iron: "Утюги", dishwasher: "Посудомойки",
  microwave: "Микроволновки", stove: "Плиты", kettle: "Чайники", coffee_machine: "Кофемашины",
  multicooker: "Мультиварки", air_conditioner: "Кондиционеры", heater: "Обогреватели", fan: "Вентиляторы",
  air_purifier: "Очистители воздуха", humidifier: "Увлажнители", smartwatch: "Смарт-часы", router: "Роутеры",
  ups: "ИБП", shaver_trimmer: "Бритвы и триммеры", hair_dryer: "Фены", scales: "Весы",
  phone_accessory: "Аксессуары для телефонов", phone_part: "Запчасти для телефонов",
  laptop_accessory: "Аксессуары для ноутбуков", laptop_part: "Запчасти для ноутбуков",
  tablet_accessory: "Аксессуары для планшетов", tablet_part: "Запчасти для планшетов",
  tv_accessory: "Аксессуары для ТВ", gaming_accessory: "Игровые аксессуары", camera_accessory: "Аксессуары для фото",
  climate_part: "Запчасти для климатической техники", electronics_accessory: "Аксессуары и комплектующие",
  consumable: "Расходники", other_electronics: "Прочая электроника", non_comparable: "Индивидуальные предложения",
  other: "Другое",
}

function Breakdown({ title, values, labels }: { title: string; values?: Record<string, number>; labels?: Record<string, string> }) {
  if (!values) return null
  const entries = Object.entries(values)
  if (!entries.length) return null
  return <details className="advanced-settings">
    <summary>{title}<ChevronDown size={18} /></summary>
    <dl className="facts">{entries.map(([key, n]) => <div key={key}><dt>{labels?.[key] ?? statusLabels[key] ?? key}</dt><dd>{n}</dd></div>)}</dl>
  </details>
}

export function AccessAdmin({ onListUsers, onSetAccess }: { onListUsers: () => Promise<AccessUser[]>; onSetAccess: (userId: number, access: boolean) => Promise<void> }) {
  const [users, setUsers] = useState<AccessUser[] | null>(null)
  const [busyId, setBusyId] = useState<number | null>(null)
  const [error, setError] = useState("")
  async function reload() {
    setError("")
    try { setUsers(await onListUsers()) } catch { setError("Не удалось загрузить пользователей.") }
  }
  useEffect(() => { void reload() }, [])
  async function toggle(user: AccessUser) {
    setBusyId(user.user_id)
    try {
      await onSetAccess(user.user_id, !user.access)
      await reload()
    } catch {
      setError("Не удалось изменить доступ.")
    } finally { setBusyId(null) }
  }
  return <div className="access-admin">
    <h3 className="form-section">Доступ пользователей</h3>
    {error && <div className="form-error" role="alert">{error} <button type="button" className="btn btn-outline" onClick={() => void reload()}>Обновить список</button></div>}
    {users === null ? !error && <p className="form-hint" role="status">Загружаем список…</p>
      : users.length === 0 ? <p className="form-hint">Пока никто не писал боту /start.</p>
      : users.map((user) => <div className="access-row" key={user.user_id}>
          <span><strong>{user.first_name ?? "Без имени"}</strong>
            <small>{user.username && "@" + user.username + " · "}{user.user_id}</small></span>
          <button type="button" className="btn btn-outline" disabled={busyId !== null} onClick={() => void toggle(user)}>
            {busyId === user.user_id ? "Сохраняем…" : user.access ? "Отозвать" : "Выдать доступ"}
          </button>
        </div>)}
  </div>
}

export function AdminStatsPanel({ onLoadStats }: { onLoadStats: () => Promise<AdminStats> }) {
  const [stats, setStats] = useState<AdminStats | null>(null)
  const [error, setError] = useState("")
  async function reload() {
    setError("")
    try { setStats(await onLoadStats()) } catch { setError("Не удалось загрузить статистику сервиса.") }
  }
  useEffect(() => { void reload() }, [])
  return <section className="admin-stats">
    <div className="stats-header"><h3>Статистика сервиса</h3>
      <button type="button" className="icon-btn" aria-label="Обновить статистику" onClick={() => void reload()}><RotateCcw size={18} /></button>
    </div>
    {error && <p className="form-error" role="alert">{error}</p>}
    {!stats && !error && <p className="form-hint" role="status">Загружаем статистику…</p>}
    {stats && <>
      <dl className="facts">
        <div><dt>Запросы к ИИ сегодня</dt><dd>{stats.attempts_today}</dd></div>
        <div><dt>Ожидают анализа</dt><dd>{stats.pending_queue}</dd></div>
        {stats.avg_model_ms != null && <div><dt>Среднее время ответа</dt><dd>{Math.round(stats.avg_model_ms)} мс</dd></div>}
        <div><dt>Активные наблюдения</dt><dd>{stats.active_watches.length}</dd></div>
        {stats.stale_cards != null && <div><dt>Устаревшие оценки ИИ</dt><dd>{stats.stale_cards}</dd></div>}
      </dl>
      {stats.watches_health && <section className={"admin-health" + (stats.watches_health.ok ? "" : " has-error")}>
        <h4 className="form-section">Наблюдения</h4>
        {stats.watches_health.ok
          ? <p className="form-hint" role="status">Активных наблюдений: {stats.watches_health.active_count}, ошибок нет.</p>
          : <p className="form-error" role="alert">Наблюдение остановлено: {stats.watches_health.problem_status ?? "error"} · запуск {stats.watches_health.problem_run_id ?? "?"} · {stats.watches_health.problem_error ?? "нет подробностей"}</p>}
        <Breakdown title="Все наблюдения" values={Object.fromEntries(stats.watches_health.rows.map(w =>
          ["ID " + w.owner_user_id + (w.active ? " активен" : " " + (w.last_status ?? "выключен")), w.interval_seconds]))} />
      </section>}
      {stats.delivery && <section className="admin-health">
        <h4 className="form-section">Доставка</h4>
        <p className={"form-hint" + (stats.delivery.worker_alive ? "" : " form-error")} role="status">
          Воркер доставки: {stats.delivery.worker_alive ? "активен" : "не отвечает"}
          {stats.delivery.heartbeat_age_seconds != null ? ` · сигнал ${stats.delivery.heartbeat_age_seconds} с назад` : ""}
        </p>
      </section>}
      {stats.market_worker && <section className="admin-health">
        <h4 className="form-section">Фоновое обновление рынка</h4>
        <dl className="facts">
          <div><dt>Состояние</dt><dd>{statusLabels[stats.market_worker.state] ?? stats.market_worker.state}</dd></div>
          <div><dt>В очереди / готово / ошибок</dt><dd>{stats.market_worker.pending} / {stats.market_worker.done ?? stats.market_worker.processed} / {stats.market_worker.failed ?? 0}</dd></div>
          <div><dt>Готовы к запуску сейчас</dt><dd>{stats.market_worker.due ?? 0}</dd></div>
          <div><dt>Объединено / отброшено</dt><dd>{stats.market_worker.coalesced} / {stats.market_worker.dropped}</dd></div>
          <div><dt>Повторов / последняя попытка</dt><dd>{stats.market_worker.retries} · {stats.market_worker.last_finished_at ? new Date(stats.market_worker.last_finished_at).toLocaleString("ru-RU") : "нет"}</dd></div>
          {stats.market_worker.next_retry_at && <div><dt>Следующая попытка</dt><dd>{new Date(stats.market_worker.next_retry_at).toLocaleString("ru-RU")}</dd></div>}
        </dl>
        {stats.market_worker.last_error && <p className="form-error" role="alert">{stats.market_worker.last_error}</p>}
      </section>}
      {stats.sqlite && <section className="admin-health">
        <h4 className="form-section">SQLite</h4>
        <dl className="facts">
          <div><dt>Ошибки SQLite</dt><dd>{stats.sqlite.errors}</dd></div>
          <div><dt>Повторные попытки</dt><dd>{stats.sqlite.retries}</dd></div>
          <div><dt>Максимальная операция</dt><dd>{stats.sqlite.max_ms} мс</dd></div>
        </dl>
        {stats.sqlite.last_error && <p className="form-error" role="alert">{stats.sqlite.last_error}</p>}
      </section>}
      {stats.recognition && <section className="admin-health">
        <h4 className="form-section">Распознавание и медианы</h4>
        <p className="form-hint">Распознано моделей: {stats.recognition.recognized_cards} из {stats.recognition.total_cards} ({stats.recognition.recognized_share_percent}%)</p>
        <dl className="facts">
          {Object.entries(stats.recognition.categories).map(([category, row]) => <div key={category}>
            <dt>{statusLabels[category] ?? category}</dt>
            <dd>{row.recognized} / {row.total} моделей ({row.recognized_share_percent}%), медиан {row.with_median} ({row.median_share_percent}%)</dd>
          </div>)}
        </dl>
        {stats.recognition.olx_categories && Object.keys(stats.recognition.olx_categories).length > 0 && <details className="advanced-settings">
          <summary>По категориям OLX и точным аналогам<ChevronDown size={18} /></summary>
          <dl className="facts">
            {Object.entries(stats.recognition.olx_categories).map(([key, row]) => <div key={key}>
              <dt>{row.name}{row.category_id ? ` (ID ${row.category_id})` : ""} · {statusLabels[row.product_type] ?? row.product_type}</dt>
              <dd>{row.recognized} / {row.total} моделей ({row.recognized_share_percent}%), медиан {row.with_median} ({row.median_share_percent}%), точных аналогов {row.exact_analogs_total}{row.avg_exact_analogs != null ? ` (в среднем ${row.avg_exact_analogs})` : ""}</dd>
            </div>)}
          </dl>
        </details>}
      </section>}
      {stats.market && <>
        <dl className="facts market-admin-facts">
          <div><dt>Карточки с медианой</dt><dd>{stats.market.with_median} из {stats.market.total_cards} ({stats.market.median_share_percent}%)</dd></div>
          <div><dt>Свежие наблюдения рынка</dt><dd>{stats.market.observations_fresh} из {stats.market.observations_total}</dd></div>
          <div><dt>Кэш рыночных запросов</dt><dd>{stats.market.cache_fresh} свежих из {stats.market.cache_total}</dd></div>
          <div><dt>Доп. поиски за час</dt><dd>{stats.market.refresh_used_hour} / {stats.market.refresh_limit_hour}, осталось {stats.market.refresh_remaining_hour}</dd></div>
          {stats.market.refresh_pages_limit != null && <div><dt>Страниц на поиск / попыток задания</dt><dd>{stats.market.refresh_pages_limit} / {stats.market.max_job_attempts ?? "?"}</dd></div>}
          <div><dt>Ошибки OLX</dt><dd>{stats.market.olx_errors_today} сегодня · {stats.market.olx_errors_total} всего</dd></div>
        </dl>
        <Breakdown title="Статусы рыночной аналитики" values={stats.market.statuses} />
        <Breakdown title="Источники наблюдений" values={stats.market.observations_by_source} />
        <Breakdown title="Причины исключения из рынка" values={stats.market.excluded_reasons}
          labels={Object.fromEntries(Object.keys(stats.market.excluded_reasons).map(key => [key, excludedReasonLabel(key)]))} />
      </>}
      <Breakdown title="Интервалы наблюдений" values={Object.fromEntries(stats.active_watches.map(w => ["ID " + w.owner_user_id + " · сек.", w.interval_seconds]))} />
      <Breakdown title="Доставка в Telegram" values={stats.outbox} />
      <Breakdown title="Доставка вебхуков" values={stats.webhook_outbox} />
      <Breakdown title="Запуски поиска" values={stats.runs} />
      <Breakdown title="Результаты запросов" values={stats.attempts_by_outcome} />
      <Breakdown title="Ответившие модели" values={stats.answered_models} />
      <Breakdown title="Причины смены модели" values={stats.fallback_reasons} />
    </>}
  </section>
}
