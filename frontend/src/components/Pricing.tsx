import { useEffect, useState } from "react"
import { ChevronDown } from "lucide-react"
import { comparabilityLabel, marketScopeLabel, price } from "../lib/listing"
import type { Request } from "../hooks/useSession"
import type { Listing, MarketStats } from "../types"

type PricePoint = { recorded_at: string; price_kzt: number | null }

function MarketRange({ market, value }: { market: MarketStats; value: number | null }) {
  const { median, count, low, high, comparability } = market
  if (!["medium", "high"].includes(comparability) || median <= 0) {
    return <p className="market-warning">Надёжного ориентира нет. Данные недостаточно сопоставимы.</p>
  }
  const plural = new Intl.PluralRules("ru").select(count)
  const unit = plural === "one" ? "объявление" : plural === "few" ? "объявления" : "объявлений"
  const min = Math.min(low, median, value ?? median)
  const max = Math.max(high, median, value ?? median)
  const position = (n: number) => (min === max ? 50 : 4 + (n - min) / (max - min) * 92) + "%"
  const delta = value != null ? Math.round((value - median) / median * 100) : null
  return <section className="market">
    <h3>Сравнение с рынком</h3>
    <div className="market-labels"><strong>{price(median)}</strong>
      {delta != null && <span className={delta < 0 ? "saving" : ""}>{delta === 0 ? "На уровне рынка" :
        "На " + Math.abs(delta) + "% " + (delta < 0 ? "ниже" : "выше")}</span>}</div>
    {value != null && <div className="ruler" aria-hidden="true">
      <span className="range" style={{ left: position(low), width: "calc(" + position(high) + " - " + position(low) + ")" }} />
      <span className="tick" style={{ left: position(median) }} />
      <span className="marker" style={{ left: position(value) }} />
    </div>}
    <div className="legend"><span>Медиана</span>{value != null && <span>Это объявление · {price(value)}</span>}</div>
    <p>{count} {unit} {marketScopeLabel(market.scope)}. Сопоставимость {comparabilityLabel(comparability)}.</p>
    <p>Диапазон {price(low)} - {price(high)}</p>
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

export function Pricing({ item, request, token }: { item: Listing; request: Request; token: string }) {
  const [points, setPoints] = useState<PricePoint[] | null>(null)
  const [error, setError] = useState(false)
  const [retry, setRetry] = useState(0)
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
  return <>
    {item.market && <MarketRange market={item.market} value={item.listing.price_kzt} />}
    <details className="detail-section">
      <summary>История цены<ChevronDown size={18} /></summary>
      <div className="block-content">{error ?
        <p role="alert">Не удалось загрузить цены. <button className="btn btn-ghost" onClick={() => setRetry(n => n + 1)}>Повторить</button></p> :
        points ? <PriceChart points={points} /> : <p>Загружаем цены…</p>}
      </div>
    </details>
  </>
}
