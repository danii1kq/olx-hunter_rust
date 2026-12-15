import { useEffect, useMemo, useRef, useState } from "react"
import * as Dialog from "@radix-ui/react-dialog"
import { Check, ChevronDown, ChevronLeft, ChevronRight, LockKeyhole, X } from "lucide-react"
import { defaultConfig, type AccessUser, type AdminStats, type CategoryNode, type CategorySuggestion, type Config, type SavedProfile } from "../types"

type Props = {
  open: boolean
  required: boolean
  config: Config | null
  hasKey: boolean
  telegram: boolean
  returnFocus: () => void
  watching?: boolean
  isAdmin?: boolean
  categories?: CategoryNode[]
  onSuggestCategory?: (q: string) => Promise<CategorySuggestion | null>
  onListUsers?: () => Promise<AccessUser[]>
  onSetAccess?: (userId: number, access: boolean) => Promise<void>
  onLoadStats?: () => Promise<AdminStats>
  savedProfiles?: SavedProfile[]
  onSaveProfile?: (name: string, config: Config) => Promise<void>
  onDeleteProfile?: (id: number) => Promise<void>
  onClose: () => void
  onSave: (config: Config, key: string, restart?: boolean) => Promise<void>
}

function cleanInt(value: string): string {
  return value.replace(/\D/g, "").replace(/^0+(?=\d)/, "")
}

function AccessAdmin({ onListUsers, onSetAccess }: { onListUsers: () => Promise<AccessUser[]>; onSetAccess: (userId: number, access: boolean) => Promise<void> }) {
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
          <span>{user.first_name ?? "Без имени"}{user.username ? ` @${user.username}` : ""} · {user.user_id}</span>
          <button type="button" className="btn btn-outline" disabled={busyId !== null} onClick={() => void toggle(user)}>
            {busyId === user.user_id ? "Сохраняем…" : user.access ? "Отозвать" : "Выдать доступ"}
          </button>
        </div>)}
  </div>
}

