import * as Dialog from "@radix-ui/react-dialog"
import { useEffect, useState } from "react"
import { ArrowUpRight, Bookmark, CalendarDays, ImageOff, MapPin, Sparkles, X } from "lucide-react"
import { telegramWebApp } from "../telegram"
import type { Listing } from "../types"

export function price(value: number | null) {
  return value === null ? "Цена не указана" : `${new Intl.NumberFormat("ru-RU").format(value)} ₸`
}

export function marketScopeLabel(scope: string) {
  switch (scope) {
    case "model_memory_city": return "той же модели и памяти в вашем городе"
    case "model_city":
    case "spec_city": return "той же модели в вашем городе"
    case "brand_city": return "того же бренда в вашем городе"
    case "city": return "по запросу в вашем городе"
    case "model_memory_country": return "той же модели и памяти по Казахстану"
    case "model_country":
    case "spec_country": return "той же модели по Казахстану"
    case "brand_country": return "того же бренда по Казахстану"
    default: return "по запросу по Казахстану"
  }
}

export function isBelowMarket(item: Listing) {
  return !!item.market && item.market.comparability !== "low" && item.listing.price_kzt !== null && item.listing.price_kzt < item.market.median
}

export function comparabilityLabel(value: string) {
  return value === "high" ? "высокая" : value === "medium" ? "средняя" : "низкая"
}

function verdictLabel(value?: string) {
  if (value === "inspect") return "Стоит проверить"
  if (value === "clarify") return "Нужно уточнить"
  if (value === "skip") return "Есть риски"
  return "Ожидает оценки"
}

function assessmentStatus(item: Listing) {
  if (item.analysis) return verdictLabel(item.analysis.verdict)
  const labels: Record<string, string> = {
    analysis_pending: "В очереди на анализ",
    retry_requires_confirmation: "Нужен явный повтор",
    retry_limit: "Попытки исчерпаны",
    detail_unavailable: "Детали недоступны",
    empty_details: "Нет описания",
    unknown_price: "Цена неизвестна",
    unknown_city: "Город неизвестен",
    unknown_date: "Дата неизвестна",
    price_above_limit: "Дороже бюджета",
    price_below_limit: "Дешевле нижней границы",
    wrong_city: "Другой город",
    outside_age_window: "За пределами периода",
    missing_required_keyword: "Нет обязательного слова",
    excluded_keyword: "Исключающее слово",
    wrong_condition: "Другое состояние",
    accessory_or_parts: "Аксессуар или запчасть",
    bait_or_broken: "Брак или приманка",
    not_analyzed: "Без оценки",
  }
  return item.reason ? labels[item.reason] || "Без оценки" : "Без оценки"
}

function date(value: string | null) {
  if (!value) return "Дата не указана"
  const parsed = new Date(value)
  return Number.isNaN(parsed.valueOf()) ? "Дата не указана" : new Intl.DateTimeFormat("ru-RU", { day: "numeric", month: "short" }).format(parsed)
}

function safeOlxLink(value: string): string | null {
  try {
    const url = new URL(value)
    return url.protocol === "https:" && ["olx.kz", "www.olx.kz"].includes(url.hostname) && !url.username && !url.password && !url.port ? url.href : null
  } catch {
    return null
  }
}

function safeImageUrl(value?: string | null): string | null {
  if (!value) return null
  try {
    const url = new URL(value)
    const host = url.hostname
    return url.protocol === "https:" && (host === "olxcdn.com" || host.endsWith(".olxcdn.com")) && !url.username && !url.password && (!url.port || url.port === "443") ? url.href : null
  } catch {
    return null
  }
}

function scoreClass(score: number) {
  return score >= 8 ? "high" : score >= 6 ? "mid" : "low"
}

