import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react"
import { ArrowLeft, ArrowUp, Bookmark, ChevronDown, CircleAlert, History as HistoryIcon, Moon, PawPrint, Radar, RotateCcw, Settings2, Sun, X } from "lucide-react"
import { selectionFeedback, telegramBackButton, telegramInitData } from "./telegram"
import { ListingCards, ListingDetail, ListingSkeletons } from "./components/Listings"
import { ResultFilters } from "./components/ResultFilters"
import { Settings } from "./components/Settings"
import { CatalogTools, EmptyCatalog } from "./components/CatalogTools"
import { History, RunIssues, RunSummary } from "./components/History"
import { WatchBar, WatchPanel } from "./components/Watch"
import { PetMode } from "./components/PetMode"
import { useSession } from "./hooks/useSession"
import { useProfiles } from "./hooks/useProfiles"
import { useCatalog } from "./hooks/useCatalog"
import { useMonitor } from "./hooks/useMonitor"
import { priceRange } from "./lib/format"
import type { Config, Run } from "./types"

const nav = [
  { id: "listings", name: "Находки", Icon: Radar },
  { id: "favorites", name: "Избранное", Icon: Bookmark },
  { id: "history", name: "История", Icon: HistoryIcon },
] as const
type Page = typeof nav[number]["id"]
type Panel = "profiles" | "settings" | "watch" | "filters" | null

function useWideLayout() {
  const [media] = useState(() => window.matchMedia("(min-width: 960px)"))
  const [wide, setWide] = useState(media.matches)
  useEffect(() => {
    const onChange = () => setWide(media.matches)
    media.addEventListener("change", onChange)
    return () => media.removeEventListener("change", onChange)
  }, [media])
  return wide
}