function AdminStatsPanel({ onLoadStats }: { onLoadStats: () => Promise<AdminStats> }) {
  const [stats, setStats] = useState<AdminStats | null>(null)
  const [error, setError] = useState("")
  async function reload() {
    setError("")
    try { setStats(await onLoadStats()) } catch { setError("Не удалось загрузить статистику сервиса.") }
  }
  useEffect(() => { void reload() }, [])
  const mapLine = (label: string, values?: Record<string, number>) => {
    const entries = Object.entries(values ?? {})
    return `${label}: ${entries.length ? entries.map(([key, value]) => `${key} ${value}`).join(", ") : "нет"}`
  }
  return <div className="access-admin admin-stats">
    <h3 className="form-section">Статистика сервиса</h3>
    {error && <div className="form-error" role="alert">{error} <button type="button" className="btn btn-outline" onClick={() => void reload()}>Обновить</button></div>}
    {stats === null ? !error && <p className="form-hint" role="status">Загружаем статистику…</p> : <>
      <p className="form-hint">Запросов к модели сегодня: {stats.attempts_today} · в очереди анализа: {stats.pending_queue}{stats.avg_model_ms ? ` · среднее время ${Math.round(stats.avg_model_ms)} мс` : ""}</p>
      {stats.attempts_by_outcome && <p className="form-hint">{mapLine("Исходы запросов", stats.attempts_by_outcome)}</p>}
      {stats.answered_models && <p className="form-hint">{mapLine("Ответившие модели", stats.answered_models)}</p>}
      {stats.fallback_reasons && <p className="form-hint">{mapLine("Причины fallback", stats.fallback_reasons)}</p>}
      <p className="form-hint">{mapLine("Telegram outbox", stats.outbox)}</p>
      {stats.webhook_outbox && <p className="form-hint">{mapLine("Webhook outbox", stats.webhook_outbox)}</p>}
      <p className="form-hint">{mapLine("Запуски", stats.runs)}</p>
      <p className="form-hint">Активных наблюдений: {stats.active_watches.length}{stats.active_watches.length > 0 ? ` (${stats.active_watches.map((item) => `#${item.owner_user_id}: ${item.interval_seconds} с`).join(", ")})` : ""}</p>
      <button type="button" className="btn btn-outline btn-small" onClick={() => void reload()}>Обновить статистику</button>
    </>}
  </div>
}

export function Settings({ open, required, config, hasKey, telegram, returnFocus, watching = false, isAdmin = false, categories = [], onSuggestCategory, onListUsers, onSetAccess, onLoadStats, savedProfiles = [], onSaveProfile, onDeleteProfile, onClose, onSave }: Props) {
  const initial = config ?? defaultConfig
  const [query, setQuery] = useState(initial.query)
  const [city, setCity] = useState(initial.city)
  const [maxPrice, setMaxPrice] = useState(initial.max_price_kzt ? String(initial.max_price_kzt) : "")
  const [minPrice, setMinPrice] = useState(initial.min_price_kzt ? String(initial.min_price_kzt) : "")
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
  const [requiredKeywords, setRequiredKeywords] = useState((initial.required_keywords ?? []).join("\n"))
  const [excludedKeywords, setExcludedKeywords] = useState((initial.excluded_keywords ?? []).join("\n"))
  const [condition, setCondition] = useState<"" | "new" | "used">(initial.condition ?? "")
  const [watchInterval, setWatchInterval] = useState(String(initial.watch_interval_seconds ?? 120))
  const [categoryId, setCategoryId] = useState<number | null>(initial.category_id ?? null)
  const [pickerOpen, setPickerOpen] = useState(false)
  const [pickerParent, setPickerParent] = useState(0)
  const [pickerSearch, setPickerSearch] = useState("")
  const [suggestion, setSuggestion] = useState<CategorySuggestion | null>(null)
  const [dismissedFor, setDismissedFor] = useState("")
  const categoryIdRef = useRef(categoryId)
  useEffect(() => { categoryIdRef.current = categoryId }, [categoryId])

  const categoryById = useMemo(() => new Map(categories.map((c) => [c.id, c])), [categories])
  const childrenByParent = useMemo(() => {
    const map = new Map<number, CategoryNode[]>()
    for (const c of categories) {
      const list = map.get(c.parent_id) ?? []
      list.push(c)
      map.set(c.parent_id, list)
    }
    return map
  }, [categories])

  function categoryPath(id: number | null): string {
    if (!id) return ""
    const parts: string[] = []
    let cur = categoryById.get(id)
    let guard = 0
    while (cur && guard++ < 8) {
      parts.unshift(cur.name)
      cur = cur.parent_id ? categoryById.get(cur.parent_id) : undefined
    }
    return parts.join(" / ")
  }

  useEffect(() => {
    if (!onSuggestCategory) return
    let active = true
    const q = query.trim()
    if (!q) { setSuggestion(null); return }
    setSuggestion(null)
    const timer = setTimeout(() => {
      void onSuggestCategory(q)
        .then((s) => { if (active) setSuggestion(s?.category_id && s.category_id !== categoryIdRef.current ? s : null) })
        .catch(() => { if (active) setSuggestion(null) })
    }, 400)
    return () => { active = false; clearTimeout(timer) }
  }, [query, onSuggestCategory])
  const [key, setKey] = useState("")
  const [error, setError] = useState("")
  const [saving, setSaving] = useState(false)
  const [initialSnapshot] = useState(() => JSON.stringify({ query: initial.query, city: initial.city, maxPrice: initial.max_price_kzt ? String(initial.max_price_kzt) : "", minPrice: initial.min_price_kzt ? String(initial.min_price_kzt) : "", maxAge: String(initial.max_age_hours), minScore: String(initial.min_score), reference: initial.reference_price_kzt ? String(initial.reference_price_kzt) : "", delay: String(initial.request_delay_seconds), maxPages: String(initial.max_pages), maxNav: String(initial.max_navigations), workers: String(initial.ai.workers), model: initial.ai.model, fallbackModel: initial.ai.fallback_model ?? "", desired: (config?.desired ?? []).join("\n"), flags: (config?.red_flags ?? []).join("\n"), requiredKeywords: (initial.required_keywords ?? []).join("\n"), excludedKeywords: (initial.excluded_keywords ?? []).join("\n"), condition: initial.condition ?? "", watchInterval: String(initial.watch_interval_seconds ?? 120), categoryId: initial.category_id ?? null }))
  const dirty = !!key || JSON.stringify({ query, city, maxPrice, minPrice, maxAge, minScore, reference, delay, maxPages, maxNav, workers, model, fallbackModel, desired, flags, requiredKeywords, excludedKeywords, condition, watchInterval, categoryId }) !== initialSnapshot

  function handleOpenChange(next: boolean) {
    if (next || saving) return
    if (pickerOpen) { setPickerOpen(false); return }
    if (!required && dirty && !window.confirm("Закрыть без сохранения изменений?")) return
    if (!next && !required) onClose()
  }

  const [profileName, setProfileName] = useState("")
  const [profileNotice, setProfileNotice] = useState("")

  function buildConfig(): Config | string {
    const parsedMaxPrice = maxPrice.trim() ? Number.parseInt(maxPrice, 10) : null
    const parsedMinPrice = minPrice.trim() ? Number.parseInt(minPrice, 10) : null
    const parsedAge = Number.parseInt(maxAge, 10)
    const parsedScore = Number.parseInt(minScore, 10)
    const parsedReference = reference.trim() ? Number.parseInt(reference, 10) : null
    const parsedDelay = Number.parseFloat(delay.replace(",", "."))
    const parsedPages = Number.parseInt(maxPages, 10)
    const parsedNav = Number.parseInt(maxNav, 10)
    const parsedWorkers = Number.parseInt(workers, 10)
    const parsedWatchInterval = Number.parseInt(watchInterval, 10)
    if (!query.trim()) return "???????, ??? ?? ?????."
    if (!city.trim()) return "??????? ?????."
    if (parsedMinPrice !== null && (!Number.isFinite(parsedMinPrice) || parsedMinPrice <= 0)) return "???? ???? ?????? ???? ?????? ???? ??? ?????? - ??? ?????? ???????."
    if (parsedMaxPrice !== null && (!Number.isFinite(parsedMaxPrice) || parsedMaxPrice <= 0)) return "???? ???? ?????? ???? ?????? ???? ??? ?????? - ??? ??????? ???????."
    if (parsedMinPrice !== null && parsedMaxPrice !== null && parsedMinPrice > parsedMaxPrice) return "???? ???? ?? ?????? ???? ?????? ???? ????."
    if (!Number.isFinite(parsedAge) || parsedAge < 1 || parsedAge > 168) return "???????? ?????? ???? ?? 1 ?? 168 ?????."
    if (!Number.isFinite(parsedScore) || parsedScore < 1 || parsedScore > 10) return "????? ?????? ?????? ???? ?? 1 ?? 10."
    if (parsedReference !== null && (!Number.isFinite(parsedReference) || parsedReference <= 0)) return "???????? ???? ?????? ???? ?????? ???? ??? ??????."
    if (!Number.isFinite(parsedDelay) || parsedDelay < 0 || parsedDelay > 10) return "????? ????? ????????? ?????? ???? ?? 0 ?? 10 ??????."
    if (!Number.isFinite(parsedPages) || parsedPages < 1 || parsedPages > 100) return "??????? ?????? ?????? ???? ?? 1 ?? 100 (50 ???????? ?? ????????)."
    if (!Number.isFinite(parsedNav) || parsedNav < 1 || parsedNav > 500) return "?????? ????????? ?????? ???? ?? 1 ?? 500."
    if (!Number.isFinite(parsedWorkers) || parsedWorkers < 1 || parsedWorkers > 16) return "???????????? ???????? ? ?????? ?????? ???? ?? 1 ?? 16."
    if (!Number.isFinite(parsedWatchInterval) || parsedWatchInterval < 15 || parsedWatchInterval > 3600) return "???????? ?????????? ?????? ???? ?? 15 ?? 3600 ??????."
    if (!telegram && !hasKey && !key.trim()) return "??????? ???? ?????? ? ??????? ???????????????."
    return {
      ...initial,
      query: query.trim(),
      city: city.trim(),
      min_price_kzt: parsedMinPrice,
      max_price_kzt: parsedMaxPrice,
      max_age_hours: parsedAge,
      min_score: parsedScore,
      reference_price_kzt: parsedReference,
      category_id: categoryId,
      request_delay_seconds: parsedDelay,
      max_pages: parsedPages,
      max_navigations: parsedNav,
      watch_interval_seconds: parsedWatchInterval,
      desired: desired.split("\n").map((s) => s.trim()).filter(Boolean),
      red_flags: flags.split("\n").map((s) => s.trim()).filter(Boolean),
      required_keywords: requiredKeywords.split("\n").map((s) => s.trim()).filter(Boolean),
      excluded_keywords: excludedKeywords.split("\n").map((s) => s.trim()).filter(Boolean),
      condition: condition || null,
      ai: {
        ...initial.ai,
        model: model.trim() || initial.ai.model,
        fallback_model: fallbackModel.trim() ? fallbackModel.trim() : null,
        workers: parsedWorkers,
      },
    }
  }

  function applyProfile(profile: Config) {
    setQuery(profile.query)
    setCity(profile.city)
    setMaxPrice(profile.max_price_kzt ? String(profile.max_price_kzt) : "")
    setMinPrice(profile.min_price_kzt ? String(profile.min_price_kzt) : "")
    setMaxAge(String(profile.max_age_hours))
    setMinScore(String(profile.min_score))
    setReference(profile.reference_price_kzt ? String(profile.reference_price_kzt) : "")
    setDelay(String(profile.request_delay_seconds))
    setMaxPages(String(profile.max_pages))
    setMaxNav(String(profile.max_navigations))
    setWorkers(String(profile.ai.workers))
    setModel(profile.ai.model)
    setFallbackModel(profile.ai.fallback_model ?? "")
    setDesired((profile.desired ?? []).join("\n"))
    setFlags((profile.red_flags ?? []).join("\n"))
    setRequiredKeywords((profile.required_keywords ?? []).join("\n"))
    setExcludedKeywords((profile.excluded_keywords ?? []).join("\n"))
    setCondition(profile.condition ?? "")
    setWatchInterval(String(profile.watch_interval_seconds ?? 120))
    setCategoryId(profile.category_id ?? null)
    setProfileNotice("??????? ???????? ? ?????. ??????? ?????????? ??????????, ????? ????????? ???.")
    setError("")
  }

  async function persistProfile() {
    if (!onSaveProfile || saving) return
    setError("")
    setProfileNotice("")
    const name = profileName.trim()
    if (!name) { setError("??????? ???????? ???????."); return }
    const built = buildConfig()
    if (typeof built === "string") { setError(built); return }
    setSaving(true)
    try {
      await onSaveProfile(name, built)
      setProfileName("")
      setProfileNotice(`??????? ?${name}? ????????.`)
    } catch (err) {
      setError(err instanceof Error ? err.message : "?? ??????? ????????? ???????")
    } finally {
      setSaving(false)
    }
  }

  async function removeProfile(id: number) {
    if (!onDeleteProfile) return
    setError("")
    try { await onDeleteProfile(id) } catch (err) { setError(err instanceof Error ? err.message : "?? ??????? ??????? ???????") }
  }

  async function submit(restart = false) {
    if (saving) return
    setError("")
    const built = buildConfig()
    if (typeof built === "string") { setError(built); return }
    setSaving(true)
    try {
      await onSave(built, key.trim(), restart)
      setKey("")
    } catch (err) {
      setError(err instanceof Error ? err.message : "?? ??????? ????????? ?????????")
    } finally {
      setSaving(false)
    }
  }

  return <Dialog.Root open={open} onOpenChange={handleOpenChange}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="sheet settings-sheet" onEscapeKeyDown={(event) => {
        event.preventDefault()
        handleOpenChange(false)
      }} onPointerDownOutside={(event) => { if (required || saving) event.preventDefault() }}
      onOpenAutoFocus={(event) => { event.preventDefault(); event.currentTarget instanceof HTMLElement && event.currentTarget.focus() }}
      onCloseAutoFocus={(event) => { event.preventDefault(); returnFocus() }}>
        <div className="sheet-head">
          <div><Dialog.Title>{required ? "Настроим поиск" : "Настройки поиска"}</Dialog.Title>
          <Dialog.Description>Что искать на OLX и по каким критериям отбирать объявления.</Dialog.Description></div>
          {!required && <Dialog.Close asChild><button type="button" className="icon-btn" disabled={saving} aria-label="Закрыть"><X size={20} /></button></Dialog.Close>}
        </div>
        <form className="settings-form" onSubmit={(event) => { event.preventDefault(); void submit(false) }}>
          <div className="sheet-scroll settings-fields">
          <div className="field-grid">
            <label className="field field-wide"><span>Запрос</span><input className="input" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Например, ThinkPad T14" maxLength={120} required /></label>
            <label className="field field-wide"><span>Город</span><input className="input" value={city} onChange={(e) => setCity(e.target.value)} placeholder="Алматы" required /></label>
            <label className="field"><span>Цена от, ₸ <small>необязательно</small></span><input className="input" inputMode="numeric" value={minPrice} onChange={(e) => setMinPrice(cleanInt(e.target.value))} placeholder="Без нижней границы" /></label>
            <label className="field"><span>Цена до, ₸ <small>необязательно</small></span><input className="input" inputMode="numeric" value={maxPrice} onChange={(e) => setMaxPrice(cleanInt(e.target.value))} placeholder="Без верхней границы" /></label>
          </div>

          <div className="field">
            <span>Категория OLX</span>
            <button type="button" className="input category-input" onClick={() => setPickerOpen((v) => !v)} aria-expanded={pickerOpen}>
              <span>{categoryPath(categoryId) || (categoryId ? `Категория ${categoryId}` : "Выбирать автоматически")}</span>
              <ChevronDown size={18} />
            </button>
          </div>
          {suggestion?.category_id && categoryId === null && dismissedFor !== query.trim() && (
            <div className="suggest-chip" role="status">
              <span>Похоже на «{suggestion.path?.join(" / ") ?? suggestion.name}»</span>
              <button type="button" className="btn btn-outline btn-small" onClick={() => setCategoryId(suggestion.category_id)}>Выбрать</button>
              <button type="button" className="btn btn-ghost btn-small" onClick={() => setDismissedFor(query.trim())}>Скрыть</button>
            </div>
          )}
          {pickerOpen && (
            <div className="category-panel">
              <div className="category-panel-tools">
                {pickerParent !== 0 && (
                  <button type="button" className="btn btn-ghost btn-small" onClick={() => setPickerParent(categoryById.get(pickerParent)?.parent_id ?? 0)}>
                    <ChevronLeft size={16} /> Назад
                  </button>
                )}
                <input className="input" value={pickerSearch} onChange={(e) => setPickerSearch(e.target.value)} placeholder="Найти категорию, например телефоны" aria-label="Поиск категории" />
              </div>
              <div className="category-list">
                <button type="button" className="category-row" onClick={() => { setCategoryId(null); setPickerOpen(false) }}>
                  <span>Выбирать автоматически</span>
                  {categoryId === null && <Check size={17} className="category-row-check" />}
                </button>
                {pickerSearch.trim()
                  ? categories
                      .filter((c) => c.name.toLowerCase().includes(pickerSearch.trim().toLowerCase()))
                      .slice(0, 40)
                      .map((c) => (
                        <button type="button" className="category-row" key={c.id} onClick={() => { setCategoryId(c.id); setPickerOpen(false) }}>
                          <span className="category-row-main">{c.name}<small className="category-row-path">{categoryPath(c.id)}</small></span>
                          {categoryId === c.id && <Check size={17} className="category-row-check" />}
                        </button>
                      ))
                  : (childrenByParent.get(pickerParent) ?? []).map((c) => {
                      const hasChildren = (childrenByParent.get(c.id) ?? []).length > 0
                      return (
                        <div className="category-row" key={c.id}>
                          <button
                            type="button"
                            className="category-row-main"
                            onClick={() => { if (hasChildren) setPickerParent(c.id); else { setCategoryId(c.id); setPickerOpen(false) } }}
                          >
                            <span>{c.name}</span>
                            {hasChildren && <ChevronRight size={17} className="category-row-chevron" />}
                          </button>
                          {hasChildren && (
                            <button type="button" className="btn btn-ghost btn-small" onClick={() => { setCategoryId(c.id); setPickerOpen(false) }}>Выбрать</button>
                          )}
                          {categoryId === c.id && <Check size={17} className="category-row-check" />}
                        </div>
                      )
                    })}
                {pickerSearch.trim() && categories.filter((c) => c.name.toLowerCase().includes(pickerSearch.trim().toLowerCase())).length === 0 && (
                  <p className="form-hint category-empty">Ничего не нашлось</p>
                )}
                {!pickerSearch.trim() && (childrenByParent.get(pickerParent) ?? []).length === 0 && pickerParent !== 0 && (
                  <p className="form-hint category-empty">Вложенных категорий нет - нажмите «Выбрать» выше или на строку</p>
                )}
              </div>
            </div>
          )}

          <details className="advanced-settings">
          <summary>Дополнительно <ChevronDown size={18} /></summary>
          <h3 className="form-section">Критерии отбора</h3>
          <div className="field-grid">
            <label className="field"><span>Свежесть, часов</span><input className="input" inputMode="numeric" value={maxAge} onChange={(e) => setMaxAge(cleanInt(e.target.value))} /></label>
            <label className="field"><span>Порог оценки (1-10)</span><input className="input" inputMode="numeric" value={minScore} onChange={(e) => setMinScore(cleanInt(e.target.value))} /></label>
            <label className="field field-wide"><span>Ориентир цены, ₸ <small>необязательно - средняя цена этой модели</small></span><input className="input" inputMode="numeric" value={reference} onChange={(e) => setReference(cleanInt(e.target.value))} placeholder="Например, 230000" /></label>
            <label className="field field-wide"><span>Желаемые параметры</span><small>Каждый с новой строки</small><textarea className="input" rows={3} value={desired} onChange={(e) => setDesired(e.target.value)} placeholder={"16 ГБ оперативной памяти\nSSD от 512 ГБ"} /></label>
            <label className="field field-wide"><span>Красные флаги</span><small>Каждый с новой строки</small><textarea className="input" rows={3} value={flags} onChange={(e) => setFlags(e.target.value)} placeholder={"После ремонта\nДефекты экрана"} /></label>
            <label className="field field-wide"><span>Обязательные слова <small>объявление без них отсеивается до ИИ</small></span><textarea className="input" rows={2} value={requiredKeywords} onChange={(e) => setRequiredKeywords(e.target.value)} placeholder={"128gb\nАлматы"} /></label>
            <label className="field field-wide"><span>Исключающие слова <small>аксессуары и запчасти отсеиваются автоматически</small></span><textarea className="input" rows={2} value={excludedKeywords} onChange={(e) => setExcludedKeywords(e.target.value)} placeholder={"реплика\nобмен"} /></label>
            <label className="field field-wide"><span>Состояние товара</span>
              <select className="input" value={condition} onChange={(e) => setCondition(e.target.value as "" | "new" | "used")}>
                <option value="">Любое</option>
                <option value="new">Новый</option>
                <option value="used">Б/у</option>
              </select>
            </label>
          </div>

          <h3 className="form-section">Скорость и объём</h3>
          <div className="field-grid">
            <label className="field"><span>Интервал наблюдения, с</span><input className="input" inputMode="numeric" value={watchInterval} onChange={(e) => setWatchInterval(cleanInt(e.target.value))} /></label>
            <label className="field"><span>Пауза между запросами, с</span><input className="input" inputMode="decimal" value={delay} onChange={(e) => setDelay(e.target.value.replace(",", "."))} /></label>
            <label className="field"><span>Страниц выдачи</span><input className="input" inputMode="numeric" value={maxPages} onChange={(e) => setMaxPages(cleanInt(e.target.value))} /></label>
            <label className="field"><span>Предел переходов</span><input className="input" inputMode="numeric" value={maxNav} onChange={(e) => setMaxNav(cleanInt(e.target.value))} /></label>
            <label className="field"><span>Запросов к модели параллельно</span><input className="input" inputMode="numeric" value={workers} onChange={(e) => setWorkers(cleanInt(e.target.value))} /></label>
          </div>
          <p className="form-hint">Одна страница выдачи - 50 объявлений. Больше страниц = дольше поиск и больше нагрузка на OLX.</p>

          <h3 className="form-section">Модель</h3>
          <div className="field-grid">
            <label className="field"><span>Основная модель</span><input className="input" value={model} onChange={(e) => setModel(e.target.value)} /></label>
            <label className="field"><span>Запасная модель</span><small>Если основная не ответит. Пусто - без повторной попытки</small><input className="input" value={fallbackModel} onChange={(e) => setFallbackModel(e.target.value)} placeholder="hy4-flash" /></label>
            {!telegram && <label className="field field-wide"><span>Ключ API {hasKey && <span className="key-status"><Check size={14} /> ключ сохранён</span>}</span><input className="input" type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} placeholder={hasKey ? "Оставьте пустым, чтобы сохранить текущий" : "Вставьте ключ"} /></label>}
          </div>
          {telegram && <p className="form-hint with-icon"><LockKeyhole size={15} />Ключ модели задаётся на сервере.</p>}
          </details>

          {(onSaveProfile || savedProfiles.length > 0) && <details className="advanced-settings">
            <summary>??????????? ??????? <ChevronDown size={18} /></summary>
            {profileNotice && <p className="form-hint" role="status">{profileNotice}</p>}
            {onSaveProfile && <div className="profile-save-row">
              <label className="field"><span>???????? ???????</span><input className="input" value={profileName} maxLength={80} onChange={(e) => setProfileName(e.target.value)} placeholder="????????, ThinkPad ?? 200 ???." /></label>
              <button type="button" className="btn btn-outline" disabled={saving} onClick={() => void persistProfile()}>????????? ??????? ???????</button>
            </div>}
            {savedProfiles.length === 0 ? <p className="form-hint">??????????? ???????? ???? ???.</p> : savedProfiles.map((saved) => <div className="access-row" key={saved.id}>
              <span>{saved.name}{saved.profile?.query ? ` ? ${saved.profile.query}` : ""}{saved.profile?.city ? ` ? ${saved.profile.city}` : ""}</span>
              <span className="profile-actions">
                <button type="button" className="btn btn-outline btn-small" onClick={() => applyProfile(saved.profile)}>?????????</button>
                <button type="button" className="btn btn-ghost btn-small" onClick={() => void removeProfile(saved.id)}>???????</button>
              </span>
            </div>)}
          </details>}
          {isAdmin && ((onListUsers && onSetAccess) || onLoadStats) && <details className="advanced-settings">
            <summary>Администрирование <ChevronDown size={18} /></summary>
            {onListUsers && onSetAccess && <AccessAdmin onListUsers={onListUsers} onSetAccess={onSetAccess} />}
            {onLoadStats && <AdminStatsPanel onLoadStats={onLoadStats} />}
          </details>}
          </div>
          <div className="sheet-footer settings-actions">
            {error && <p className="form-error" role="alert">{error}</p>}
            {watching && <button type="button" className="btn btn-outline" disabled={saving} onClick={() => void submit(true)}>
              {saving ? "Сохраняем…" : "Сохранить и перезапустить наблюдение"}
            </button>}
            <button type="submit" className="btn btn-primary" disabled={saving}>{saving ? "Сохраняем…" : "Сохранить настройки"}</button>
          </div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
