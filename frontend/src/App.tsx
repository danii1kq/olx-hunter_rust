import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { ArrowLeft, Bookmark, ChevronRight, CircleAlert, Clock3, Download, LayoutGrid, LoaderCircle, MapPin, Moon, Radar, RotateCcw, Search, Settings2, SlidersHorizontal, Square, Sun, X } from "lucide-react"
import { initTelegram, syncTelegramColors, telegramBackButton, telegramInitData, telegramMainButton, telegramWebApp, watchTelegramChrome } from "./telegram"
import { ListingCards, ListingDetail, ListingSkeletons, HistorySkeleton } from "./components/Listings"
import { defaultResultFilters, ResultFilters, type ResultFilterValues } from "./components/ResultFilters"
import { Settings } from "./components/Settings"
import type { AccessUser, AdminStats, Bootstrap, CategoryNode, CategorySuggestion, Config, Job, Listing, OwnerStats, Run, SavedProfile, TelegramAuth, WatchState } from "./types"

type Page = "listings" | "favorites" | "history"
type Filter = "all" | "interesting" | "clarify"
const pageSize = 24
type Results = { path: string; items: Listing[]; offset: number; hasMore: boolean; revision: string }
const activePhases = new Set(["queued", "starting", "searching", "analyzing", "watching"])
const idleJob: Job = { phase: "idle", run_id: null, run: null, processed: 0, error: null, watch: false }
const navItems = [
  { id: "listings", name: "Находки", Icon: LayoutGrid },
  { id: "favorites", name: "Избранное", Icon: Bookmark },
  { id: "history", name: "История", Icon: Clock3 },
] as const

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

function priceRange(min: number | null, max: number | null) {
  if (min && max) return fmtPrice(min) + "–" + fmtPrice(max) + " ₸"
  if (min) return "от " + fmtPrice(min) + " ₸"
  if (max) return "до " + fmtPrice(max) + " ₸"
  return "Любой бюджет"
}

function preferredTheme() {
  const webApp = telegramWebApp()
  if (webApp?.initData && (webApp.colorScheme === "light" || webApp.colorScheme === "dark")) return webApp.colorScheme
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"
}

function savedTheme() {
  try {
    const saved = localStorage.getItem("olx-hunter-theme")
    return saved === "light" || saved === "dark" ? saved : null
  } catch {
    return null
  }
}

function phaseLabel(phase: string) {
  return ({ queued: "В очереди", starting: "Запускаем поиск…", searching: "Собираем объявления…", analyzing: "Оценивает модель…", watching: "Следим за новыми объявлениями", completed: "Готово", partial: "Готово частично", failed: "Ошибка", interrupted: "Прервано", running: "Идёт поиск", idle: "Готов к поиску" } as Record<string, string>)[phase] ?? "Готов к поиску"
}

const skipReasonLabels: Record<string, string> = {
  price_above_limit: "дороже бюджета",
  price_below_limit: "дешевле нижней границы",
  wrong_city: "другой город",
  outside_age_window: "вне периода",
  missing_required_keyword: "нет обязательного слова",
  excluded_keyword: "исключающее слово",
  wrong_condition: "другое состояние",
  accessory_or_parts: "аксессуары/запчасти",
  bait_or_broken: "брак/приманка",
  unknown_price: "цена неизвестна",
}

