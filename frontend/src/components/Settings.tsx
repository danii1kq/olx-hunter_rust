import { useEffect, useState, type FormEvent } from "react"
import * as Dialog from "@radix-ui/react-dialog"
import { ArrowRight, Check, LockKeyhole, X } from "lucide-react"
import { Button } from "./ui/button"
import { defaultConfig, type AccessUser, type Config } from "../types"

type Props = {
  open: boolean
  required: boolean
  config: Config | null
  hasKey: boolean
  isAdmin?: boolean
  onListUsers?: () => Promise<AccessUser[]>
  onSetAccess?: (userId: number, access: boolean) => Promise<void>
  onClose: () => void
  onSave: (config: Config, key: string) => Promise<void>
}

function cleanInt(value: string): string {
  return value.replace(/\D/g, "").replace(/^0+(?=\d)/, "")
}

function AccessAdmin({ onListUsers, onSetAccess }: { onListUsers: () => Promise<AccessUser[]>; onSetAccess: (userId: number, access: boolean) => Promise<void> }) {
  const [users, setUsers] = useState<AccessUser[] | null>(null)
  const [busyId, setBusyId] = useState<number | null>(null)
  async function reload() {
    try { setUsers(await onListUsers()) } catch { setUsers([]) }
  }
  useEffect(() => { void reload() }, [])
  async function toggle(user: AccessUser) {
    setBusyId(user.user_id)
    try { await onSetAccess(user.user_id, !user.access) } catch { /* reload below shows server state */ }
    await reload()
    setBusyId(null)
  }
  return <div className="access-admin">
    <div className="form-section">Доступ пользователей</div>
    {users === null ? <p className="form-hint">Загружаем список…</p>
      : users.length === 0 ? <p className="form-hint">Пока никто не писал боту /start.</p>
      : users.map((user) => <div className="access-row" key={user.user_id}>
          <span>{user.first_name ?? "Без имени"}{user.username ? ` @${user.username}` : ""} · {user.user_id}</span>
          <button type="button" className="btn btn-outline btn-small" disabled={busyId === user.user_id} onClick={() => void toggle(user)}>
            {user.access ? "Отозвать" : "Выдать доступ"}
          </button>
        </div>)}
  </div>
}

