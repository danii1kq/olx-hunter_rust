import { ChevronRight, Download, History as HistoryIcon } from "lucide-react"
import type { OwnerStats, Run } from "../types"
import { clock, phaseLabel, skipSummary } from "../lib/format"
import { HistorySkeleton } from "./Listings"

function day(value: string) {
  const date = new Date(value)
  const yesterday = new Date()
  yesterday.setDate(yesterday.getDate() - 1)
  if (date.toDateString() === new Date().toDateString()) return "Сегодня"
  if (date.toDateString() === yesterday.toDateString()) return "Вчера"
  return date.toLocaleDateString("ru-RU", { day: "numeric", month: "long", year: "numeric" })
}

export function History({ runs, owner, loading, open }: {
  runs: Run[]; owner: OwnerStats | null; loading: boolean; open: (id: number) => void
}) {
  if (loading && !runs.length) return <HistorySkeleton />
  if (!runs.length) return <section className="empty"><HistoryIcon /><h2>Поисков пока нет</h2><p>После первого поиска здесь останутся его параметры и результаты.</p></section>
  const groups = new Map<string, Run[]>()
  for (const run of runs) {
    const label = day(run.started_at)
    if (!groups.has(label)) groups.set(label, [])
    groups.get(label)!.push(run)
  }
  return <div className="history">
    {owner && <details className="totals">
      <summary>Запусков {owner.runs} · найдено {owner.saved} · подходит {owner.included}</summary>
      <p>Профилей поиска {owner.saved_profiles} · запросов к модели сегодня {owner.attempts_today}</p>
    </details>}
    {[...groups].map(([label, group]) => <section key={label}>
      <h2>{label}</h2>
      {group.map(run => <button key={run.id} className="history-open" onClick={() => open(run.id)}>
        <time>{clock(run.started_at)}</time>
        <span><strong>{run.profile.query || "Поиск №" + run.id}</strong>
          <small>{run.profile.city} · {run.included} из {run.saved} подходят</small></span>
        <small>{phaseLabel(run.status)}</small><ChevronRight size={16} />
      </button>)}
    </section>)}
  </div>
}

export function RunSummary({ run, telegram, exporting, send }: {
  run: Run; telegram: boolean; exporting: boolean; send: () => void
}) {
  const stats = run.stats
  return <div className="run-summary">
    <p>{phaseLabel(run.status)} · найдено {run.saved} · подходит {run.included} · оценено {run.analyzed}
      {(run.stale ?? 0) > 0 && " · устарело оценок " + run.stale}
      {stats?.model_seconds != null && " · анализ " + stats.model_seconds.toFixed(1) + " с"}
      {stats?.collection_pages != null && " · страниц " + stats.collection_pages}
      {stats?.offers_scanned != null && " · просмотрено " + stats.offers_scanned}
      {skipSummary(stats?.skipped_reasons)}</p>
    {telegram
      ? <button className="btn btn-ghost" disabled={exporting} onClick={send}><Download size={17} />{exporting ? "Отправляем…" : "Отправить CSV в чат"}</button>
      : <a className="btn btn-ghost" href={"/api/runs/" + run.id + "/export"} download><Download size={17} /> Скачать CSV</a>}
  </div>
}

export function RunIssues({ run, busy, resume }: { run: Run; busy: boolean; resume: (retry: boolean) => void }) {
  const retry = run.analysis_retry_at && Date.parse(run.analysis_retry_at) > Date.now() ? run.analysis_retry_at : null
  const stale = run.stale ?? 0
  if (!run.collection_error && !run.analysis_error && !retry && (busy || (!run.pending && !stale))) return null
  return <section className="run-issues">
    {run.collection_error && <p role="alert">{run.collection_error}</p>}
    {run.analysis_error && <p role="alert">{run.analysis_error}</p>}
    {retry && <p>Лимит запросов к модели. Повтор после {new Date(retry).toLocaleString("ru-RU")}.</p>}
    {!busy && stale > 0 && <p>Оценок по старой версии алгоритма: {stale}. Пересчёт использует текущие лимиты модели.</p>}
    {!busy && (!!run.pending || stale > 0) && <>
      {!!run.pending && <p>Без оценки осталось {run.pending}</p>}
      {(run.pending > run.needs_retry || stale > 0) && <button className="btn btn-outline" disabled={!!retry} onClick={() => resume(false)}>{stale > 0 && !run.pending ? "Пересчитать оценки" : "Продолжить анализ"}</button>}
      {run.needs_retry > 0 && <button className="btn btn-outline" disabled={!!retry} onClick={() => resume(true)}>Повторить оценки</button>}
    </>}
  </section>
}