function Picture({ item, eager = false, detail = false, url }: { item: Listing; eager?: boolean; detail?: boolean; url?: string | null }) {
  const [failed, setFailed] = useState(false)
  const source = safeImageUrl(url ?? item.listing.image_url)
  useEffect(() => setFailed(false), [source])
  return <span className={detail ? "card-photo detail-photo" : "card-photo"}>{source && !failed
    ? <img src={source} alt="" loading={eager ? "eager" : "lazy"} referrerPolicy="no-referrer" onError={() => setFailed(true)} />
    : <span className="card-photo-placeholder"><ImageOff size={26} /><span>Фото недоступно</span></span>}</span>
}

function SkeletonLine({ width = "" }: { width?: string }) {
  return <div className={`skeleton skeleton-line ${width}`} />
}

export function ListingSkeletons({ count = 6 }: { count?: number }) {
  return <div className="feed" aria-hidden="true">
    {Array.from({ length: count }, (_, index) => <div className="card skeleton-card" key={index}>
      <div className="skeleton skeleton-photo" />
      <div className="card-body">
        <SkeletonLine width="medium" />
        <SkeletonLine />
        <SkeletonLine width="short" />
        <SkeletonLine width="medium" />
      </div>
    </div>)}
  </div>
}

export function HistorySkeleton({ count = 4 }: { count?: number }) {
  return <div aria-hidden="true">{Array.from({ length: count }, (_, index) => <div className="history-card" key={index}>
    <div style={{ display: "flex", gap: 12, alignItems: "center" }}>
      <div className="skeleton skeleton-icon" />
      <div style={{ flex: 1 }}><SkeletonLine width="medium" /><SkeletonLine width="short" /></div>
    </div>
  </div>)}</div>
}

export function ListingCards({ items, select, toggle, saving }: { items: Listing[]; select: (item: Listing, trigger: HTMLElement) => void; toggle: (item: Listing) => void; saving: ReadonlySet<number> }) {
  return <div className="feed">{items.map((item, index) => <article className="card" key={item.run_id + "-" + item.id}>
    <button type="button" className="card-main" onClick={(event) => select(item, event.currentTarget)} aria-label={"Подробнее: " + item.listing.title}>
      <span className="card-media">
        <Picture item={item} eager={index === 0} />
        {item.analysis && <span className={"score-badge " + scoreClass(item.analysis.score)}><Sparkles size={14} /> {item.analysis.score}/10</span>}
      </span>
      <span className="card-body">
        {(item.is_new || (item.price_drop_percent ?? 0) > 0 || isBelowMarket(item)) && <span className="card-badges">
          {item.is_new && <span className="tag tag-new">Новое</span>}
          {(item.price_drop_percent ?? 0) > 0 && <span className="tag tag-drop">Цена ↓ {item.price_drop_percent}%</span>}
          {isBelowMarket(item) && <span className="tag tag-market">Ниже рынка</span>}
        </span>}
        <span className="card-price">{price(item.listing.price_kzt)}</span>
        <span className="card-title">{item.listing.title}</span>
        <span className="card-meta">
          <span><MapPin size={14} />{item.listing.city || "Город не указан"}</span>
          <span>{date(item.listing.published_at)}</span>
        </span>
      </span>
    </button>
    <button type="button" className={"fav-btn " + (item.favorite ? "saved" : "")} disabled={saving.has(item.id)} onClick={() => toggle(item)} aria-label={item.favorite ? "Убрать из избранного" : "В избранное"} aria-pressed={item.favorite}>
      <Bookmark size={20} fill={item.favorite ? "currentColor" : "none"} />
    </button>
  </article>)}</div>
}

type PricePoint = { recorded_at: string; price_kzt: number | null; reason: string | null; included: boolean }

