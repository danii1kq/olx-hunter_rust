import { AccessAdmin, AdminStatsPanel } from "./Admin"
import { useEffect, useMemo, useRef, useState } from "react"
import * as Dialog from "@radix-ui/react-dialog"
import { Check, ChevronDown, ChevronLeft, ChevronRight, LockKeyhole, X, UserRoundCog, Trash2, FolderOpen, ListChecks, ScanLine, Radar, PawPrint, Settings2 } from "lucide-react"
import { defaultConfig, type AccessUser, type AdminStats, type CategoryNode, type CategorySuggestion, type Config, type SavedProfile } from "../types"

type Props = {
  open: boolean
  required: boolean
  config: Config | null
  hasKey: boolean
  telegram: boolean
  returnFocus: () => void
  watching?: boolean
  activeConfig?: Config | null
  profileIssue?: boolean
  startWithProfiles?: boolean
  isAdmin?: boolean
  categories?: CategoryNode[]
  onSuggestCategory?: (q: string) => Promise<CategorySuggestion | null>
  onListUsers?: () => Promise<AccessUser[]>
  onSetAccess?: (userId: number, access: boolean) => Promise<void>
  onLoadStats?: () => Promise<AdminStats>
  savedProfiles?: SavedProfile[]
  onSaveProfile?: (name: string, config: Config) => Promise<void>
  onDeleteProfile?: (id: number) => Promise<void>
  onPets: () => void
  onClose: () => void
  onSave: (config: Config, key: string, restart?: boolean) => Promise<void>
}

function cleanInt(value: string): string {
  return value.replace(/\D/g, "").replace(/^0+(?=\d)/, "")
}

