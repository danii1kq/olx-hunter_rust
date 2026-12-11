import * as Dialog from "@radix-ui/react-dialog"
import { useEffect, useState } from "react"
import { AlertTriangle, ArrowUpRight, Bookmark, CalendarDays, Check, ImageOff, MapPin, Sparkles, X } from "lucide-react"
import type { Listing } from "../types"

export function price(value: number | null) {
  return value === null ? "Цена не указана" : `${new Intl.NumberFormat("ru-RU").format(value)} ₸`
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
    wrong_city: "Другой город",
    outside_age_window: "За пределами периода",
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

function Picture({ item }: { item: Listing }) {
  const [failed, setFailed] = useState(false)
  const source = safeImageUrl(item.listing.image_url)
  useEffect(() => setFailed(false), [source])
  return <div className="card-photo">{source && !failed
    ? <img src={source} alt="" loading="lazy" referrerPolicy="no-referrer" onError={() => setFailed(true)} />
    : <div className="card-photo-placeholder"><ImageOff size={28} /></div>}</div>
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

export function ListingCards({ items, select, toggle, saving }: { items: Listing[]; select: (item: Listing) => void; toggle: (item: Listing) => void; saving: ReadonlySet<number> }) {
  return <div className="feed">{items.map((item) => <article className="card" key={`${item.run_id}-${item.id}`}>
    <button type="button" style={{ display: "block", width: "100%", padding: 0, border: 0, background: "none" }} onClick={() => select(item)} aria-label={`Подробнее: ${item.listing.title}`}>
      <Picture item={item} />
      {item.analysis && <span className={`score-badge ${scoreClass(item.analysis.score)}`}><Sparkles size={14} /> {item.analysis.score}/10</span>}
    </button>
    <button type="button" className={`fav-btn ${item.favorite ? "saved" : ""}`} disabled={saving.has(item.id)} onClick={() => toggle(item)} aria-label={item.favorite ? "Убрать из избранного" : "В избранное"} aria-pressed={item.favorite}>
      <Bookmark size={20} fill={item.favorite ? "currentColor" : "none"} />
    </button>
    <div className="card-body">
      <p className="card-price">{price(item.listing.price_kzt)}</p>
      <button type="button" className="card-title" onClick={() => select(item)}>{item.listing.title}</button>
      <p className="card-summary">{item.analysis?.summary || assessmentStatus(item)}</p>
      <div className="card-meta">
        <span><MapPin size={14} />{item.listing.city || "Город не указан"}</span>
        <span><CalendarDays size={14} />{date(item.listing.published_at)}</span>
      </div>
    </div>
  </article>)}</div>
}

export function ListingDetail({ item, close, toggle, saving }: { item: Listing | null; close: () => void; toggle: (item: Listing) => void; saving: boolean }) {
  const attributes = item?.listing.attributes ? Object.entries(item.listing.attributes).filter(([, value]) => value !== null && value !== "") : []
  const olxUrl = item ? safeOlxLink(item.listing.url) : null
  return <Dialog.Root open={!!item} onOpenChange={(open) => { if (!open) close() }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="sheet" aria-describedby={undefined}>
    {item && <>
      <div className="sheet-head">
        <strong>{assessmentStatus(item)}</strong>
        <Dialog.Close asChild><button type="button" className="icon-btn" aria-label="Закрыть"><X size={20} /></button></Dialog.Close>
      </div>
      <Dialog.Title className="sr-only">Объявление: {item.listing.title}</Dialog.Title>
      <Dialog.Description className="sr-only">Подробности и оценка объявления</Dialog.Description>
      <div className="detail-photo">{safeImageUrl(item.listing.image_url) ? <img src={safeImageUrl(item.listing.image_url)!} alt="" referrerPolicy="no-referrer" /> : <div className="card-photo-placeholder"><ImageOff size={32} /></div>}</div>
      <div className="detail-body">
        {item.analysis && <span className={`score-badge score-inline ${scoreClass(item.analysis.score)}`}><Sparkles size={14} /> {item.analysis.score}/10 · {verdictLabel(item.analysis.verdict)}</span>}
        <h2 className="detail-title">{item.listing.title}</h2>
        <p className="detail-price">{price(item.listing.price_kzt)}</p>
        <div className="detail-meta">
          <span><MapPin size={15} />{item.listing.city || "Город не указан"}</span>
          <span><CalendarDays size={15} />Обновлено: {date(item.listing.published_at)}</span>
        </div>
        {item.analysis ? <>
          <div className="detail-section"><h3>Кратко</h3><p>{item.analysis.summary}</p></div>
          <div className="detail-section"><h3>Почему подходит</h3>{item.analysis.pros.length ? <ul className="pros">{item.analysis.pros.map((line, i) => <li key={i}>{line}</li>)}</ul> : <p>Не указано</p>}</div>
          <div className="detail-section"><h3>На что обратить внимание</h3>{item.analysis.risks.length ? <ul className="risks">{item.analysis.risks.map((line, i) => <li key={i}>{line}</li>)}</ul> : <p>Явных рисков не указано</p>}</div>
        </> : <div className="detail-section"><p>Оценка недоступна для этого объявления.</p></div>}
        {attributes.length > 0 && <div className="detail-section"><h3>Характеристики</h3>
          {attributes.map(([key, value]) => <div className="kv-row" key={key}><span>{key}</span><span>{String(value)}</span></div>)}
        </div>}
        <div className="detail-actions">
          {olxUrl && <a className="btn btn-primary" href={olxUrl} target="_blank" rel="noopener noreferrer" style={{ textDecoration: "none" }}>Открыть на OLX <ArrowUpRight size={18} /></a>}
          <button type="button" className="btn btn-outline" disabled={saving} aria-pressed={item.favorite} onClick={() => toggle(item)}>
            <Bookmark size={18} fill={item.favorite ? "currentColor" : "none"} />{item.favorite ? "В избранном" : "Сохранить"}
          </button>
        </div>
        <p className="form-hint" style={{ display: "flex", gap: 6, alignItems: "center" }}><Check size={14} />Проверьте объявление лично перед покупкой.</p>
        <p className="form-hint" style={{ display: "flex", gap: 6, alignItems: "center" }}><AlertTriangle size={14} />Оценка помогает выбрать, но не гарантирует сделку.</p>
      </div>
    </>}
  </Dialog.Content></Dialog.Portal></Dialog.Root>
}