export default function App() {
  const { boot, setBoot, request, token, theme, toggleTheme, tgUser, needsTelegram, sessionExpired, bootError, retryBoot } = useSession()
  const monitor = useMonitor(request, token)
  const { watch, watching, job, latest, runs, busy } = monitor
  const [page, setPage] = useState<Page>("listings")
  const [mode, setMode] = useState<"goods" | "pet_adoption">("goods")
  const [petDetailOpen, setPetDetailOpen] = useState(false)
  const [historyRun, setHistoryRun] = useState<Run | null>(null)
  const scope = historyRun ? "run-" + historyRun.id : page
  const home = scope === "listings"
  const petMode = home && mode === "pet_adoption"
  const run = historyRun ? (job.run?.id === historyRun.id ? job.run : runs.find(r => r.id === historyRun.id) ?? historyRun) : home ? latest : null
  const [panel, setPanel] = useState<Panel>(null)
  const [fullscreen, setFullscreen] = useState(false)
  const [searchOpen, setSearchOpen] = useState(false)
  const [error, setError] = useState("")
  const [notice, setNotice] = useState("")
  const [exporting, setExporting] = useState(false)
  const settingsOpen = panel === "profiles" || panel === "settings" || (!!boot && !boot.setup_completed)
  const profiles = useProfiles(request, token, settingsOpen)
  const catalog = useCatalog({ request, token, scope, run, onError: setError, visible: monitor.visible,
    cycle: run && run.id === watch?.run_id ? watch?.last_cycle_at : null, refresh: monitor.tick })
  const { selected, setSelected } = catalog
  const wide = useWideLayout()
  const scroll = useRef(new Map<string, number>())
  const trigger = useRef<HTMLElement | null>(null)

  const navigate = useCallback((next: Page, historical: Run | null = null) => {
    scroll.current.set(scope, window.scrollY)
    setPage(next)
    setHistoryRun(historical)
    setSelected(null)
    setSearchOpen(false)
    setPanel(null)
    setError("")
    setNotice("")
    selectionFeedback()
  }, [scope, setSelected])
  useLayoutEffect(() => {
    window.scrollTo(0, scroll.current.get(scope) ?? 0)
  }, [scope])
  useEffect(() => {
    if (!notice) return
    const id = setTimeout(() => setNotice(""), 4000)
    return () => clearTimeout(id)
  }, [notice])

  function open(next: Panel, target: HTMLElement) {
    trigger.current = target
    setPanel(next)
  }
  function returnFocus() {
    if (trigger.current?.isConnected) trigger.current.focus({ preventScroll: true })
    else document.querySelector<HTMLElement>('[aria-current="page"]')?.focus({ preventScroll: true })
  }
  const hasSearch = !!catalog.view.search
  // Telegram can send the next Back event immediately after navigation.
  // Update the callback before paint without detaching it on each poll.
  const backAction = useRef<() => void>(() => {})
  const modalOpen = !!(panel || fullscreen || (selected && !wide) || settingsOpen || petDetailOpen)
  const canGoBack = !sessionExpired && (modalOpen || !home || mode !== "goods" || searchOpen || hasSearch)
  useLayoutEffect(() => {
    backAction.current = () => {
      if (modalOpen) document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }))
      else if (searchOpen || hasSearch) { setSearchOpen(false); catalog.update({ search: "" }) }
      else if (mode === "pet_adoption") setMode("goods")
      else navigate(historyRun ? "history" : "listings")
    }
  })
  useLayoutEffect(() => {
    if (!telegramInitData()) return
    const button = telegramBackButton()
    if (!button) return
    if (!canGoBack) { button.hide?.(); return }
    const back = () => backAction.current()
    button.onClick?.(back)
    button.show?.()
    return () => { button.offClick?.(back); button.hide?.() }
  }, [canGoBack, token])

  async function saveSettings(config: Config, key: string, restart = false) {
    if (!boot || !token) return
    const saved = await request<{ has_key: boolean }>("/api/settings", token, {
      method: "PUT", body: JSON.stringify({ config, api_key: key || null }),
    })
    setBoot({ ...boot, config, has_key: saved.has_key, setup_completed: true })
    if (restart) {
      try {
        await monitor.execute("restart")
      } catch (err) {
        throw new Error("Настройки сохранены. Перезапуск не подтверждён. " + (err instanceof Error ? err.message : "Проверьте статус поиска."))
      }
      navigate("listings")
      setNotice("Наблюдение перезапускается с новыми настройками.")
    } else if (watching) {
      setNotice("Сохранено на будущее. Текущее наблюдение продолжается.")
    } else setNotice("Настройки сохранены.")
    setPanel(null)
  }

  async function act(action: "scan" | "watch" | "stop" | "resume", retry = false) {
    setError("")
    setNotice("")
    try {
      await monitor.execute(action, action === "resume" ? run ?? undefined : undefined, retry)
      if (action === "stop") { setPanel(null); setNotice("Наблюдение остановлено.") }
      if (action === "watch" || action === "scan") { window.scrollTo(0, 0); setSelected(null) }
    } catch (err) {
      setPanel(null)
      setError(err instanceof Error ? err.message : "Не удалось выполнить действие.")
    }
  }
  async function exportRun(id: number) {
    if (!token || exporting) return
    setExporting(true)
    try {
      await request("/api/runs/" + id + "/export", token, { method: "POST" })
      setNotice("CSV отправлен в чат с ботом.")
    } catch { setError("Не удалось отправить CSV.") }
    finally { setExporting(false) }
  }

  if (tgUser && !tgUser.access) return <main className="welcome">
    <Radar /><h1>Доступ пока не выдан</h1><p>Передайте владельцу приложения свой Telegram ID</p><code>{tgUser.user_id}</code>
  </main>
  if (!boot || !token || sessionExpired || needsTelegram) return <main className="welcome" role={bootError || sessionExpired ? "alert" : "status"}>
    <Radar /><h1>{sessionExpired ? "Сеанс завершён" : needsTelegram ? "Откройте OLX Hunter в Telegram"
      : bootError ? "Не удалось подключиться" : "Загружаем OLX Hunter"}</h1>
    {sessionExpired && <p>Закройте приложение и откройте его из чата с ботом.</p>}
    {bootError && !sessionExpired && <button className="btn btn-primary" onClick={retryBoot}><RotateCcw size={18} /> Повторить вход</button>}
  </main>

  const telegram = boot.mode === "telegram"
  const settings = settingsOpen && <Settings {...profiles} open required={!boot.setup_completed} config={boot.config}
    hasKey={boot.has_key} telegram={telegram} isAdmin={!!tgUser?.is_admin} watching={watching}
    activeConfig={watch?.active ? watch.profile : null} startWithProfiles={panel === "profiles"}
    onClose={() => setPanel(null)} onSave={saveSettings} returnFocus={returnFocus} />
  if (!boot.setup_completed) return settings

  const profile = historyRun ? historyRun.profile : watch?.active ? watch.profile ?? job.run?.profile ?? latest?.profile :
    (monitor.running && job.run ? job.run.profile : boot.config)
  const showPast = home && !monitor.running && !watching && run && profile &&
    (run.profile.query !== profile.query || run.profile.city !== profile.city || run.profile.min_price_kzt !== profile.min_price_kzt ||
      run.profile.max_price_kzt !== profile.max_price_kzt || run.profile.category_id !== profile.category_id)
  const detail = petMode ? null : wide ? catalog.items.find(item => item.id === selected?.id && item.run_id === selected?.run_id) ?? catalog.items[0] : selected
  const showDetail = !petMode && !!detail && page !== "history"
  const showIssue = monitor.statusIssue || monitor.historyIssue
  return <div className="app">
    <nav className="bottom-nav" aria-label="Основная навигация">
      <div className="nav-inner">
        <div className="wordmark"><Radar />OLX Hunter</div>
        {nav.map(({ id, name, Icon }) => <button key={id} aria-current={(historyRun ? "history" : page) === id ? "page" : undefined}
          onClick={() => { if (page === id && !historyRun && mode === "goods") window.scrollTo(0, 0); else { setMode("goods"); navigate(id) } }}>
          <Icon size={22} strokeWidth={1.9} /><span>{name}</span>
        </button>)}
      </div>
    </nav>

    <main className={"workspace" + (wide && showDetail ? " split" : "")}>
      <div className="catalog">
        <header className="app-header">
          <div className="head-row">
            {petMode ? <div className="pet-header-title"><h1>Питомцы</h1><span className="subtitle">Бесплатные кошки · Алматы</span></div>
              : home ? <button className="profile-card" aria-label="Выбрать профиль поиска" onClick={e => open("profiles", e.currentTarget)}>
                <h1><span>{profile?.query || "Мой поиск"}</span><ChevronDown size={20} /></h1>
                {profile && <span className="subtitle">{profile.city} · {priceRange(profile.min_price_kzt, profile.max_price_kzt)}</span>}
              </button> : historyRun ? <>
                <button className="icon-btn" aria-label="К истории" onClick={() => navigate("history")}><ArrowLeft /></button>
                <div className="past-title"><h1>{historyRun.profile.query}</h1>
                <span className="subtitle">{historyRun.profile.city} · {new Date(historyRun.started_at).toLocaleDateString("ru-RU")}</span></div>
              </> : <h1>{page === "favorites" ? "Избранное" : "История"}</h1>}
            {home && <div className="mode-switch" role="tablist" aria-label="Режим поиска">
              <button type="button" role="tab" aria-pressed={mode === "goods"} aria-selected={mode === "goods"}
                onClick={() => { setMode("goods"); setSelected(null); window.scrollTo(0, 0) }}>
                <Radar size={17} />Товары
              </button>
              <button type="button" role="tab" aria-pressed={mode === "pet_adoption"} aria-selected={mode === "pet_adoption"}
                onClick={() => { setMode("pet_adoption"); setSelected(null); setSearchOpen(false); window.scrollTo(0, 0) }}>
                <PawPrint size={17} />Питомцы
              </button>
            </div>}
            <div className="utilities">
              <button className="icon-btn" onClick={toggleTheme} aria-label={theme === "dark" ? "Светлая тема" : "Тёмная тема"}>
                {theme === "dark" ? <Sun size={20} /> : <Moon size={20} />}</button>
              <button className="icon-btn" aria-label="Настройки поиска" onClick={e => open("settings", e.currentTarget)}><Settings2 size={22} /></button>
            </div>
          </div>
          {home && mode === "goods" && <WatchBar monitor={monitor} start={observe => void act(observe ? "watch" : "scan")} open={target => open("watch", target)} />}
          {historyRun && run && <RunSummary run={run} telegram={telegram} exporting={exporting} send={() => void exportRun(run.id)} />}
        </header>

        {showIssue && <Retry text={monitor.statusIssue ? "Не удалось обновить статус поиска." : "Не удалось загрузить историю."} retry={monitor.refresh} />}
        {!petMode && home && !monitor.running && job.error && job.error !== run?.collection_error && job.error !== run?.analysis_error &&
          <p className="notice notice-error" role="alert">{job.error}</p>}
        {!petMode && run && <RunIssues run={run} busy={busy} resume={retry => void act("resume", retry)} />}
        {!petMode && showPast && <p className="previous">Результаты прошлого поиска · {run.profile.query}, {run.profile.city}</p>}
        {petMode ? <PetMode request={request} token={token} onDetailChange={setPetDetailOpen} />
          : page === "history" ?
          <History runs={runs} owner={monitor.owner} loading={monitor.loading} open={id => navigate("listings", runs.find(entry => entry.id === id)!)} />
          : <>
            {catalog.hasPath && <CatalogTools key={scope} catalog={catalog} open={target => open("filters", target)}
              showSearch={searchOpen} onSearch={setSearchOpen} count={run?.included} />}
            {catalog.hasChanges && <div className="updates"><button className="btn btn-primary" onClick={catalog.showChanges}>
              <ArrowUp size={17} />{catalog.hasNew ? "Есть новые объявления" : "Есть обновления"}</button></div>}
            {catalog.issue && <Retry text="Не удалось загрузить объявления." retry={catalog.retry} />}
            {catalog.items.length ? <ListingCards items={catalog.items} saving={catalog.saving}
              current={wide ? detail?.id : undefined} select={(item, target) => { trigger.current = target; setSelected(item) }}
              toggle={catalog.toggle} /> : catalog.loading || (home && !run && monitor.loading) ? <ListingSkeletons count={4} />
              : !catalog.issue && <EmptyCatalog catalog={catalog} favorites={page === "favorites"} working={home && monitor.running}
                goHome={() => navigate("listings")} />}
            {catalog.hasMore && <div className="loadmore"><button className="btn btn-outline" disabled={catalog.loadingMore}
              onClick={() => void catalog.more()}>{catalog.loadingMore ? "Загружаем…" : "Показать ещё"}</button></div>}
          </>}
      </div>
      {showDetail && <ListingDetail key={detail.run_id + "-" + detail.id} item={detail} wide={wide} onFullscreen={setFullscreen} request={request} token={token}
        onUpdated={updated => catalog.patchItem(updated.run_id, updated.id, {
          listing: updated.listing, analysis: updated.analysis, reason: updated.reason,
          included: updated.included, market: updated.market, analysis_stale: updated.analysis_stale,
        })}
        close={() => setSelected(null)} toggle={() => void catalog.toggle(detail)} saving={catalog.saving.has(detail.id)} returnFocus={returnFocus} />}
    </main>
    {settings}
    {panel === "watch" && <WatchPanel monitor={monitor} close={() => setPanel(null)} stop={() => void act("stop")}
      edit={() => setPanel("settings")} returnFocus={returnFocus} />}
    {panel === "filters" && <ResultFilters initial={catalog.view.values}
      apply={values => { catalog.update({ values }); setPanel(null) }} close={() => setPanel(null)} returnFocus={returnFocus} />}
    {(notice || error) && <div className={"toast" + (error ? " toast-error" : "")} role={error ? "alert" : "status"}>
      {error || notice}<button className="icon-btn" aria-label="Скрыть сообщение" onClick={() => { setError(""); setNotice("") }}><X size={18} /></button>
    </div>}
  </div>
}

function Retry({ text, retry }: { text: string; retry: () => void }) {
  return <div className="notice notice-error" role="alert"><CircleAlert size={18} /><span>{text}</span>
    <button className="btn btn-ghost" onClick={retry}>Повторить</button></div>
}
