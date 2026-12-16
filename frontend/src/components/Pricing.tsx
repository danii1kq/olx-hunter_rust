import { useEffect, useState } from "react"
import { ChevronDown, ExternalLink, RefreshCw } from "lucide-react"
import { comparabilityLabel, excludedReasonLabel, marketScopeLabel, price, safeOlxLink, date } from "../lib/listing"
import type { Request } from "../hooks/useSession"
import type { Listing, MarketAssessment, MarketBucket, MarketStats } from "../types"

type PricePoint = { recorded_at: string; price_kzt: number | null }

function plural(count: number) {
  const value = new Intl.PluralRules("ru").select(count)
  return value === "one" ? "объявление" : value === "few" ? "объявления" : "объявлений"
}

function deltaText(assessment: MarketAssessment, median: number, value: number | null) {
  const percent = assessment.delta_percent ?? (value != null ? (value - median) / median * 100 : null)
  const delta = assessment.delta_kzt ?? (value != null ? value - median : null)
  if (percent == null || delta == null) return null
  const rounded = Math.round(Math.abs(percent) * 10) / 10
  if (Math.abs(percent) < 0.05) return "На уровне рынка"
  return `На ${rounded}% ${percent < 0 ? "дешевле" : "дороже"} · ${delta < 0 ? "−" : "+"}${price(Math.abs(delta))}`
}

function MarketRuler({ stats, value }: { stats: MarketStats; value: number | null }) {
  const { low, median, high } = stats
  const points = [low, median, high, ...(value != null ? [value] : [])]
  const min = Math.min(...points)
  const max = Math.max(...points)
  const position = (n: number) => min === max ? 50 : 4 + (n - min) / (max - min) * 92
  return <>
    {value != null && <div className="ruler" aria-hidden="true">
      <span className="range" style={{ left: position(low) + "%", width: "calc(" + position(high) + "% - " + position(low) + "%)" }} />
      <span className="tick" style={{ left: position(median) + "%" }} />
      <span className="marker" style={{ left: position(value) + "%" }} />
    </div>}
    <div className="market-scale-labels">
      <span>{price(low)}</span>
      <strong>Медиана {price(median)}</strong>
      <span>{price(high)}</span>
    </div>
    {value != null && <div className="legend"><span>25-й процентиль - 75-й процентиль</span><span>Этот товар · {price(value)}</span></div>}
  </>
}

function bucketStatusLabel(bucket: MarketBucket) {
  if (bucket.status === "ok") return "медиана по этой выборке"
  if (bucket.status === "unreliable") return "цены слишком различаются"
  return `нужно ещё ${Math.max(0, bucket.required - bucket.found)}`
}

function MarketBuckets({ market }: { market: MarketAssessment | null | undefined }) {
  const buckets = [market?.city_bucket, market?.country_bucket].filter((bucket): bucket is MarketBucket => !!bucket)
  if (!buckets.length) return null
  return <div className="market-buckets">
    {buckets.map(bucket => <p key={bucket.label} className={"market-bucket market-bucket-" + bucket.status}>
      <strong>{bucket.label}</strong> · {bucket.found} {plural(bucket.found)} · {bucketStatusLabel(bucket)}
    </p>)}
  </div>
}

