import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { Bookmark, CheckCircle2, CircleAlert, Clock3, Download, LayoutDashboard, LoaderCircle, Moon, Plus, Radar, RotateCcw, Search, Settings2, Sparkles, Square, Sun, X } from "lucide-react"
import { initTelegram, telegramBackButton, telegramInitData, telegramMainButton, telegramWebApp, watchTelegramChrome } from "./telegram"
import { ListingCards, ListingDetail, ListingSkeletons, HistorySkeleton } from "./components/Listings"
import { Settings } from "./components/Settings"
import type { AccessUser, Bootstrap, CategoryNode, CategorySuggestion, Config, Job, Listing, Run, TelegramAuth } from "./types"

type Page = "listings" | "favorites" | "history"
type Filter = "all" | "interesting" | "clarify"
const pageSize = 24
type Results = { path: string; items: Listing[]; offset: number; hasMore: boolean; revision: string }
const activePhases = new Set(["queued", "starting", "searching", "analyzing", "watching"])
const idleJob: Job = { phase: "idle", run_id: null, run: null, processed: 0, error: null, watch: false }

class ApiError extends Error {
  constructor(message: string, readonly status: number) { super(message) }
}

async function api<T>(path: string, token: string, options: RequestInit = {}): Promise<T> {
  const response = await fetch(path, { ...options, headers: { ...(options.body ? { "Content-Type": "application/json" } : {}), ...(token ? { Authorization: `Bearer ${token}` } : {}), ...(options.method && options.method !== "GET" ? { "X-Local-Token": token } : {}), ...options.headers } })
  if (!response.ok) {
    const data = await response.json().catch(() => ({}))
    throw new ApiError(typeof data.detail === "string" ? data.detail : "Не удалось выполнить запрос", response.status)
  }
  return response.json() as Promise<T>
}

function fmtPrice(value: number): string {
  return new Intl.NumberFormat("ru-RU").format(value)
}

function phaseLabel(phase: string) {
  return ({ queued: "В очереди", starting: "Запускаем поиск…", searching: "Собираем объявления…", analyzing: "Оценивает модель…", watching: "Следим за новыми объявлениями", completed: "Готово", partial: "Готово частично", failed: "Ошибка", interrupted: "Прервано", running: "Идёт поиск", idle: "Готов к поиску" } as Record<string, string>)[phase] ?? "Готов к поиску"
}

