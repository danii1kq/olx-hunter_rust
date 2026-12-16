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
      {stats.market && <>
        <dl className="facts market-admin-facts">
          <div><dt>Карточки с медианой</dt><dd>{stats.market.with_median} из {stats.market.total_cards} ({stats.market.median_share_percent}%)</dd></div>
          <div><dt>Свежие наблюдения рынка</dt><dd>{stats.market.observations_fresh} из {stats.market.observations_total}</dd></div>
          <div><dt>Кэш рыночных запросов</dt><dd>{stats.market.cache_fresh} свежих из {stats.market.cache_total}</dd></div>
          <div><dt>Доп. поиски за час</dt><dd>{stats.market.refresh_used_hour} / {stats.market.refresh_limit_hour}, осталось {stats.market.refresh_remaining_hour}</dd></div>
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