function MarketAnalytics({ item, market, refreshing, error, notice, refresh, setRefreshError }: {
  item: Listing
  market: MarketAssessment | null | undefined
  refreshing: boolean
  error: string
  notice: string
  refresh: () => void
  setRefreshError: (value: string) => void
}) {
  const value = item.listing.price_kzt
  const stats = market?.status === "ok" && market.stats && ["high", "medium"].includes(market.stats.comparability)
    ? market.stats
    : null
  const samples = market?.samples ?? []
  const excluded = Object.entries(market?.excluded_reasons ?? {}).filter(([, count]) => count > 0).sort((a, b) => b[1] - a[1])
  const status = market?.status ?? "insufficient"
  const delta = stats ? deltaText(market!, stats.median, value) : null

  return <section className="market" aria-label="Рыночная стоимость">
    <div className="market-head">
      <h3>Рыночная стоимость</h3>
      <button type="button" className="btn btn-ghost btn-small market-refresh" disabled={refreshing} onClick={refresh}>
        <RefreshCw size={15} className={refreshing ? "spin" : ""} />{refreshing ? "Обновляем…" : "Обновить"}
      </button>
    </div>
    {error && <p className="market-error" role="alert">{error} <button type="button" className="btn btn-ghost btn-small" onClick={() => setRefreshError("")}>Скрыть</button></p>}
    {notice && <p className="market-notice" role="status">{notice}</p>}

    {stats && market ? <>
      <div className="market-labels">
        <strong>{price(stats.median)}</strong>
        {delta && <span className={(market.delta_percent ?? (value != null ? value - stats.median : 0)) < 0 ? "saving" : ""}>{delta}</span>}
      </div>
      <MarketRuler stats={stats} value={value} />
      <p className="market-model">
        {market.model_label ?? item.listing.title}
        {market.city ? ` · ${market.city}` : ""}
      </p>
      <p className="market-meta">
        {stats.count} {plural(stats.count)} {marketScopeLabel(stats.scope)} · сопоставимость {comparabilityLabel(stats.comparability)}
        {market.updated_at ? ` · обновлено ${new Date(market.updated_at).toLocaleString("ru-RU", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" })}` : ""}
      </p>
      <MarketBuckets market={market} />
      <p className="market-note">Это цены предложений на OLX; фактические цены завершённых сделок сервису неизвестны.</p>
    </> : <div className="market-warning" role="status">
      <strong>{status === "unreliable" ? "Надёжная медиана пока недоступна: цены слишком различаются" : status === "unknown_model" ? "Модель не распознана" : status === "excluded" ? "Объявление не участвует в рыночной выборке" : "Недостаточно аналогов для медианы"}</strong>
      <p>{market?.message ?? `Найдено ${market?.found ?? 0} из ${market?.required ?? 8} необходимых аналогов.`}</p>
      {market?.model_label && <p className="market-model">{market.model_label}{market.city ? ` · ${market.city}` : ""}</p>}
      <MarketBuckets market={market} />
      {!market?.message && <p>Похожие по бренду или общим характеристикам товары не используются: сравнение идёт только по точной модели и конфигурации.</p>}
      <p className="market-note">Это цены предложений на OLX; фактические цены завершённых сделок сервису неизвестны.</p>
    </div>}

    {samples.length > 0 && <details className="detail-section market-samples">
      <summary>Посмотреть аналоги ({samples.length})<ChevronDown size={18} /></summary>
      <div className="block-content">
        <ul className="analogs">{samples.map((sample, index) => {
          const url = safeOlxLink(sample.url)
          return <li key={sample.url + index}>
            <a href={url ?? undefined} target="_blank" rel="noopener noreferrer" onClick={event => { if (!url) event.preventDefault() }}>
              <span>{sample.title}</span>
              <small>{[sample.city, sample.published_at ? date(sample.published_at) : null].filter(Boolean).join(" · ")}</small>
              <strong>{price(sample.price_kzt)} {url && <ExternalLink size={13} />}</strong>
            </a>
          </li>
        })}</ul>
        <p className="market-note">Выборка: {market?.city || "город не указан"} и Казахстан, объявления до 30 дней, без запчастей, рассрочки, копий и дублей. Влияние одного продавца ограничено.</p>
      </div>
    </details>}

    {excluded.length > 0 && <details className="detail-section market-excluded">
      <summary>Исключено при расчёте: {market?.excluded_count ?? excluded.reduce((sum, [, count]) => sum + count, 0)}<ChevronDown size={18} /></summary>
      <div className="block-content"><dl className="facts">{excluded.map(([reason, count]) => <div key={reason}>
        <dt>{excludedReasonLabel(reason)}</dt><dd>{count}</dd>
      </div>)}</dl></div>
    </details>}
  </section>
}