function skipSummary(reasons?: Record<string, number>) {
  if (!reasons) return ""
  const entries = Object.entries(reasons).filter(([, count]) => count > 0).sort((a, b) => b[1] - a[1])
  if (!entries.length) return ""
  const total = entries.reduce((sum, [, count]) => sum + count, 0)
  return ` · отсеяно ${total}: ` + entries.slice(0, 3).map(([reason, count]) => `${skipReasonLabels[reason] ?? reason} ${count}`).join(", ")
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
  const dialogTrigger = useRef<HTMLElement | null>(null)
  const executing = useRef(false)
  const [command, setCommand] = useState("")
  const [results, setResults] = useState<Results | null>(null)
  const moreRequest = useRef<AbortController | null>(null)
  const [loadingMore, setLoadingMore] = useState(false)
  const [runs, setRuns] = useState<Run[]>([])
  const [job, setJob] = useState<Job>(idleJob)
  const [watchState, setWatchState] = useState<WatchState | null>(null)
  const [profiles, setProfiles] = useState<SavedProfile[]>([])
  const [ownerStats, setOwnerStats] = useState<OwnerStats | null>(null)
  const [page, setPage] = useState<Page>("listings")
  const [filter, setFilter] = useState<Filter>("interesting")
  const [sort, setSort] = useState("score")
  const [search, setSearch] = useState("")
  const [query, setQuery] = useState("")
  const [priceMin, setPriceMin] = useState("")
  const [priceMax, setPriceMax] = useState("")
  const [conditionFilter, setConditionFilter] = useState("")
  const [priceDrop, setPriceDrop] = useState(false)
  const [onlyNew, setOnlyNew] = useState(false)
  const [minScoreFilter, setMinScoreFilter] = useState("")
  const [pageVisible, setPageVisible] = useState(() => !document.hidden)
  const [filtersOpen, setFiltersOpen] = useState(false)
  const [refreshTick, setRefreshTick] = useState(0)
  const [listLoading, setListLoading] = useState(false)
  const [runsLoading, setRunsLoading] = useState(false)
  const [statusRetry, setStatusRetry] = useState(0)
  const [historyRetry, setHistoryRetry] = useState(0)
  const [statusIssue, setStatusIssue] = useState(false)
  const [historyIssue, setHistoryIssue] = useState(false)
  const [listIssue, setListIssue] = useState<string | null>(null)
  const [selected, setSelected] = useState<Listing | null>(null)
  const [selectedRun, setSelectedRun] = useState<number | null>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [categories, setCategories] = useState<CategoryNode[]>([])
  const [error, setError] = useState("")
  const manualTheme = useRef(savedTheme())
  const [theme, setTheme] = useState(() => manualTheme.current ?? preferredTheme())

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
    syncTelegramColors()
  }, [theme])

  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)")
    const handler = () => { if (!manualTheme.current) setTheme(preferredTheme()) }
    media.addEventListener("change", handler)
    return () => media.removeEventListener("change", handler)
  }, [])

  useEffect(() => {
    const viewport = window.visualViewport
    if (!viewport) return
    const root = document.documentElement
    const resize = () => {
      const obscured = Math.max(0, window.innerHeight - viewport.height - viewport.offsetTop)
      const keyboard = viewport.scale === 1 && obscured > 100
      root.style.setProperty("--keyboard", keyboard ? obscured + "px" : "0px")
      root.toggleAttribute("data-keyboard", keyboard)
    }
    viewport.addEventListener("resize", resize)
    viewport.addEventListener("scroll", resize)
    return () => {
      viewport.removeEventListener("resize", resize)
      viewport.removeEventListener("scroll", resize)
    }
  }, [])

  function toggleTheme() {
    const next = theme === "dark" ? "light" : "dark"
    manualTheme.current = next
    try { localStorage.setItem("olx-hunter-theme", next) } catch { /* Theme remains set for this session. */ }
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
  const watching = !!job.watch || !!watchState?.active
  const latestRun = (job.run?.id ?? 0) >= (runs[0]?.id ?? 0) ? job.run : runs[0]
  const viewingRun = selectedRun === null
    ? latestRun
    : job.run?.id === selectedRun ? job.run : runs.find((run) => run.id === selectedRun)
  const viewingActiveRun = running && (selectedRun === null
    ? job.run_id === null || job.run_id === latestRun?.id
    : selectedRun === job.run_id)
  const parameters = new URLSearchParams({ sort, limit: String(pageSize + 1) })
  if (page === "favorites") parameters.set("favorites", "true")
  else if (viewingRun) parameters.set("run_id", String(viewingRun.id))
  if (filter === "interesting") parameters.set("included", "true")
  if (filter === "clarify") parameters.set("verdict", "clarify")
  if (query) parameters.set("q", query)
  if (priceMin) parameters.set("min_price_kzt", priceMin)
  if (priceMax) parameters.set("max_price_kzt", priceMax)
  if (conditionFilter) parameters.set("condition", conditionFilter)
  if (priceDrop) parameters.set("price_drop", "true")
  if (onlyNew) parameters.set("new", "true")
  if (minScoreFilter) parameters.set("min_score", minScoreFilter)
  const listPath = page !== "history" && (page === "favorites" || viewingRun)
    ? `/api/listings?${parameters}` : null
  const currentResults = results?.path === listPath ? results : null
  const items = currentResults?.items ?? []
  const liveRevision = page === "listings" && viewingRun
    ? `${viewingRun.id}/${viewingRun.saved}/${viewingRun.analyzed}/${viewingRun.pending}/${viewingRun.status}/${viewingRun.stats?.collection_seconds ?? 0}` : ""
  const refreshRevision = currentResults && currentResults.offset > pageSize ? currentResults.revision : liveRevision
  const historyPhase = running ? "active" : job.phase

  useEffect(() => {
    const timer = window.setTimeout(() => setQuery(search.trim()), 220)
    return () => window.clearTimeout(timer)
  }, [search])

  useEffect(() => {
    const handler = () => {
      const next = !document.hidden
      setPageVisible(next)
      if (next) {
        setStatusRetry((value) => value + 1)
        setRefreshTick((value) => value + 1)
      }
    }
    document.addEventListener("visibilitychange", handler)
    return () => document.removeEventListener("visibilitychange", handler)
  }, [])

  useEffect(() => {
    if (!token || !pageVisible) return
    const controller = new AbortController()
    let timer: number | undefined
    async function check() {
      try {
        const current = await request<Job>("/api/scans/current", token ?? "", { signal: controller.signal })
        if (!controller.signal.aborted) {
          setJob(current)
          setStatusIssue(false)
          if (activePhases.has(current.phase)) timer = window.setTimeout(check, 2000)
        }
      } catch {
        if (!controller.signal.aborted) {
          setStatusIssue(true)
          if (running) timer = window.setTimeout(check, 2000)
        }
      }
    }
    void check()
    return () => {
      controller.abort()
      window.clearTimeout(timer)
    }
  }, [request, token, running, statusRetry, pageVisible])

  useEffect(() => {
    if (!token || !pageVisible) return
    const controller = new AbortController()
    let timer: number | undefined
    async function loadWatch() {
      try {
        const state = await request<WatchState>("/api/watch", token ?? "", { signal: controller.signal })
        if (controller.signal.aborted) return
        setWatchState(state)
        if (state.active) timer = window.setTimeout(loadWatch, 5000)
      } catch { /* watch status is auxiliary */ }
    }
    void loadWatch()
    return () => { controller.abort(); window.clearTimeout(timer) }
  }, [request, token, watching, refreshTick, pageVisible])

  useEffect(() => {
    if (!token) return
    const controller = new AbortController()
    setRunsLoading(true)
    request<Run[]>("/api/runs", token, { signal: controller.signal })
      .then((value) => { if (!controller.signal.aborted) { setRuns(value); setHistoryIssue(false) } })
      .catch(() => { if (!controller.signal.aborted) setHistoryIssue(true) })
      .finally(() => { if (!controller.signal.aborted) setRunsLoading(false) })
    return () => controller.abort()
  }, [request, token, historyPhase, job.run_id, historyRetry])

  useEffect(() => {
    if (!token || !settingsOpen) return
    let cancelled = false
    request<{ profiles: SavedProfile[] }>("/api/profiles", token)
      .then((value) => { if (!cancelled) setProfiles(value.profiles ?? []) })
      .catch(() => { /* saved profiles are optional */ })
    return () => { cancelled = true }
  }, [request, token, settingsOpen])

  useEffect(() => {
    if (!token) return
    const controller = new AbortController()
    request<OwnerStats>("/api/stats", token, { signal: controller.signal })
      .then((value) => { if (!controller.signal.aborted) setOwnerStats(value) })
      .catch(() => { /* stats are auxiliary */ })
    return () => controller.abort()
  }, [request, token, refreshTick, historyPhase, job.run_id])

  useEffect(() => () => moreRequest.current?.abort(), [listPath, refreshTick])

  useEffect(() => {
    if (!token || !listPath) { setListLoading(false); return }
    const controller = new AbortController()
    setListLoading(true)
    setListIssue(null)
    request<Listing[]>(listPath, token, { signal: controller.signal })
      .then((value) => {
        if (!controller.signal.aborted) setResults({ path: listPath, items: value.slice(0, pageSize), offset: pageSize, hasMore: value.length > pageSize, revision: refreshRevision })
      })
      .catch(() => { if (!controller.signal.aborted) setListIssue(listPath) })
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

  async function saveSettings(config: Config, key: string, restart = false) {
    if (!boot || !token) return
    const update = await request<{ has_key: boolean }>("/api/settings", token, {
      method: "PUT", body: JSON.stringify({ config, api_key: key || null }),
    })
    setBoot({ ...boot, config, has_key: update.has_key, setup_completed: true })
    if (restart) {
      try { await request("/api/watch/stop", token, { method: "POST" }) } catch { /* already stopped */ }
      for (let attempt = 0; attempt < 24; attempt += 1) {
        const current = await request<Job>("/api/scans/current", token).catch(() => null)
        if (!current || !activePhases.has(current.phase)) break
        await new Promise((resolve) => window.setTimeout(resolve, 250))
      }
      await request("/api/watch", token, { method: "POST", body: "{}" })
      setJob({ ...idleJob, phase: "queued", watch: true })
      setNotice("Наблюдение перезапущено с новыми настройками.")
      setRefreshTick((value) => value + 1)
    }
    setSettingsOpen(false)
  }

  const openPage = useCallback((next: Page, runId: number | null = null) => {
    setPage(next)
    setSelectedRun(runId)
    setFilter(next === "listings" && runId === null ? "interesting" : "all")
    setSearch("")
    setQuery("")
    setPriceMin("")
    setPriceMax("")
    setConditionFilter("")
    setPriceDrop(false)
    setOnlyNew(false)
    setMinScoreFilter("")
    setSort("score")
    setError("")
    setNotice("")
    window.scrollTo(0, 0)
  }, [])

  async function runCommand(label: string, work: (token: string) => Promise<void>) {
    if (!token || executing.current) return
    executing.current = true
    setCommand(label)
    setError("")
    try { await work(token) }
    catch (err) { setError(err instanceof Error ? err.message : "Не удалось выполнить действие.") }
    finally { executing.current = false; setCommand("") }
  }

  function startSearch(watch: boolean) {
    void runCommand(watch ? "watch" : "scan", async (token) => {
      await request(watch ? "/api/watch" : "/api/scans", token, { method: "POST", body: "{}" })
      openPage("listings")
      setJob({ ...idleJob, phase: "queued", watch })
    })
  }

  function stopWatch() {
    void runCommand("stop", async (token) => {
      await request("/api/watch/stop", token, { method: "POST" })
      setNotice("Останавливаем наблюдение…")
      setStatusRetry((value) => value + 1)
    })
  }

  function continueAnalysis(run: Run, retryFailed: boolean) {
    void runCommand("resume", async (token) => {
      await request("/api/runs/" + run.id + "/resume-analysis", token, {
        method: "POST", body: JSON.stringify({ retry_failed: retryFailed }),
      })
      setJob({ ...idleJob, phase: "queued", run_id: run.id, run })
    })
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
      if (!saved.favorite && page === "favorites") moreRequest.current?.abort()
      setResults((current) => {
        if (!current) return current
        const removing = !saved.favorite && current.path.includes("favorites=true")
        const items = removing ? current.items.filter((entry) => !ids.has(entry.id))
          : current.items.map((entry) => ids.has(entry.id) ? { ...entry, favorite: saved.favorite } : entry)
        return { ...current, items, offset: removing ? Math.max(0, current.offset - (current.items.length - items.length)) : current.offset }
      })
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

  async function loadAdminStats(): Promise<AdminStats> {
    return request<AdminStats>("/api/admin/stats", token ?? "")
  }

  async function reloadProfiles() {
    if (!token) return
    const value = await request<{ profiles: SavedProfile[] }>("/api/profiles", token)
    setProfiles(value.profiles ?? [])
  }

  async function saveProfile(name: string, config: Config): Promise<void> {
    if (!token) return
    await request("/api/profiles", token, { method: "POST", body: JSON.stringify({ name, config }) })
    await reloadProfiles()
  }

  async function deleteProfile(id: number): Promise<void> {
    if (!token) return
    await request(`/api/profiles/${id}`, token, { method: "DELETE" })
    await reloadProfiles()
  }

  useEffect(() => watchTelegramChrome(() => {
    if (!manualTheme.current) setTheme(preferredTheme())
  }), [])

  useEffect(() => {
    if (!telegramInitData()) return
    const button = telegramBackButton()
    if (!button) return
    const available = !!selected || filtersOpen || (settingsOpen && !!boot?.setup_completed)
      || selectedRun !== null || page !== "listings"
    if (!available || sessionExpired) { button.hide?.(); return }
    const back = () => {
      if (selected) setSelected(null)
      else if (filtersOpen) setFiltersOpen(false)
      else if (settingsOpen) document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))
      else if (selectedRun !== null) openPage("history")
      else openPage("listings")
    }
    button.onClick?.(back)
    button.show?.()
    return () => { button.offClick?.(back); button.hide?.() }
  }, [boot?.setup_completed, filtersOpen, openPage, page, selected, selectedRun, sessionExpired, settingsOpen])

  useEffect(() => { telegramMainButton()?.hide?.() }, [])
  useEffect(() => {
    if (!watching) setNotice((value) => value === "Останавливаем наблюдение…" ? "Наблюдение остановлено." : value)
  }, [watching])

  function returnFocus() {
    const trigger = dialogTrigger.current
    if (trigger?.isConnected) trigger.focus({ preventScroll: true })
    else document.querySelector<HTMLElement>('[aria-current="page"]')?.focus({ preventScroll: true })
  }

  function openSettings(trigger: HTMLElement) {
    dialogTrigger.current = trigger
    setSettingsOpen(true)
  }

  function applyFilters(values: ResultFilterValues) {
    setPriceMin(values.min)
    setPriceMax(values.max)
    setSort(values.sort)
    setConditionFilter(values.condition)
    setPriceDrop(values.priceDrop)
    setOnlyNew(values.onlyNew)
    setMinScoreFilter(values.minScore)
    setFiltersOpen(false)
  }

  if (tgUser && !tgUser.access) return <Welcome kind="access" title="Доступ пока не выдан">
    <p>Отправьте этот Telegram ID владельцу приложения, чтобы он мог выдать доступ.</p>
    <code className="telegram-id">{tgUser.user_id}</code>
  </Welcome>

  if (!boot || sessionExpired || needsTelegram) {
    const title = sessionExpired ? "Сеанс завершён" : needsTelegram ? "Откройте OLX Hunter в Telegram"
      : bootError ? "Не удалось подключиться" : "Загружаем OLX Hunter"
    return <Welcome kind={bootError || sessionExpired ? "error" : "start"} title={title} role={bootError || sessionExpired ? "alert" : "status"}>
      {sessionExpired && <p>Закройте приложение и откройте его из чата с ботом.</p>}
      {bootError && !sessionExpired && <button type="button" className="btn btn-primary" onClick={() => {
        setBootError(false)
        setBootAttempt((value) => value + 1)
      }}><RotateCcw size={18} /> Повторить вход</button>}
    </Welcome>
  }

  const telegram = boot.mode === "telegram"
  const settings = settingsOpen && <Settings open required={!boot.setup_completed} config={boot.config}
    hasKey={boot.has_key} telegram={telegram} isAdmin={!!tgUser?.is_admin} categories={categories}
    watching={watching}
    onSuggestCategory={suggestCategory} onListUsers={listAccessUsers} onSetAccess={setUserAccess}
    onLoadStats={tgUser?.is_admin ? loadAdminStats : undefined}
    savedProfiles={profiles} onSaveProfile={saveProfile} onDeleteProfile={deleteProfile}
    onClose={() => setSettingsOpen(false)} onSave={saveSettings} returnFocus={returnFocus} />

  if (!boot.setup_completed) return <>
    <Welcome kind="start" title="Что ищем на OLX?">
      <p>Укажите товар, город и бюджет. Hunter соберёт объявления и оценит, какие стоит проверить.</p>
      <button type="button" className="btn btn-primary" onClick={(event) => openSettings(event.currentTarget)}>Настроить поиск <ChevronRight size={18} /></button>
    </Welcome>
    {settings}
  </>

  const onHome = page === "listings" && selectedRun === null
  const profile = onHome ? boot.config : viewingRun?.profile
  const profileCategory = profile?.category_id ? categoryById.get(profile.category_id)?.name : ""
  const busy = !!command || running
  const detailRun = page === "listings" ? viewingRun : null
  const canContinue = !busy && !!detailRun?.pending
  const visible = items.filter((item) => item.listing && (page !== "favorites" || item.favorite))
  const filtersActive = !!(query || priceMin || priceMax || conditionFilter || priceDrop || onlyNew || minScoreFilter || sort !== "score" || filter !== (onHome ? "interesting" : "all"))
  const title = page === "favorites" ? "Избранное" : page === "history" ? "История поисков" : selectedRun ? "Поиск #" + selectedRun : "Находки"
  const loadingFeed = (listPath && !currentResults && listIssue !== listPath) || (!viewingRun && onHome && (running || runsLoading))

  return <div className="app">
    <header className="app-header">
      <div className="header-inner">
        <div className="wordmark"><span className="brand-mark"><Radar size={20} /></span><span>OLX Hunter</span></div>
        <div className="header-actions">
          <button type="button" className="icon-btn" aria-label={theme === "dark" ? "Светлая тема" : "Тёмная тема"} onClick={toggleTheme}>{theme === "dark" ? <Sun size={20} /> : <Moon size={20} />}</button>
          <button type="button" className="icon-btn" aria-label="Настройки" onClick={(event) => openSettings(event.currentTarget)}><Settings2 size={20} /></button>
        </div>
      </div>
    </header>

    <main className="container">
      {notice && <p className="notice notice-success" role="status">{notice}</p>}
      {error && <div className="notice notice-error" role="alert"><CircleAlert size={18} /><span>{error}</span>
        <button type="button" className="icon-btn" aria-label="Скрыть сообщение" onClick={() => setError("")}><X size={18} /></button>
      </div>}
      {selectedRun !== null && <button type="button" className="btn btn-ghost back-link" onClick={() => openPage("history")}><ArrowLeft size={17} /> К истории</button>}

      {onHome && <>
        {profile && <button type="button" className="profile-card" onClick={(event) => openSettings(event.currentTarget)} aria-label="Изменить профиль поиска">
          <span className="profile-icon"><Search size={20} /></span>
          <span className="profile-info">
            <strong>{profile.query}</strong>
            <span className="profile-meta">{profile.city && <span><MapPin size={13} />{profile.city}</span>}<span>{priceRange(profile.min_price_kzt, profile.max_price_kzt)}</span>{profileCategory && <span>{profileCategory}</span>}</span>
          </span>
          <ChevronRight size={18} />
        </button>}
        <div className="actions-row">
          <button type="button" className="btn btn-primary" disabled={busy} onClick={() => startSearch(false)}>
            {command === "scan" ? <LoaderCircle className="spin" size={18} /> : <Search size={18} />} Найти
          </button>
          <button type="button" className="btn btn-outline" disabled={!!command || (running && !watching) || notice === "Останавливаем наблюдение…"}
            onClick={() => watching ? stopWatch() : startSearch(true)}>
            {watching ? <Square size={16} /> : <Radar size={19} />}{watching ? "Остановить" : "Следить"}
          </button>
        </div>
        {watchState?.active && <div className="status-card watch-card" role="status">
          <Radar size={16} />
          <span>Наблюдение активно</span>
          {watchState.next_cycle_at && <span> · следующая проверка {new Date(watchState.next_cycle_at).toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" })}</span>}
          {watchState.last_success_at && <span className="watch-last"> · последняя удачная {new Date(watchState.last_success_at).toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" })}</span>}
          {watchState.last_status && watchState.last_status !== "completed" && <span className="watch-last"> · статус: {watchState.last_status}</span>}
        </div>}
        {watchState?.active && watchState.last_error && <p className="notice notice-error" role="alert">{watchState.last_error}</p>}
      </>}

      <div className="section-title">
        <h1>{title}</h1>
        {onHome && viewingRun && <span className="section-meta">{viewingRun.included} подходит</span>}
      </div>

      {selectedRun !== null && profile && <p className="run-profile">{[profile.query, profile.city, priceRange(profile.min_price_kzt, profile.max_price_kzt), profileCategory].filter(Boolean).join(" · ")}</p>}
      {statusIssue && page === "listings" && <Retry text="Не удалось обновить статус поиска." retry={() => setStatusRetry((value) => value + 1)} />}
      {onHome && running && <div className="status-card" role="status"><LoaderCircle size={16} className="spin" /><span>{phaseLabel(job.phase)}</span></div>}
      {page === "listings" && !running && job.error && job.error !== detailRun?.collection_error && job.error !== detailRun?.analysis_error && <p className="notice notice-error" role="alert">{job.error}</p>}
      {detailRun && !viewingActiveRun && <>
        {detailRun.status !== "completed" && detailRun.status !== "watching" && <p className="status-card">{phaseLabel(detailRun.status)}{detailRun.pending > 0 && " · в очереди " + detailRun.pending}</p>}
        {detailRun.collection_error && <p className="notice notice-error" role="alert">{detailRun.collection_error}</p>}
        {detailRun.analysis_error && <p className="notice notice-error" role="alert">{detailRun.analysis_error}</p>}
        {detailRun.analysis_retry_at && Date.parse(detailRun.analysis_retry_at) > Date.now() && <p className="form-hint">Повтор после {new Date(detailRun.analysis_retry_at).toLocaleString("ru-RU")}.</p>}
        {canContinue && <div className="inline-actions">
          {detailRun.pending > detailRun.needs_retry && <button type="button" className="btn btn-outline" onClick={() => continueAnalysis(detailRun, false)}>Продолжить анализ</button>}
          {detailRun.needs_retry > 0 && <button type="button" className="btn btn-outline" onClick={() => continueAnalysis(detailRun, true)}>Повторить оценки</button>}
        </div>}
      </>}

      {page === "history" ? <>
        {ownerStats && <p className="run-profile stats-summary">Запусков: {ownerStats.runs} · сохранено объявлений: {ownerStats.saved} · подходит: {ownerStats.included} · запросов к модели сегодня: {ownerStats.attempts_today} · профилей: {ownerStats.saved_profiles}</p>}
        {historyIssue && <Retry text="Не удалось загрузить историю." retry={() => setHistoryRetry((value) => value + 1)} />}
        {runsLoading && !runs.length ? <HistorySkeleton /> : !runs.length && !historyIssue ? <Empty icon="history" title="Поисков ещё не было">
          <p>Результаты появятся после первого запуска.</p><button type="button" className="btn btn-outline" onClick={() => openPage("listings")}>К поиску</button>
        </Empty> : <div className="history-list">{runs.map((run) => <article className="history-card" key={run.id}>
          <button type="button" className="history-open" onClick={() => openPage("listings", run.id)}>
            <span className="history-icon"><Clock3 size={18} /></span>
            <span><strong>{run.profile.query || "Поиск #" + run.id}</strong>
              <span className="history-meta">{new Date(run.started_at).toLocaleString("ru-RU", { dateStyle: "medium", timeStyle: "short" })}</span>
              <span className="history-meta">{run.saved} объявлений · {run.included} подходит{run.stats?.model_seconds != null ? ` · модель ${run.stats.model_seconds.toFixed(1)} с` : ""}{run.stats?.collection_pages != null ? ` · страниц ${run.stats.collection_pages}` : ""}{run.stats?.offers_scanned != null ? ` · просмотрено ${run.stats.offers_scanned}` : ""}{skipSummary(run.stats?.skipped_reasons)}</span>
            </span><ChevronRight size={18} />
          </button>
          <div className="history-actions"><span className={"history-status " + (run.status === "completed" ? "done" : "")}>{phaseLabel(run.status)}</span>
            {telegram
              ? <button type="button" className="btn btn-ghost" disabled={exporting !== null} onClick={() => void exportRun(run.id)}><Download size={16} />{exporting === run.id ? "Отправляем…" : "Отправить CSV в чат"}</button>
              : <a className="btn btn-ghost" href={"/api/runs/" + run.id + "/export"} download><Download size={16} /> Скачать CSV</a>}
          </div>
        </article>)}</div>}
      </> : <>
        {(viewingRun || page === "favorites") && <div className="feed-tools">
          <div className="search-toolbar">
            <label className="search-box"><Search size={18} /><span className="sr-only">Поиск по результатам</span><input type="search" maxLength={200} value={search} onChange={(event) => setSearch(event.target.value)} placeholder="Найти в результатах" /></label>
            <button type="button" className={"icon-btn filter-button " + (priceMin || priceMax || conditionFilter || priceDrop || onlyNew || minScoreFilter || sort !== "score" ? "is-filtered" : "")} aria-label="Фильтры и сортировка" onClick={(event) => {
              dialogTrigger.current = event.currentTarget
              setFiltersOpen(true)
            }}><SlidersHorizontal size={20} /></button>
          </div>
          <div className="chips" role="group" aria-label="Отбор по оценке">
            {([["interesting", "Подходят"], ["all", "Все"], ["clarify", "Уточнить"]] as const).map(([value, label]) => <button type="button" key={value}
              className={"chip " + (filter === value ? "chip-active" : "")} aria-pressed={filter === value} onClick={() => setFilter(value)}>{label}</button>)}
          </div>
        </div>}
        {currentResults && currentResults.revision !== liveRevision && currentResults.offset > pageSize &&
          <button type="button" className="btn btn-outline refresh-results" onClick={refreshListings}><RotateCcw size={16} /> Обновить результаты</button>}
        {listPath && listIssue === listPath && <Retry text="Не удалось загрузить объявления." retry={refreshListings} />}
        {visible.length ? <ListingCards items={visible} saving={savingFavorites} select={(item, trigger) => {
          dialogTrigger.current = trigger
          setSelected(item)
        }} toggle={(item) => void toggleFavorite(item)} />
          : loadingFeed ? <ListingSkeletons count={3} />
            : listPath && listIssue === listPath ? null : <Empty icon={page === "favorites" ? "favorite" : "search"} title={
              page === "favorites" && !filtersActive ? "В избранном пока пусто"
                : !viewingRun && page !== "favorites" ? "Запустите первый поиск"
                  : viewingActiveRun && page === "listings" ? "Готовим результаты"
                    : filtersActive ? "Совпадений нет" : "Здесь пока нет объявлений"
            }>
              <p>{page === "favorites" && !filtersActive ? "Сохранённые объявления появятся здесь."
                : !viewingRun && page !== "favorites" ? "Нажмите «Найти», чтобы собрать объявления по вашему профилю."
                  : viewingActiveRun && page === "listings" ? "Карточки появятся по мере обработки."
                    : filtersActive ? "Измените фильтры или запрос в результатах."
                      : onHome ? "Попробуйте изменить профиль или посмотреть все собранные карточки." : "В этом запуске нет карточек с выбранной оценкой."}</p>
              {filtersActive ? <button type="button" className="btn btn-outline" onClick={() => {
                setSearch(""); setQuery(""); setFilter("all"); applyFilters(defaultResultFilters)
              }}>Сбросить фильтры</button>
                : page === "favorites" ? <button type="button" className="btn btn-outline" onClick={() => openPage("listings")}>К находкам</button>
                  : onHome && viewingRun && filter === "interesting" && !viewingActiveRun && <button type="button" className="btn btn-outline" onClick={() => setFilter("all")}>Показать все объявления</button>}
            </Empty>}
        {currentResults?.hasMore && <div className="loadmore"><button type="button" className="btn btn-outline" disabled={listLoading || loadingMore} onClick={() => void loadMore()}>{loadingMore ? "Загружаем…" : "Показать ещё"}</button></div>}
      </>}
    </main>
    {settings}
    {filtersOpen && <ResultFilters initial={{ min: priceMin, max: priceMax, sort, condition: conditionFilter, priceDrop, onlyNew, minScore: minScoreFilter }} apply={applyFilters} close={() => setFiltersOpen(false)} returnFocus={returnFocus} />}
    <ListingDetail item={selected} token={token} close={() => setSelected(null)} toggle={(item) => void toggleFavorite(item)} saving={!!selected && savingFavorites.has(selected.id)} returnFocus={returnFocus} />
    <nav className="bottom-nav" aria-label="Основная навигация">
      <div className="nav-inner">{navItems.map(({ id, name, Icon }) => <button key={id} type="button" aria-current={page === id ? "page" : undefined} onClick={() => openPage(id)}>
        <span className="nav-icon"><Icon size={21} /></span><span>{name}</span>
      </button>)}</div>
    </nav>
  </div>
}

function Retry({ text, retry }: { text: string; retry: () => void }) {
  return <div className="notice notice-error" role="alert"><span>{text}</span><button type="button" className="btn btn-outline" onClick={retry}>Повторить</button></div>
}

function Welcome({ title, kind, role, children }: { title: string; kind: "start" | "access" | "error"; role?: string; children?: React.ReactNode }) {
  const Icon = kind === "error" ? CircleAlert : kind === "access" ? Settings2 : Radar
  return <main className="welcome"><div className="welcome-card" role={role}>
    <div className="brand-mark welcome-mark"><Icon size={32} /></div><h1>{title}</h1>{children}
  </div></main>
}

function Empty({ title, icon, children }: { title: string; icon: "favorite" | "history" | "search"; children?: React.ReactNode }) {
  const Icon = icon === "favorite" ? Bookmark : icon === "history" ? Clock3 : Search
  return <section className="empty"><span className="empty-icon"><Icon size={24} /></span><h2>{title}</h2>{children}</section>
}

export default App