export function Settings({ activeConfig, profileIssue, startWithProfiles, open, required, config, hasKey, telegram, returnFocus, watching = false, isAdmin = false, categories = [], onSuggestCategory, onListUsers, onSetAccess, onLoadStats, savedProfiles = [], onSaveProfile, onDeleteProfile, onPets, onClose, onSave }: Props) {
  const [screen, setScreen] = useState<"edit" | "profiles" | "admin">(startWithProfiles ? "profiles" : "edit")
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
    if (screen !== "edit" && !(screen === "profiles" && startWithProfiles && !dirty)) { setScreen("edit"); return }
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
    const parsedDelay = delay.trim() ? Number(delay.replace(",", ".")) : NaN
    const parsedPages = Number.parseInt(maxPages, 10)
    const parsedNav = Number.parseInt(maxNav, 10)
    const parsedWorkers = Number.parseInt(workers, 10)
    const parsedWatchInterval = Number.parseInt(watchInterval, 10)
    if (!query.trim()) return "Укажите, что хотите найти."
    if (!city.trim()) return "Укажите город."
    const primary = model.trim() || defaultConfig.ai.model
    const fallback = fallbackModel.trim() || null
    if (primary === fallback) return "Запасная модель должна отличаться от основной. Можно оставить поле пустым."
    if ([primary, fallback].includes("muse-ember-1.1-free")) return "Эта модель отключена. Выберите hy4-flash или другую доступную модель."
    if (parsedMinPrice !== null && (!Number.isFinite(parsedMinPrice) || parsedMinPrice <= 0)) return "Укажите положительную минимальную цену или оставьте поле пустым."
    if (parsedMaxPrice !== null && (!Number.isFinite(parsedMaxPrice) || parsedMaxPrice <= 0)) return "Укажите положительную максимальную цену или оставьте поле пустым."
    if (parsedMinPrice !== null && parsedMaxPrice !== null && parsedMinPrice > parsedMaxPrice) return "Минимальная цена больше максимальной."
    if (!Number.isFinite(parsedAge) || parsedAge < 1 || parsedAge > 168) return "Свежесть должна быть от 1 до 168 часов."
    if (!Number.isFinite(parsedScore) || parsedScore < 1 || parsedScore > 10) return "Укажите оценку от 1 до 10."
    if (parsedReference !== null && (!Number.isFinite(parsedReference) || parsedReference <= 0)) return "Укажите положительный ориентир цены или оставьте поле пустым."
    if (!Number.isFinite(parsedDelay) || parsedDelay < 0 || parsedDelay > 10) return "Пауза между запросами должна быть от 0 до 10 секунд."
    if (!Number.isFinite(parsedPages) || parsedPages < 1 || parsedPages > 100) return "Укажите от 1 до 100 страниц."
    if (!Number.isFinite(parsedNav) || parsedNav < 1 || parsedNav > 500) return "Укажите от 1 до 500 переходов."
    if (!Number.isFinite(parsedWorkers) || parsedWorkers < 1 || parsedWorkers > 16) return "Укажите от 1 до 16 параллельных запросов."
    if (!Number.isFinite(parsedWatchInterval) || parsedWatchInterval < 15 || parsedWatchInterval > 3600) return "Интервал наблюдения должен быть от 15 до 3600 секунд."
    if (!telegram && !hasKey && !key.trim()) return "Добавьте ключ API в разделе «Расширенные»."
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
        model: primary,
        fallback_model: fallback,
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
    setScreen("edit")
    setPickerOpen(false)
    setProfileNotice("Профиль загружен. Проверьте условия и сохраните изменения.")
    setError("")
  }

  async function persistProfile() {
    if (!onSaveProfile || saving) return
    setError("")
    setProfileNotice("")
    const name = profileName.trim()
    if (!name) { setError("Введите название профиля."); return }
    const built = buildConfig()
    if (typeof built === "string") { setError(built); return }
    setSaving(true)
    try {
      await onSaveProfile(name, built)
      setProfileName("")
      setProfileNotice(`Профиль «${name}» сохранён.`)
    } catch (err) {
      setError(err instanceof Error ? err.message : "Не удалось сохранить профиль.")
    } finally {
      setSaving(false)
    }
  }

  async function removeProfile(id: number) {
    if (!onDeleteProfile || !window.confirm("Удалить сохранённый профиль? Текущий поиск продолжится.")) return
    setError("")
    try { await onDeleteProfile(id) } catch (err) { setError(err instanceof Error ? err.message : "Не удалось удалить профиль.") }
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
      setError(err instanceof Error ? err.message : "Не удалось сохранить профиль.??")
    } finally {
      setSaving(false)
    }
  }

  return <Dialog.Root open={open} onOpenChange={handleOpenChange}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className={"sheet settings-sheet" + (required ? " setup-sheet" : "")} onEscapeKeyDown={(event) => {
        event.preventDefault()
        handleOpenChange(false)
      }} onPointerDownOutside={(event) => { if (required || saving) event.preventDefault() }}
      onOpenAutoFocus={(event) => { event.preventDefault(); event.currentTarget instanceof HTMLElement && event.currentTarget.focus() }}
      onCloseAutoFocus={(event) => { event.preventDefault(); returnFocus() }}>
        <div className="sheet-head">
          {screen !== "edit" && <button className="icon-btn" type="button" aria-label="Назад" onClick={() => setScreen("edit")}><ChevronLeft /></button>}
          <div>{required && <div className="setup-brand"><Radar size={19} /> OLX Hunter</div>}<Dialog.Title>{screen === "admin" ? "Администрирование" : screen === "profiles" ? "Мои поиски" : required ? "Первый поиск" : "Настройки поиска"}</Dialog.Title>
          <Dialog.Description className="sr-only">Параметры поиска и сохранённые профили</Dialog.Description></div>
          {!required && <button type="button" className="icon-btn" disabled={saving} aria-label="Закрыть" onClick={() => {
            if (!dirty || window.confirm("Закрыть без сохранения изменений?")) onClose()
          }}><X size={20} /></button>}
        </div>
        {screen === "admin" && isAdmin ? <div className="sheet-scroll settings-fields">
          {onLoadStats && <AdminStatsPanel onLoadStats={onLoadStats} />}
          {onListUsers && onSetAccess && <AccessAdmin onListUsers={onListUsers} onSetAccess={onSetAccess} />}
        </div> : screen === "profiles" ? <div className="sheet-scroll settings-fields">
          {activeConfig && <div className="active-profile">
            <span>Сейчас следим</span><strong>{activeConfig.query} · {activeConfig.city}</strong>
            <button className="btn btn-ghost" onClick={() => applyProfile(activeConfig)}>Редактировать</button>
          </div>}
          <button className="btn btn-outline" onClick={() => setScreen("edit")}>Настроить поиск<ChevronRight size={17} /></button>
          <h3>Сохранённые профили</h3>
          {profileIssue ? <p role="alert" className="form-error">Не удалось загрузить профили. Откройте раздел ещё раз.</p>
            : !savedProfiles.length && <p className="form-hint">Сохраните условия под своим названием, чтобы быстро переключаться между поисками.</p>}
          {savedProfiles.map(saved => <div key={saved.id} className="profile-option">
            <button type="button" disabled={!saved.profile || saving} onClick={() => applyProfile(saved.profile)}>
              <strong>{saved.name}</strong><small>{saved.profile?.query} · {saved.profile?.city}</small>
            </button>
            <button className="icon-btn" aria-label={"Удалить профиль " + saved.name} disabled={saving}
              onClick={() => void removeProfile(saved.id)}><Trash2 size={18} /></button>
          </div>)}
          {onSaveProfile && <form className="profile-save" onSubmit={event => { event.preventDefault(); void persistProfile() }}>
            <label className="field"><span>Сохранить текущие настройки</span>
              <small>{query} · {city}</small><input className="input" aria-label="Название профиля" value={profileName} maxLength={80}
                onChange={e => setProfileName(e.target.value)} placeholder="Например, ноутбук до 200 тыс." /></label>
            <button className="btn btn-primary" disabled={saving}>Сохранить профиль</button>
          </form>}
          {profileNotice && <p className="form-hint" role="status">{profileNotice}</p>}
          {error && <p className="form-error" role="alert">{error}</p>}
        </div> : <form className="settings-form" noValidate onSubmit={event => { event.preventDefault(); void submit(watching) }}>
          <div className="sheet-scroll settings-fields">
          {activeConfig && (query !== activeConfig.query || city !== activeConfig.city) &&
            <p className="form-hint">Сейчас ищем «{activeConfig.query}» в городе {activeConfig.city}. Новые условия вступят в силу после перезапуска.</p>}
          {required && <>
            <button className="settings-link" type="button" disabled={saving}
              onClick={() => { if (!dirty || window.confirm("Перейти к питомцам без сохранения настроек товара?")) onPets() }}>
              <PawPrint size={19} />Ищу кошку в Алматы<ChevronRight size={18} />
            </button>
            <p className="setup-intro">Для поиска товаров укажите запрос, город и бюджет.</p>
          </>}
          {!required && <button className="settings-link" type="button" onClick={() => { setScreen("profiles"); setProfileNotice(""); setError("") }}>
            <FolderOpen size={19} /> Мои поиски <ChevronRight size={18} /></button>}
          {profileNotice && <p className="form-hint" role="status">{profileNotice}</p>}
          <div className="field-grid">
            <label className="field field-wide"><span>Что ищем?</span><input className="input" value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Например, ThinkPad T14" maxLength={120} required /></label>
            <label className="field field-wide"><span>Город</span><input className="input" value={city} onChange={(e) => setCity(e.target.value)} placeholder="Алматы" required /></label>
            <label className="field"><span>Цена от, ₸</span><input className="input" inputMode="numeric" value={minPrice} onChange={(e) => setMinPrice(cleanInt(e.target.value))} placeholder="От" /></label>
            <label className="field"><span>Цена до, ₸</span><input className="input" inputMode="numeric" value={maxPrice} onChange={(e) => setMaxPrice(cleanInt(e.target.value))} placeholder="До" /></label>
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
            <summary><ListChecks size={19} />Требования<ChevronDown size={18} /></summary>
            <div className="field-grid">
            <label className="field field-wide"><span>Состояние товара</span>
              <select className="input" value={condition} onChange={(e) => setCondition(e.target.value as "" | "new" | "used")}>
                <option value="">Любое</option>
                <option value="new">Новый</option>
                <option value="used">Б/у</option>
              </select>
            </label>
            <label className="field field-wide"><span>Свежесть, часов</span><input className="input" inputMode="numeric" value={maxAge} onChange={(e) => setMaxAge(cleanInt(e.target.value))} /></label>
            <label className="field field-wide"><span>Обязательные слова <small>объявление без них отсеивается до ИИ</small></span><textarea className="input" rows={2} value={requiredKeywords} onChange={(e) => setRequiredKeywords(e.target.value)} placeholder={"128gb\nАлматы"} /></label>
            <label className="field field-wide"><span>Исключающие слова <small>аксессуары и запчасти отсеиваются автоматически</small></span><textarea className="input" rows={2} value={excludedKeywords} onChange={(e) => setExcludedKeywords(e.target.value)} placeholder={"реплика\nобмен"} /></label>
            </div>
          </details>
          <details className="advanced-settings">
            <summary><ScanLine size={19} />Оценка ИИ<ChevronDown size={18} /></summary>
            <div className="field-grid">
            <label className="field field-wide"><span>Порог оценки (1-10)</span><input className="input" inputMode="numeric" value={minScore} onChange={(e) => setMinScore(cleanInt(e.target.value))} /></label>
            <label className="field field-wide"><span>Ориентир цены, ₸ <small>необязательно - средняя цена этой модели</small></span><input className="input" inputMode="numeric" value={reference} onChange={(e) => setReference(cleanInt(e.target.value))} placeholder="Например, 230000" /></label>
            <label className="field field-wide"><span>Желаемые параметры</span><small>Каждый с новой строки</small><textarea className="input" rows={3} value={desired} onChange={(e) => setDesired(e.target.value)} placeholder={"16 ГБ оперативной памяти\nSSD от 512 ГБ"} /></label>
            <label className="field field-wide"><span>Красные флаги</span><small>Каждый с новой строки</small><textarea className="input" rows={3} value={flags} onChange={(e) => setFlags(e.target.value)} placeholder={"После ремонта\nДефекты экрана"} /></label>
            </div>
          </details>
          <details className="advanced-settings">
            <summary><Radar size={19} />Наблюдение<ChevronDown size={18} /></summary>
            <p className="form-hint">{watching ? "Следим за изменениями" : "Наблюдение выключено"}. Интервал от 15 до 3600 секунд.</p>
            <label className="field"><span>Интервал наблюдения, с</span><input className="input" inputMode="numeric" value={watchInterval} onChange={(e) => setWatchInterval(cleanInt(e.target.value))} /></label>
          </details>
          <details className="advanced-settings" open={!telegram && !hasKey || undefined}>
            <summary><Settings2 size={19} />Расширенные<ChevronDown size={18} /></summary>
            <div className="field-grid">
            <label className="field"><span>Пауза между запросами, с</span><input className="input" inputMode="decimal" value={delay} onChange={(e) => setDelay(e.target.value.replace(",", "."))} /></label>
            <label className="field"><span>Страниц выдачи</span><input className="input" inputMode="numeric" value={maxPages} onChange={(e) => setMaxPages(cleanInt(e.target.value))} /></label>
            <label className="field"><span>Предел переходов</span><input className="input" inputMode="numeric" value={maxNav} onChange={(e) => setMaxNav(cleanInt(e.target.value))} /></label>
            <label className="field"><span>Запросов к модели параллельно</span><input className="input" inputMode="numeric" value={workers} onChange={(e) => setWorkers(cleanInt(e.target.value))} /></label>
          </div>
          <p className="form-hint">Одна страница выдачи - 50 объявлений. Больше страниц = дольше поиск и больше нагрузка на OLX.</p>

          <h3 className="form-section">Модель</h3>
          <div className="field-grid">
            <label className="field"><span>Основная модель</span><input className="input" value={model} onChange={(e) => setModel(e.target.value)} placeholder={defaultConfig.ai.model} /></label>
            <label className="field"><span>Запасная модель</span><input className="input" value={fallbackModel} onChange={(e) => setFallbackModel(e.target.value)} placeholder="Отключена" /></label>
            {!telegram && <label className="field field-wide"><span>Ключ API {hasKey && <span className="key-status"><Check size={14} /> ключ сохранён</span>}</span><input className="input" type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} placeholder={hasKey ? "Оставьте пустым, чтобы сохранить текущий" : "Вставьте ключ"} /></label>}
          </div>
          <p className="form-hint">Если основная модель не справится, запрос к запасной тоже расходует лимит.</p>
          {telegram && <p className="form-hint with-icon"><LockKeyhole size={15} />Ключ модели задаётся на сервере.</p>}
          </details>
          {!required && isAdmin && <button className="settings-link" type="button" onClick={() => setScreen("admin")}>
            <UserRoundCog size={19} />Администрирование<ChevronRight size={18} /></button>}
          </div>
          <div className="sheet-footer settings-actions">
            {error && <p className="form-error" role="alert">{error}</p>}
            <button type="submit" className="btn btn-primary" disabled={saving}>{saving ? "Сохраняем…" : watching ? "Применить и перезапустить" : required ? "Настроить поиск" : "Сохранить настройки"}</button>
            {watching && <button type="button" className="btn btn-ghost" disabled={saving} onClick={() => void submit(false)}>Сохранить на будущее</button>}
          </div>
        </form>}
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