function PriceChart({ points }: { points: PricePoint[] }) {
  const valid = points.filter((point): point is PricePoint & { price_kzt: number } => point.price_kzt != null && point.price_kzt > 0)
  if (valid.length < 2) return <p>Изменений цены пока нет.</p>
  const values = valid.map(p => p.price_kzt)
  const min = Math.min(...values)
  const max = Math.max(...values)
  const times = valid.map(p => Date.parse(p.recorded_at))
  const duration = times[times.length - 1] - times[0]
  const coords = values.map((value, i) => ({
    x: 6 + 288 * (duration > 0 ? (times[i] - times[0]) / duration : i / (values.length - 1)),
    y: max === min ? 36 : 66 - 60 * (value - min) / (max - min),
  }))
  return <>
    <svg className="price-chart" viewBox="0 0 300 72" role="img" aria-label={"История цены от " + price(min) + " до " + price(max)}>
      <polyline fill="none" stroke="currentColor" strokeWidth="2" points={coords.map(p => p.x + "," + p.y).join(" ")} />
      {coords.map((point, index) => <circle key={index} cx={point.x} cy={point.y} r="3" fill="currentColor" />)}
    </svg>
    <dl className="facts">{[...valid].reverse().map((p, i) => <div key={i}>
      <dt>{new Date(p.recorded_at).toLocaleString("ru-RU", { dateStyle: "medium", timeStyle: "short" })}</dt><dd>{price(p.price_kzt)}</dd>
    </div>)}</dl>
  </>
}

export function Pricing({ item, request, token, onUpdated }: {
  item: Listing; request: Request; token: string; onUpdated?: (item: Listing) => void
}) {
  const [points, setPoints] = useState<PricePoint[] | null>(null)
  const [error, setError] = useState(false)
  const [retry, setRetry] = useState(0)
  const [market, setMarket] = useState<MarketAssessment | null | undefined>(item.market)
  const [refreshing, setRefreshing] = useState(false)
  const [refreshError, setRefreshError] = useState("")
  const [notice, setNotice] = useState("")
  useEffect(() => { setMarket(item.market) }, [item.id, item.market])
  useEffect(() => { setRefreshError(""); setNotice("") }, [item.id])
  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    setError(false)
    setPoints(null)
    request<PricePoint[]>("/api/listings/" + item.id + "/prices", token, { signal })
      .then(result => { if (!signal.aborted) setPoints(result) })
      .catch(() => { if (!signal.aborted) setError(true) })
    return () => controller.abort()
  }, [item.id, item.listing.price_kzt, request, token, retry])
  async function refreshMarket() {
    if (refreshing) return
    setRefreshing(true)
    setRefreshError("")
    setNotice("")
    try {
      const fresh = await request<Listing>("/api/listings/" + item.id + "/market/refresh?run_id=" + item.run_id, token, { method: "POST" })
      setMarket(fresh.market)
      onUpdated?.(fresh)
      setNotice("Рыночные данные обновлены.")
    } catch (err) {
      setRefreshError(err instanceof Error ? err.message : "Не удалось обновить рыночные данные.")
    } finally {
      setRefreshing(false)
    }
  }
  return <>
    <MarketAnalytics item={item} market={market} refreshing={refreshing} error={refreshError} notice={notice}
      refresh={() => void refreshMarket()} setRefreshError={setRefreshError} />
    <details className="detail-section">
      <summary>История цены<ChevronDown size={18} /></summary>
      <div className="block-content">{error ?
        <p role="alert">Не удалось загрузить цены. <button className="btn btn-ghost" onClick={() => setRetry(n => n + 1)}>Повторить</button></p> :
        points ? <PriceChart points={points} /> : <p>Загружаем цены…</p>}
      </div>
    </details>
  </>
}
