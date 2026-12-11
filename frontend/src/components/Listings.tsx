import * as Dialog from "@radix-ui/react-dialog"
import { useEffect, useState } from "react"
import { ArrowUpRight, Bookmark, CalendarDays, ImageOff, MapPin, Sparkles, X } from "lucide-react"
import { telegramWebApp } from "../telegram"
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

function Picture({ item, eager = false, detail = false }: { item: Listing; eager?: boolean; detail?: boolean }) {
  const [failed, setFailed] = useState(false)
  const source = safeImageUrl(item.listing.image_url)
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

export function ListingDetail({ item, close, toggle, saving, returnFocus }: { item: Listing | null; close: () => void; toggle: (item: Listing) => void; saving: boolean; returnFocus: () => void }) {
  const attributes = item?.listing.attributes ? Object.entries(item.listing.attributes).filter(([, value]) => value !== null && value !== "") : []
  const olxUrl = item ? safeOlxLink(item.listing.url) : null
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
            <Picture item={item} eager detail />
            <div className="detail-body">
              <p className="detail-price">{price(item.listing.price_kzt)}</p>
              <h2 className="detail-title">{item.listing.title}</h2>
              <div className="card-meta">
                <span><MapPin size={15} />{item.listing.city || "Город не указан"}</span>
                <span><CalendarDays size={15} />{date(item.listing.published_at)}</span>
              </div>
              <section className="detail-section analysis-section" aria-label="Оценка объявления">
                <div className="analysis-heading">
                  <h3>{assessmentStatus(item)}</h3>
                  {item.analysis && <span className={"score-badge " + scoreClass(item.analysis.score)}><Sparkles size={15} /> {item.analysis.score}/10</span>}
                </div>
                {item.analysis && <>
                  <p>{item.analysis.summary}</p>
                  {item.analysis.pros.length > 0 && <div><h4>Почему подходит</h4><ul className="pros">{item.analysis.pros.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
                  {item.analysis.risks.length > 0 && <div><h4>Что проверить</h4><ul className="risks">{item.analysis.risks.map((line, index) => <li key={index}>{line}</li>)}</ul></div>}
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