function PriceChart({ points }: { points: PricePoint[] }) {
  const values = points.map((point) => point.price_kzt).filter((value): value is number => value !== null && value > 0)
  if (values.length < 2) return null
  const min = Math.min(...values)
  const max = Math.max(...values)
  const span = Math.max(1, max - min)
  const width = 300
  const height = 78
  const pad = 8
  const step = (width - pad * 2) / Math.max(1, points.length - 1)
  const coords = points.map((point, index) => {
    const value = point.price_kzt ?? min
    const x = pad + index * step
    const y = pad + (height - pad * 2) * (1 - (value - min) / span)
    return { x, y, value: point.price_kzt }
  })
  return <svg className="price-chart" viewBox={`0 0 ${width} ${height}`} role="img" aria-label={`График истории цены: от ${price(min)} до ${price(max)}`}>
    <polyline fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinejoin="round" strokeLinecap="round" points={coords.map((point) => `${point.x.toFixed(1)},${point.y.toFixed(1)}`).join(" ")} />
    {coords.map((point, index) => point.value !== null && <circle key={index} cx={point.x} cy={point.y} r="3" fill="currentColor" />)}
  </svg>
}

export function ListingDetail({ item, close, toggle, saving, returnFocus, token }: { item: Listing | null; close: () => void; toggle: (item: Listing) => void; saving: boolean; returnFocus: () => void; token?: string }) {
  const attributes = item?.listing.attributes ? Object.entries(item.listing.attributes).filter(([, value]) => value !== null && value !== "") : []
  const olxUrl = item ? safeOlxLink(item.listing.url) : null
  const [photoIndex, setPhotoIndex] = useState(0)
  const [priceHistory, setPriceHistory] = useState<PricePoint[] | null>(null)
  const photos = (item?.listing.photos ?? []).map((url) => safeImageUrl(url)).filter((url): url is string => !!url)
  useEffect(() => { setPhotoIndex(0) }, [item?.id])
  useEffect(() => {
    if (!item) return
    setPriceHistory(null)
    if (!token) return
    let cancelled = false
    fetch(`/api/listings/${item.id}/prices`, { headers: { Authorization: `Bearer ${token}` } })
      .then((response) => response.ok ? response.json() as Promise<PricePoint[]> : [])
      .then((points) => { if (!cancelled) setPriceHistory(points) })
      .catch(() => { if (!cancelled) setPriceHistory([]) })
    return () => { cancelled = true }
  }, [item?.id, token])
  return <Dialog.Root open={!!item} onOpenChange={(open) => { if (!open) close() }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="sheet detail-sheet" onCloseAutoFocus={(event) => { event.preventDefault(); returnFocus() }}>
        {item && <>
          <div className="sheet-head">
            <div><Dialog.Title>Объявление</Dialog.Title><Dialog.Description className="sr-only">{item.listing.title}</Dialog.Description></div>
            <Dialog.Close asChild><button type="button" className="icon-btn" aria-label="Закрыть"><X size={20} /></button></Dialog.Close>
          </div>
          <div className="sheet-scroll">
            <Picture item={item} eager detail url={photos[photoIndex] ?? item.listing.image_url} />
            {photos.length > 1 && <div className="detail-gallery" role="group" aria-label="Фотографии объявления">
              {photos.map((url, index) => <button type="button" key={url + index} className={"gallery-thumb " + (index === photoIndex ? "is-active" : "")} aria-label={`Фото ${index + 1}`} aria-pressed={index === photoIndex} onClick={() => setPhotoIndex(index)}>
                <img src={url} alt="" loading="lazy" referrerPolicy="no-referrer" />
              </button>)}
            </div>}
            <div className="detail-body">
              <p className="detail-price">{price(item.listing.price_kzt)}</p>
              <h2 className="detail-title">{item.listing.title}</h2>
              <div className="card-meta">
                <span><MapPin size={15} />{item.listing.city || "Город не указан"}</span>
                <span><CalendarDays size={15} />{date(item.listing.published_at)}</span>
              </div>
              {item.market && <div className="market-box">
                <strong>Медиана {price(item.market.median)}</strong>
                <span>{marketScopeLabel(item.market.scope)} · выборка {item.market.count} · сопоставимость {comparabilityLabel(item.market.comparability)}</span>
                <span className="market-range">Диапазон похожих: {price(item.market.low)} - {price(item.market.high)}</span>
                {item.listing.price_kzt !== null && <span className="market-compare">Ваша цена: {price(item.listing.price_kzt)} · {item.listing.price_kzt < item.market.median ? "ниже медианы" : item.listing.price_kzt > item.market.median ? "выше медианы" : "на уровне медианы"}{item.market.comparability === "low" ? " (сопоставимость низкая, ориентир условный)" : ""}</span>}
                {isBelowMarket(item) && item.listing.price_kzt !== null && <span className="market-below">Ниже медианы на {Math.round((item.market.median - item.listing.price_kzt) * 100 / item.market.median)}%</span>}
              </div>}
              {priceHistory && priceHistory.length > 1 && <section className="detail-section price-history" aria-label="История цены">
                <h4>История цены</h4>
                <PriceChart points={priceHistory} />
                <ul>{priceHistory.map((point, index) => <li key={index}>
                  <span>{new Date(point.recorded_at).toLocaleDateString("ru-RU", { day: "numeric", month: "short" })}</span>
                  <strong>{price(point.price_kzt)}</strong>
                </li>)}</ul>
              </section>}
              <section className="detail-section analysis-section" aria-label="Оценка объявления">
                <div className="analysis-heading">
                  <h3>{assessmentStatus(item)}</h3>
                  {item.analysis && <span className={"score-badge " + scoreClass(item.analysis.score)}><Sparkles size={15} /> {item.analysis.score}/10</span>}
                </div>
                {item.analysis && <>
                  <p>{item.analysis.summary}</p>
                  {item.analysis.confidence != null && <p className="analysis-confidence">Уверенность модели: {item.analysis.confidence}/10</p>}
                  {item.analysis.pros.length > 0 && <div><h4>Почему подходит</h4><ul className="pros">{item.analysis.pros.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                  {item.analysis.risks.length > 0 && <div><h4>Что проверить</h4><ul className="risks">{item.analysis.risks.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                  {(item.analysis.photo_findings?.length ?? 0) > 0 && <div><h4>Что видно на фото</h4><ul>{item.analysis.photo_findings?.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                  {(item.analysis.matched_requirements?.length ?? 0) > 0 && <div><h4>Подтверждённые требования</h4><ul className="pros">{item.analysis.matched_requirements?.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                  {(item.analysis.missing_information?.length ?? 0) > 0 && <div><h4>Не хватает данных</h4><ul>{item.analysis.missing_information?.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                  {(item.analysis.confirmed_specs?.length ?? 0) > 0 && <div><h4>Подтверждённые характеристики</h4><ul className="pros">{item.analysis.confirmed_specs?.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                  {(item.analysis.seller_claims?.length ?? 0) > 0 && <div><h4>Со слов продавца</h4><ul>{item.analysis.seller_claims?.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                  {(item.analysis.assumptions?.length ?? 0) > 0 && <div><h4>Предположения модели</h4><ul className="risks">{item.analysis.assumptions?.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                  {(item.analysis.questions_to_seller?.length ?? 0) > 0 && <div><h4>Спросить у продавца</h4><ul>{item.analysis.questions_to_seller?.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                </>}
              </section>
              {attributes.length > 0 && <section className="detail-section"><h3>Характеристики</h3>
                <dl>{attributes.map(([key, value]) => <div className="kv-row" key={key}><dt>{key}</dt><dd>{String(value)}</dd></div>)}</dl>
              </section>}
            </div>
          </div>
          <div className="sheet-footer detail-actions">
            <button type="button" className="btn btn-outline" disabled={saving} aria-pressed={item.favorite} aria-label={item.favorite ? "Убрать из избранного" : "Сохранить объявление"} onClick={() => toggle(item)}>
              <Bookmark size={19} fill={item.favorite ? "currentColor" : "none"} />{item.favorite ? "Сохранено" : "Сохранить"}
            </button>
            {olxUrl && <a className="btn btn-primary" href={olxUrl} target="_blank" rel="noopener noreferrer" onClick={(event) => {
              const webApp = telegramWebApp()
              if (webApp?.initData && webApp.openLink) {
                event.preventDefault()
                webApp.openLink(olxUrl)
              }
            }}>На OLX <ArrowUpRight size={18} /></a>}
          </div>
        </>}
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