function App() {
  const [boot, setBoot] = useState<Bootstrap | null>(null)
  const authRequest = useRef<Promise<TelegramAuth> | null>(null)
  const [bootAttempt, setBootAttempt] = useState(0)
  const [bootError, setBootError] = useState(false)
  const [sessionExpired, setSessionExpired] = useState(false)
  const [needsTelegram, setNeedsTelegram] = useState(false)
  const [notice, setNotice] = useState("")
  const exportRequest = useRef(false)
  const [exporting, setExporting] = useState<number | null>(null)
  const favoriteRequests = useRef(new Set<number>())
  const [savingFavorites, setSavingFavorites] = useState<ReadonlySet<number>>(new Set())
  const [authToken, setAuthToken] = useState<string | null>(null)
  const [tgUser, setTgUser] = useState<{ user_id: number; access: boolean; is_admin: boolean } | null>(null)
  const startScanRef = useRef<(() => Promise<void>) | null>(null)
  const selectedRef = useRef<Listing | null>(null)
  const pageRef = useRef<Page>("listings")
  const [results, setResults] = useState<Results | null>(null)
  const moreRequest = useRef<AbortController | null>(null)
  const [loadingMore, setLoadingMore] = useState(false)
  const [runs, setRuns] = useState<Run[]>([])
  const [job, setJob] = useState<Job>(idleJob)
  const [page, setPage] = useState<Page>("listings")
  const [filter, setFilter] = useState<Filter>("interesting")
  const [sort, setSort] = useState("score")
  const [search, setSearch] = useState("")
  const [query, setQuery] = useState("")
  const [priceMin, setPriceMin] = useState("")
  const [priceMax, setPriceMax] = useState("")
  const [refreshTick, setRefreshTick] = useState(0)
  const [listLoading, setListLoading] = useState(false)
  const [runsLoading, setRunsLoading] = useState(false)
  const [selected, setSelected] = useState<Listing | null>(null)
  const [selectedRun, setSelectedRun] = useState<number | null>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [categories, setCategories] = useState<CategoryNode[]>([])
  const [error, setError] = useState("")
  const [theme, setTheme] = useState<"light" | "dark">(() => {
    const saved = localStorage.getItem("olx-hunter-theme")
    if (saved === "light" || saved === "dark") return saved
    return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"
  })

  const request = useCallback(async <T,>(path: string, token: string, options?: RequestInit) => {
    try {
      return await api<T>(path, token, options)
    } catch (error) {
      if (token && error instanceof ApiError && error.status === 401 && !options?.signal?.aborted) {
        setSessionExpired(true)
      }
      throw error
    }
  }, [])

  useEffect(() => {
    document.documentElement.dataset.theme = theme
  }, [theme])

  useEffect(() => {
    if (localStorage.getItem("olx-hunter-theme")) return
    const media = window.matchMedia("(prefers-color-scheme: dark)")
    const handler = () => setTheme(media.matches ? "dark" : "light")
    media.addEventListener("change", handler)
    return () => media.removeEventListener("change", handler)
  }, [])

  function toggleTheme() {
    const next = theme === "dark" ? "light" : "dark"
    localStorage.setItem("olx-hunter-theme", next)
    setTheme(next)
  }

  useEffect(() => {
    let cancelled = false
    async function load() {
      initTelegram()
      const initData = telegramInitData()
      try {
        let bearer = ""
        if (initData) {
          authRequest.current ??= api<TelegramAuth>("/api/telegram/auth", "", {
            method: "POST",
            body: JSON.stringify({ init_data: initData }),
          }).catch((error: unknown) => {
            authRequest.current = null
            throw error
          })
          const auth = await authRequest.current
          if (cancelled) return
          setTgUser({ user_id: auth.user_id, access: auth.access, is_admin: auth.is_admin })
          if (!auth.access) return
          bearer = auth.token
        }
        const value = await api<Bootstrap>("/api/bootstrap", bearer)
        if (cancelled) return
        if (bearer) setAuthToken(bearer)
        setBoot(value)
      } catch (error) {
        if (cancelled) return
        if (error instanceof ApiError && error.status === 401) {
          if (initData) setSessionExpired(true)
          else setNeedsTelegram(true)
        } else {
          setBootError(true)
        }
      }
    }
    void load()
    return () => { cancelled = true }
  }, [bootAttempt])

  const token = sessionExpired || (tgUser && !tgUser.access) ? undefined : (authToken ?? boot?.token)

  useEffect(() => {
    if (!token) return
    let cancelled = false
    request<{ categories: CategoryNode[] }>("/api/categories", token)
      .then((value) => { if (!cancelled) setCategories(value.categories) })
      .catch(() => { /* picker falls back to auto-suggestion only */ })
    return () => { cancelled = true }
  }, [request, token])

  const categoryById = useMemo(
    () => new Map(categories.map((category) => [category.id, category])),
    [categories],
  )

  const suggestCategory = useCallback(async (q: string): Promise<CategorySuggestion | null> => {
    if (!token) return null
    try {
      return await request<CategorySuggestion>(`/api/categories/suggest?q=${encodeURIComponent(q)}`, token)
    } catch {
      return null
    }
  }, [request, token])
  const running = activePhases.has(job.phase)
  const watching = !!job.watch
  const latestRun = (job.run?.id ?? 0) >= (runs[0]?.id ?? 0) ? job.run : runs[0]
  const viewingRun = selectedRun === null
    ? latestRun
    : job.run?.id === selectedRun ? job.run : runs.find((run) => run.id === selectedRun)
  const viewingActiveRun = running && (selectedRun === null
    ? job.run_id === null || job.run_id === latestRun?.id
    : selectedRun === job.run_id)
  const invalidPrice = !!(priceMin && priceMax && Number(priceMin) > Number(priceMax))
  const parameters = new URLSearchParams({ sort, limit: String(pageSize + 1) })
  if (page === "favorites") parameters.set("favorites", "true")
  else if (viewingRun) parameters.set("run_id", String(viewingRun.id))
  if (filter === "interesting") parameters.set("included", "true")
  if (filter === "clarify") parameters.set("verdict", "clarify")
  if (query) parameters.set("q", query)
  if (priceMin) parameters.set("min_price_kzt", priceMin)
  if (priceMax) parameters.set("max_price_kzt", priceMax)
  const listPath = page !== "history" && (page === "favorites" || viewingRun) && !invalidPrice
    ? `/api/listings?${parameters}` : null
  const currentResults = results?.path === listPath ? results : null
  const items = currentResults?.items ?? []
  const liveRevision = page === "listings" && viewingRun
    ? `${viewingRun.id}/${viewingRun.saved}/${viewingRun.analyzed}/${viewingRun.pending}/${viewingRun.status}` : ""
  const refreshRevision = currentResults && currentResults.offset > pageSize ? currentResults.revision : liveRevision
  const historyPhase = running ? "active" : job.phase

  useEffect(() => {
    const timer = window.setTimeout(() => setQuery(search.trim()), 220)
    return () => window.clearTimeout(timer)
  }, [search])

  useEffect(() => {
    if (!token) return
    const controller = new AbortController()
    let timer: number | undefined
    async function check() {
      try {
        const current = await request<Job>("/api/scans/current", token ?? "", { signal: controller.signal })
        if (!controller.signal.aborted) {
          setJob(current)
          if (activePhases.has(current.phase)) timer = window.setTimeout(check, 2000)
        }
      } catch {
        if (!controller.signal.aborted) {
          setError("Не удалось обновить состояние поиска.")
          if (running) timer = window.setTimeout(check, 2000)
        }
      }
    }
    void check()
    return () => {
      controller.abort()
      window.clearTimeout(timer)
    }
  }, [request, token, running])

  useEffect(() => {
    if (!token) return
    const controller = new AbortController()
    setRunsLoading(true)
    request<Run[]>("/api/runs", token, { signal: controller.signal })
      .then((value) => { if (!controller.signal.aborted) setRuns(value) })
      .catch(() => { if (!controller.signal.aborted) setError("Не удалось загрузить историю.") })
      .finally(() => { if (!controller.signal.aborted) setRunsLoading(false) })
    return () => controller.abort()
  }, [request, token, historyPhase, job.run_id])

  useEffect(() => () => moreRequest.current?.abort(), [listPath, refreshTick])

  useEffect(() => {
    if (!token || !listPath) { setListLoading(false); return }
    const controller = new AbortController()
    setListLoading(true)
    request<Listing[]>(listPath, token, { signal: controller.signal })
      .then((value) => {
        if (!controller.signal.aborted) setResults({ path: listPath, items: value.slice(0, pageSize), offset: pageSize, hasMore: value.length > pageSize, revision: refreshRevision })
      })
      .catch(() => { if (!controller.signal.aborted) setError("Не удалось загрузить объявления.") })
      .finally(() => { if (!controller.signal.aborted) setListLoading(false) })
    return () => controller.abort()
  }, [request, token, listPath, refreshRevision, refreshTick])

  async function loadMore() {
    if (!token || !currentResults?.hasMore || listLoading || moreRequest.current) return
    const { path, offset } = currentResults
    const controller = new AbortController()
    moreRequest.current = controller
    setLoadingMore(true)
    try {
      const next = await request<Listing[]>(`${path}&offset=${offset}`, token, { signal: controller.signal })
      if (controller.signal.aborted) return
      setResults((current) => {
        if (current?.path !== path || current.offset !== offset) return current
        const ids = new Set(current.items.map((item) => item.id))
        return { ...current, items: [...current.items, ...next.slice(0, pageSize).filter((item) => !ids.has(item.id))], offset: offset + pageSize, hasMore: next.length > pageSize }
      })
    } catch {
      if (!controller.signal.aborted) setError("Не удалось загрузить следующую страницу.")
    } finally {
      moreRequest.current = null
      setLoadingMore(false)
    }
  }

  function refreshListings() {
    setResults(null)
    setRefreshTick((value) => value + 1)
  }

  async function saveSettings(config: Config, key: string) {
    if (!boot) return
    await request("/api/settings", (token ?? ""), { method: "PUT", body: JSON.stringify({ config, api_key: key || null }) })
    setBoot({ ...boot, config, has_key: true, setup_completed: true })
    setSettingsOpen(false)
  }

  async function startScan() {
    if (!boot) return
    if (!boot.setup_completed) { setSettingsOpen(true); return }
    setError("")
    setSelectedRun(null)
    setFilter("interesting")
    try {
      await request("/api/scans", (token ?? ""), { method: "POST", body: "{}" })
      setJob({ ...idleJob, phase: "starting" })
      setPage("listings")
    } catch (err) { setError(err instanceof Error ? err.message : "Не удалось запустить поиск") }
  }

  async function startWatch() {
    if (!boot) return
    if (!boot.setup_completed) { setSettingsOpen(true); return }
    setError("")
    setSelectedRun(null)
    setFilter("interesting")
    try {
      await request("/api/watch", (token ?? ""), { method: "POST", body: "{}" })
      setJob({ ...idleJob, phase: "starting", watch: true })
      setPage("listings")
    } catch (err) { setError(err instanceof Error ? err.message : "Не удалось запустить фоновый поиск") }
  }

  async function stopWatch() {
    if (!boot) return
    try {
      await request("/api/watch/stop", (token ?? ""), { method: "POST" })
    } catch (err) { setError(err instanceof Error ? err.message : "Не удалось остановить фоновый поиск") }
  }

  async function continueAnalysis(run: Run, retryFailed: boolean) {
    if (!boot) return
    setError("")
    try {
      await request(`/api/runs/${run.id}/resume-analysis`, (token ?? ""), {
        method: "POST", body: JSON.stringify({ retry_failed: retryFailed }),
      })
      setJob({ ...idleJob, phase: "analyzing", run_id: run.id, run })
    } catch (err) {
      setError(err instanceof Error ? err.message : "Не удалось продолжить анализ")
    }
  }

  async function toggleFavorite(item: Listing) {
    if (!boot || favoriteRequests.current.has(item.id)) return
    favoriteRequests.current.add(item.id)
    setSavingFavorites(new Set(favoriteRequests.current))
    try {
      const saved = await request<{ ids: number[]; favorite: boolean }>(`/api/listings/${item.id}/favorite`, (token ?? ""), {
        method: "PUT", body: JSON.stringify({ favorite: !item.favorite }),
      })
      const ids = new Set(saved.ids)
      setResults((current) => current && ({
        ...current, items: current.items.map((entry) => ids.has(entry.id) ? { ...entry, favorite: saved.favorite } : entry),
      }))
      setSelected((current) => current && ids.has(current.id) ? { ...current, favorite: saved.favorite } : current)
    } catch { setError("Не удалось обновить избранное.") }
    finally {
      favoriteRequests.current.delete(item.id)
      setSavingFavorites(new Set(favoriteRequests.current))
    }
  }

  async function exportRun(runId: number) {
    if (!token || exportRequest.current) return
    exportRequest.current = true
    setExporting(runId)
    setNotice("")
    setError("")
    try {
      await request(`/api/runs/${runId}/export`, token, { method: "POST" })
      setNotice("CSV отправлен в чат с ботом.")
    } catch (error) {
      setError(error instanceof Error ? error.message : "Не удалось отправить CSV.")
    } finally {
      exportRequest.current = false
      setExporting(null)
    }
  }

  async function listAccessUsers(): Promise<AccessUser[]> {
    const result = await request<{ users: AccessUser[] }>("/api/access/users", token ?? "")
    return result.users
  }

  async function setUserAccess(userId: number, access: boolean): Promise<void> {
    await request(access ? "/api/access/grant" : "/api/access/revoke", token ?? "", {
      method: "POST",
      body: JSON.stringify({ user_id: userId }),
    })
  }

  useEffect(() => { startScanRef.current = startScan })
  useEffect(() => { selectedRef.current = selected })
  useEffect(() => { pageRef.current = page })

  useEffect(() => watchTelegramChrome(() => {
    const scheme = telegramWebApp()?.colorScheme
    if (scheme === "light" || scheme === "dark") setTheme(scheme)
  }), [])

  useEffect(() => {
    if (!boot?.setup_completed) return
    const button = telegramBackButton()
    if (!button) return
    const handler = () => {
      if (selectedRef.current) setSelected(null)
      else if (pageRef.current !== "listings") { setPage("listings"); setSelectedRun(null); setFilter("all") }
    }
    button.onClick?.(handler)
    return () => { button.offClick?.(handler) }
  }, [boot?.setup_completed])

  useEffect(() => {
    const button = telegramBackButton()
    if (!button) return
    if (selected || page !== "listings") button.show?.()
    else button.hide?.()
  }, [page, selected])



  // The page owns the primary action; hide Telegram's duplicate MainButton.
  useEffect(() => { telegramMainButton()?.hide?.() })

  const visible = items.filter((item) => item.listing && (page !== "favorites" || item.favorite))

  const profile = selectedRun === null ? boot?.config : viewingRun?.profile
  const canContinue = !running && !!viewingRun?.pending
  const settingsRequired = !!boot && !boot.setup_completed
  const filtersActive = search || priceMin || priceMax || filter !== "all"

  function resetFilters() {
    setSearch(""); setQuery(""); setPriceMin(""); setPriceMax(""); setFilter("all")
  }

  if (tgUser && !tgUser.access) {
    return <div className="app">
      <main className="welcome">
        <div className="welcome-card">
          <div className="empty-icon"><Search size={30} /></div>
          <h1>Доступ пока не выдан</h1>
          <p>Ваш Telegram ID: {tgUser.user_id}. Отправьте его владельцу приложения - он откроет доступ.</p>
        </div>
      </main>
    </div>
  }

  if (!boot || sessionExpired || needsTelegram) {
    return <main className="welcome">
      <div className="welcome-card" role={bootError || sessionExpired ? "alert" : "status"}>
        <h1>{sessionExpired ? "Сеанс завершён" : needsTelegram ? "Откройте OLX Hunter в Telegram" : bootError ? "Не удалось подключиться" : "Загружаем OLX Hunter"}</h1>
        {sessionExpired && <p>Закройте Mini App и снова откройте его из чата с ботом.</p>}
        {bootError && !sessionExpired && <button type="button" className="btn btn-primary" onClick={() => {
          setBootError(false)
          setBootAttempt((value) => value + 1)
        }}>Повторить вход</button>}
      </div>
    </main>
  }

  if (boot && !boot.setup_completed) {
    return <div className="app">
      <main className="welcome">
        <div className="welcome-card">
          <div className="empty-icon"><Search size={30} /></div>
          <h1>Настроим ваш поиск</h1>
          <p>Это займёт минуту. Потом приложение само будет находить и оценивать объявления.</p>
          <div className="welcome-steps">
            <div><Search size={20} /><span>Укажите товар и город</span></div>
            <div><Sparkles size={20} /><span>Задайте бюджет и свежесть</span></div>
            <div><Radar size={20} /><span>Нажмите «Найти объявления» или включите «Следить»</span></div>
          </div>
          <button type="button" className="btn btn-primary" onClick={() => setSettingsOpen(true)}>Настроить поиск</button>
          {error && <div className="notice notice-error" role="alert" style={{ textAlign: "left" }}>{error}</div>}
        </div>
      </main>
      <Settings open={settingsOpen} required config={boot.config} hasKey={boot.has_key} isAdmin={!!tgUser?.is_admin} categories={categories} onSuggestCategory={suggestCategory} onListUsers={listAccessUsers} onSetAccess={setUserAccess} onClose={() => setSettingsOpen(false)} onSave={saveSettings} />
    </div>
  }

  const headerActions = <div className="hero-actions">
    <button type="button" className="icon-btn" aria-label={theme === "dark" ? "Светлая тема" : "Тёмная тема"} onClick={toggleTheme}>{theme === "dark" ? <Sun size={19} /> : <Moon size={19} />}</button>
    <button type="button" className="icon-btn" aria-label="Настройки" onClick={() => setSettingsOpen(true)}><Settings2 size={19} /></button>
  </div>

  return <div className="app">
    <main className="container">
      {notice && <div className="notice" role="status">{notice}</div>}
      {error && <div className="notice notice-error" role="alert">
        <CircleAlert size={18} /><span>{error}</span>
        <div className="notice-actions">
          <button type="button" className="btn btn-outline btn-small" onClick={() => { setError(""); setRefreshTick((v) => v + 1) }}><RotateCcw size={15} /> Повторить</button>
          <button type="button" className="btn btn-ghost btn-small" onClick={() => setError("")} aria-label="Скрыть сообщение"><X size={16} /></button>
        </div>
      </div>}
      {job.error && !running && job.error !== viewingRun?.collection_error && <div className="notice notice-error"><CircleAlert size={18} />{job.error}</div>}

      {page === "history" ? <>
        <div className="hero">
          <div className="hero-row">
            <div><h1 className="hero-title">История поисков</h1><p className="hero-sub">Результаты предыдущих запусков всегда под рукой.</p></div>
            {headerActions}
          </div>
        </div>
        {runsLoading && runs.length === 0 ? <HistorySkeleton /> : runs.length === 0 ? <div className="empty"><div className="empty-icon"><Clock3 size={26} /></div><h3>История пока пуста</h3><p>Здесь появятся ваши запуски поиска.</p></div> :
          <div className="history-list">{runs.map((run) => <div className="history-card" key={run.id}>
            <div className="history-card-top">
              <div>
                <strong>Поиск #{run.id} · {run.profile.query || "Без запроса"}</strong>
                <div className="history-meta">{new Date(run.started_at).toLocaleString("ru-RU")} · сохранено {run.saved} · оценено {run.analyzed}{run.stats?.collection_seconds != null ? ` · сбор ${run.stats.collection_seconds.toFixed(1)} с` : ""}</div>
              </div>
              <span className={`history-status ${run.status === "completed" ? "done" : run.status === "partial" ? "partial" : ""}`}>{phaseLabel(run.status)}</span>
            </div>
            <div className="history-actions">
              <button type="button" className="btn btn-outline btn-small" onClick={() => { setSelectedRun(run.id); setPage("listings"); setFilter("all") }}>Посмотреть</button>
              {boot.mode === "telegram"
                ? <button type="button" className="btn btn-outline btn-small" disabled={exporting !== null} onClick={() => void exportRun(run.id)}><Download size={16} />{exporting === run.id ? "Отправляем…" : "Отправить CSV в чат"}</button>
                : <a className="btn btn-outline btn-small" href={`/api/runs/${run.id}/export`} download><Download size={16} /> Скачать CSV</a>}
            </div>
          </div>)}</div>}
      </> : <>
        <div className="hero">
          <div className="hero-row">
            <div>
              <h1 className="hero-title">{page === "favorites" ? "Избранное" : selectedRun ? `Поиск #${selectedRun}` : "Хорошие находки"}</h1>
              <p className="hero-sub">{page === "favorites" ? "Объявления, которые вы сохранили." : "Новые объявления, которые стоит проверить."}</p>
            </div>
            {headerActions}
          </div>
          {profile && page === "listings" && <div className="profile-line">
            <span className="profile-query">{profile.query}</span>
            {profile.city && <span>{profile.city}</span>}
            {profile.min_price_kzt && profile.max_price_kzt ? <span>{fmtPrice(profile.min_price_kzt)}–{fmtPrice(profile.max_price_kzt)} ₸</span> : profile.min_price_kzt ? <span>от {fmtPrice(profile.min_price_kzt)} ₸</span> : profile.max_price_kzt ? <span>до {fmtPrice(profile.max_price_kzt)} ₸</span> : null}
            {profile.category_id && categoryById.get(profile.category_id) ? <span className="profile-chip">{categoryById.get(profile.category_id)?.name}</span> : null}
          </div>}
        </div>

        <div className="actions-row">
          <button type="button" className="btn btn-outline" onClick={() => watching ? void stopWatch() : void startWatch()} disabled={!watching && (running || !boot?.setup_completed)}>
            {watching ? <Square size={17} /> : <Radar size={17} />}{watching ? "Стоп" : "Следить"}
          </button>
          <button type="button" className="btn btn-primary" onClick={() => void startScan()} disabled={running || !boot?.setup_completed}>
            {running ? <LoaderCircle size={18} className="spin" /> : <Plus size={18} />}{running ? "Ищу…" : "Найти"}
          </button>
        </div>

        {viewingRun && <div className="stat-strip" role="status">
          <span><b>{viewingRun.saved}</b> сохранено</span>
          <span><b>{viewingRun.analyzed}</b> оценено</span>
          <span><b>{viewingRun.included}</b> подходит</span>
        </div>}

        {(viewingActiveRun || (viewingRun && (viewingRun.status !== "completed" || viewingRun.pending > 0))) && <div className="status-card" role="status" aria-live="polite">
          {running && viewingActiveRun ? <LoaderCircle size={18} className="spin" /> : viewingRun?.status === "completed" ? <CheckCircle2 size={18} /> : <CircleAlert size={18} />}
          <span>{phaseLabel(viewingActiveRun ? job.phase : viewingRun?.status ?? "idle")}</span>
          {viewingRun && viewingRun.pending > 0 && <span>· в очереди {viewingRun.pending}</span>}
          {viewingRun && !viewingActiveRun && !viewingRun.collection_finished && !viewingRun.collection_error && <span>· выдача просмотрена частично</span>}
        </div>}

        {viewingRun && !viewingActiveRun && <>
          {viewingRun.collection_error && <div className="notice notice-error"><CircleAlert size={18} />{viewingRun.collection_error}</div>}
          {viewingRun.analysis_error && <div className="notice notice-error"><CircleAlert size={18} />{viewingRun.analysis_error}</div>}
          {viewingRun.analysis_retry_at && Date.parse(viewingRun.analysis_retry_at) > Date.now() && <p className="form-hint">Продолжение анализа доступно после {new Date(viewingRun.analysis_retry_at).toLocaleString("ru-RU")}.</p>}
          {canContinue && <div className="notice-actions">
            {viewingRun.pending > viewingRun.needs_retry && <button type="button" className="btn btn-primary btn-small" onClick={() => void continueAnalysis(viewingRun, false)}>Продолжить анализ</button>}
            {viewingRun.needs_retry > 0 && <button type="button" className="btn btn-outline btn-small" onClick={() => void continueAnalysis(viewingRun, true)}>Повторить неудачные оценки</button>}
          </div>}
        </>}

        <div className="filters">
          <label className="search-box"><Search size={18} /><span className="sr-only">Поиск по результатам</span><input maxLength={200} value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Найти в результатах" /></label>
          <div className="price-row">
            <label className="field-box"><span className="sr-only">Цена от</span><input maxLength={12} inputMode="numeric" value={priceMin} onChange={(e) => setPriceMin(e.target.value.replace(/\D/g, "").replace(/^0+(?=\d)/, ""))} placeholder="Цена от, ₸" /></label>
            <label className="field-box"><span className="sr-only">Цена до</span><input maxLength={12} inputMode="numeric" value={priceMax} onChange={(e) => setPriceMax(e.target.value.replace(/\D/g, "").replace(/^0+(?=\d)/, ""))} placeholder="До, ₸" /></label>
          </div>
        </div>

        <div className="chips" aria-label="Фильтр объявлений">
          {([["all", "Все"], ["interesting", "Подходят"], ["clarify", "Уточнить"]] as const).map(([value, label]) => <button type="button" key={value} className={`chip ${filter === value ? "chip-active" : ""}`} aria-pressed={filter === value} onClick={() => setFilter(value)}>{label}</button>)}
          <label className="chip-select">
            <span className="sr-only">Сортировка</span>
            <select value={sort} onChange={(e) => setSort(e.target.value)} aria-label="Сортировка">
              <option value="score">По оценке</option>
              <option value="price">Дешевле</option>
              <option value="recent">Новые</option>
            </select>
          </label>
          {filtersActive && <button type="button" className="chip chip-reset" onClick={resetFilters}>Сбросить</button>}
        </div>

        <div className="section-title">
          <h2>{page === "favorites" ? "Сохранённые" : selectedRun === null ? "Подборка" : "Карточки запуска"}</h2>
          <span className="count-pill">{visible.length}</span>
        </div>
        {page === "listings" && selectedRun === null && viewingRun && !viewingActiveRun &&
          <button type="button" className="btn btn-ghost btn-small" style={{ marginBottom: 8 }} onClick={() => { setSelectedRun(viewingRun.id); setFilter("all") }}>Показать все сохранённые</button>}

        {currentResults && currentResults.revision !== liveRevision && <button type="button" className="btn btn-outline" onClick={refreshListings}>Обновить результаты</button>}
        {invalidPrice ? <p role="alert">Цена «от» должна быть меньше или равна цене «до».</p>
          : visible.length ? <ListingCards items={visible} select={setSelected} toggle={(item) => void toggleFavorite(item)} saving={savingFavorites} />
          : listLoading && results?.path !== listPath ? <ListingSkeletons />
          : <div className="empty">
              <div className="empty-icon"><Search size={26} /></div>
              <h3>{viewingActiveRun && page === "listings" ? "Идёт поиск"
                : page === "favorites" ? "В избранном пока пусто"
                  : !viewingRun ? "Начните с поиска"
                    : items.length ? "Ничего не нашлось по фильтрам"
                      : viewingRun.saved ? "Подходящих оценок пока нет" : "В этом запуске объявлений нет"}</h3>
              <p>{viewingActiveRun && page === "listings" ? "Результаты будут появляться по мере обработки."
                : !viewingRun ? "Нажмите «Найти объявления» - приложение соберёт свежие карточки и оценит их."
                : items.length ? "Попробуйте сбросить фильтры или расширить цену." : "Попробуйте другой запрос или увеличьте окно свежести в настройках."}</p>
              {!viewingRun && page === "listings" && <button type="button" className="btn btn-primary" onClick={() => void startScan()}><Plus size={18} /> Найти объявления</button>}
              {items.length > 0 && visible.length === 0 && <button type="button" className="btn btn-outline" onClick={resetFilters}>Сбросить фильтры</button>}
            </div>}
        {currentResults?.hasMore && <div className="loadmore"><button type="button" className="btn btn-outline" disabled={listLoading || loadingMore} onClick={() => void loadMore()}>{loadingMore ? "Загружаем…" : "Показать ещё"}</button></div>}
      </>}

      <div className="page-foot"><Sparkles size={14} /> Оценка помогает выбрать объявление для проверки. Решение остаётся за вами.</div>
    </main>
    {boot && settingsOpen && <Settings key={`${boot.setup_completed}-${settingsOpen}`} open={settingsOpen} required={settingsRequired} config={boot.config} hasKey={boot.has_key} isAdmin={!!tgUser?.is_admin} categories={categories} onSuggestCategory={suggestCategory} onListUsers={listAccessUsers} onSetAccess={setUserAccess} onClose={() => setSettingsOpen(false)} onSave={saveSettings} />}
    <ListingDetail item={selected} close={() => setSelected(null)} toggle={(item) => void toggleFavorite(item)} saving={!!selected && savingFavorites.has(selected.id)} />
    <nav className="bottom-nav" aria-label="Основная навигация">
      <button type="button" className={page === "listings" ? "nav-active" : ""} onClick={() => { setPage("listings"); setSelectedRun(null); setFilter("interesting") }}><LayoutDashboard size={21} /><span>Находки</span></button>
      <button type="button" className={page === "favorites" ? "nav-active" : ""} onClick={() => { setPage("favorites"); setSelectedRun(null); setFilter("all") }}><Bookmark size={21} /><span>Избранное</span></button>
      <button type="button" className={page === "history" ? "nav-active" : ""} onClick={() => setPage("history")}><Clock3 size={21} /><span>История</span></button>
    </nav>
  </div>
}

export default App