export function Settings({ open, required, config, hasKey, isAdmin = false, onListUsers, onSetAccess, onClose, onSave }: Props) {
  const initial = config ?? defaultConfig
  const [query, setQuery] = useState(initial.query)
  const [city, setCity] = useState(initial.city)
  const [maxPrice, setMaxPrice] = useState(String(initial.max_price_kzt))
  const [maxAge, setMaxAge] = useState(String(initial.max_age_hours))
  const [minScore, setMinScore] = useState(String(initial.min_score))
  const [reference, setReference] = useState(initial.reference_price_kzt ? String(initial.reference_price_kzt) : "")
  const [delay, setDelay] = useState(String(initial.request_delay_seconds))
  const [maxPages, setMaxPages] = useState(String(initial.max_pages))
  const [maxNav, setMaxNav] = useState(String(initial.max_navigations))
  const [workers, setWorkers] = useState(String(initial.ai.workers))
  const [model, setModel] = useState(initial.ai.model)
  const [fallbackModel, setFallbackModel] = useState(initial.ai.fallback_model ?? "")
  const [desired, setDesired] = useState((config?.desired ?? []).join("\n"))
  const [flags, setFlags] = useState((config?.red_flags ?? []).join("\n"))
  const [key, setKey] = useState("")
  const [error, setError] = useState("")
  const [saving, setSaving] = useState(false)
  const [initialSnapshot] = useState(() => JSON.stringify({ query: initial.query, city: initial.city, maxPrice: String(initial.max_price_kzt), maxAge: String(initial.max_age_hours), minScore: String(initial.min_score), reference: initial.reference_price_kzt ? String(initial.reference_price_kzt) : "", delay: String(initial.request_delay_seconds), maxPages: String(initial.max_pages), maxNav: String(initial.max_navigations), workers: String(initial.ai.workers), model: initial.ai.model, fallbackModel: initial.ai.fallback_model ?? "", desired: (config?.desired ?? []).join("\n"), flags: (config?.red_flags ?? []).join("\n") }))
  const dirty = JSON.stringify({ query, city, maxPrice, maxAge, minScore, reference, delay, maxPages, maxNav, workers, model, fallbackModel, desired, flags }) !== initialSnapshot

  function handleOpenChange(next: boolean) {
    if (!next && !required && dirty && !window.confirm("Есть несохранённые изменения. Закрыть без сохранения?")) return
    if (!next && !required) onClose()
  }

  async function submit(event: FormEvent) {
    event.preventDefault()
    setError("")
    const parsedPrice = Number.parseInt(maxPrice, 10)
    const parsedAge = Number.parseInt(maxAge, 10)
    const parsedScore = Number.parseInt(minScore, 10)
    const parsedReference = reference.trim() ? Number.parseInt(reference, 10) : null
    const parsedDelay = Number.parseFloat(delay.replace(",", "."))
    const parsedPages = Number.parseInt(maxPages, 10)
    const parsedNav = Number.parseInt(maxNav, 10)
    const parsedWorkers = Number.parseInt(workers, 10)
    if (!query.trim()) return setError("Укажите, что вы ищете.")
    if (!city.trim()) return setError("Укажите город.")
    if (!Number.isFinite(parsedPrice) || parsedPrice <= 0) return setError("Максимальная цена должна быть больше нуля, например 200000.")
    if (!Number.isFinite(parsedAge) || parsedAge < 1 || parsedAge > 168) return setError("Свежесть должна быть от 1 до 168 часов.")
    if (!Number.isFinite(parsedScore) || parsedScore < 1 || parsedScore > 10) return setError("Порог оценки должен быть от 1 до 10.")
    if (parsedReference !== null && (!Number.isFinite(parsedReference) || parsedReference <= 0)) return setError("Ориентир цены должен быть больше нуля или пустым.")
    if (!Number.isFinite(parsedDelay) || parsedDelay < 0 || parsedDelay > 10) return setError("Пауза между запросами должна быть от 0 до 10 секунд.")
    if (!Number.isFinite(parsedPages) || parsedPages < 1 || parsedPages > 100) return setError("Страниц выдачи должно быть от 1 до 100 (40 карточек на страницу).")
    if (!Number.isFinite(parsedNav) || parsedNav < 1 || parsedNav > 500) return setError("Предел переходов должен быть от 1 до 500.")
    if (!Number.isFinite(parsedWorkers) || parsedWorkers < 1 || parsedWorkers > 8) return setError("Параллельных запросов к модели должно быть от 1 до 8.")
    if (!hasKey && !key.trim()) return setError("Укажите ключ модели.")
    const next: Config = {
      ...initial,
      query: query.trim(),
      city: city.trim(),
      max_price_kzt: parsedPrice,
      max_age_hours: parsedAge,
      min_score: parsedScore,
      reference_price_kzt: parsedReference,
      request_delay_seconds: parsedDelay,
      max_pages: parsedPages,
      max_navigations: parsedNav,
      desired: desired.split("\n").map((s) => s.trim()).filter(Boolean),
      red_flags: flags.split("\n").map((s) => s.trim()).filter(Boolean),
      ai: {
        ...initial.ai,
        model: model.trim() || initial.ai.model,
        fallback_model: fallbackModel.trim() ? fallbackModel.trim() : null,
        workers: parsedWorkers,
      },
    }
    setSaving(true)
    try {
      await onSave(next, key.trim())
      setKey("")
    } catch (err) {
      setError(err instanceof Error ? err.message : "Не удалось сохранить настройки")
    } finally {
      setSaving(false)
    }
  }

  return <Dialog.Root open={open} onOpenChange={handleOpenChange}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="sheet settings-sheet" onEscapeKeyDown={(event) => { if (required) event.preventDefault() }} onPointerDownOutside={(event) => { if (required) event.preventDefault() }}>
        <div className="sheet-head">
          <strong>{required ? "Настроим ваш поиск" : "Настройки поиска"}</strong>
          {!required && <Dialog.Close asChild><button type="button" className="icon-btn" aria-label="Закрыть"><X size={20} /></button></Dialog.Close>}
        </div>
        <Dialog.Title className="sr-only">{required ? "Настроим ваш поиск" : "Настройки поиска"}</Dialog.Title>
        <Dialog.Description className="sr-only">Укажите, что вы ищете. Настройки можно изменить в любой момент.</Dialog.Description>
        <form className="settings-form" onSubmit={submit}>
          <div className="form-section">Что искать</div>
          <div className="field-grid">
            <label className="field field-wide"><span>Запрос</span><input className="input" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Например, ThinkPad T14" maxLength={120} required /></label>
            <label className="field"><span>Город</span><input className="input" value={city} onChange={(e) => setCity(e.target.value)} placeholder="Алматы" required /></label>
            <label className="field"><span>Макс. цена, ₸</span><input className="input" inputMode="numeric" value={maxPrice} onChange={(e) => setMaxPrice(cleanInt(e.target.value))} placeholder="200000" required /></label>
          </div>

          <div className="form-section">Критерии отбора</div>
          <div className="field-grid">
            <label className="field"><span>Свежесть, часов</span><input className="input" inputMode="numeric" value={maxAge} onChange={(e) => setMaxAge(cleanInt(e.target.value))} /></label>
            <label className="field"><span>Порог оценки (1-10)</span><input className="input" inputMode="numeric" value={minScore} onChange={(e) => setMinScore(cleanInt(e.target.value))} /></label>
            <label className="field field-wide"><span>Ориентир цены, ₸ <small>необязательно - средняя цена этой модели</small></span><input className="input" inputMode="numeric" value={reference} onChange={(e) => setReference(cleanInt(e.target.value))} placeholder="Например, 230000" /></label>
            <label className="field field-wide"><span>Желаемые параметры</span><small>Каждый с новой строки</small><textarea className="input" rows={3} value={desired} onChange={(e) => setDesired(e.target.value)} placeholder={"16 ГБ оперативной памяти\nSSD от 512 ГБ"} /></label>
            <label className="field field-wide"><span>Красные флаги</span><small>Каждый с новой строки</small><textarea className="input" rows={3} value={flags} onChange={(e) => setFlags(e.target.value)} placeholder={"После ремонта\nДефекты экрана"} /></label>
          </div>

          <div className="form-section">Скорость и объём</div>
          <div className="field-grid">
            <label className="field"><span>Пауза между запросами, с</span><input className="input" inputMode="decimal" value={delay} onChange={(e) => setDelay(e.target.value.replace(",", "."))} /></label>
            <label className="field"><span>Страниц выдачи</span><input className="input" inputMode="numeric" value={maxPages} onChange={(e) => setMaxPages(cleanInt(e.target.value))} /></label>
            <label className="field"><span>Предел переходов</span><input className="input" inputMode="numeric" value={maxNav} onChange={(e) => setMaxNav(cleanInt(e.target.value))} /></label>
            <label className="field"><span>Запросов к модели параллельно</span><input className="input" inputMode="numeric" value={workers} onChange={(e) => setWorkers(cleanInt(e.target.value))} /></label>
          </div>
          <p className="form-hint">Одна страница выдачи - 40 объявлений. Больше страниц = дольше поиск и больше нагрузка на OLX.</p>

          <div className="form-section">Модель</div>
          <div className="field-grid">
            <label className="field"><span>Основная модель</span><input className="input" value={model} onChange={(e) => setModel(e.target.value)} /></label>
            <label className="field"><span>Запасная модель</span><small>Если основная не ответит. Пусто - без повторной попытки</small><input className="input" value={fallbackModel} onChange={(e) => setFallbackModel(e.target.value)} placeholder="hy4-flash" /></label>
            <label className="field field-wide"><span>Ключ API {hasKey && <span className="key-status"><Check size={14} /> ключ уже сохранён</span>}</span><input className="input" type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} placeholder={hasKey ? "Оставьте пустым, чтобы сохранить текущий" : "Вставьте ключ"} /></label>
          </div>
          <p className="form-hint" style={{ display: "flex", gap: 6, alignItems: "center" }}><LockKeyhole size={14} />Ключ хранится только на сервере и не отображается после сохранения.</p>

          {required && <p className="form-hint">После сохранения нажмите «Найти объявления» - или включите «Следить», и бот будет присылать новые интересные объявления с фото.</p>}
          {error && <p className="form-error" role="alert">{error}</p>}
          {isAdmin && onListUsers && onSetAccess && <AccessAdmin onListUsers={onListUsers} onSetAccess={onSetAccess} />}
          <div style={{ position: "sticky", bottom: 0, background: "var(--bg)", padding: "16px 0 8px", display: "flex", gap: 10 }}>
            {!required && <Button variant="outline" type="button" onClick={onClose} style={{ minHeight: 52 }}>Отмена</Button>}
            <button type="submit" className="btn btn-primary" disabled={saving}>{saving ? "Сохраняем…" : "Сохранить настройки"} <ArrowRight size={18} /></button>
          </div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
