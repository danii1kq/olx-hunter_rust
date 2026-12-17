import { ListingChat } from "./ListingChat"
import * as Dialog from "@radix-ui/react-dialog"
import { useState } from "react"
import { ArrowUpRight, Bookmark, ChevronDown, Copy, Check, ImageOff, RefreshCw, TrendingDown, X } from "lucide-react"
import { telegramWebApp } from "../telegram"
import { price, isBelowMarket, assessmentStatus, date, safeImageUrl, safeOlxLink } from "../lib/listing"
import { Pricing } from "./Pricing"
import { Gallery } from "./Gallery"
import type { Request } from "../hooks/useSession"
import type { Listing, ListingAnalysis } from "../types"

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

function Thumbnail({ item, eager }: { item: Listing; eager: boolean }) {
  const [failed, setFailed] = useState("")
  const url = safeImageUrl(item.listing.image_url) ?? safeImageUrl(item.listing.photos?.[0])
  return <span className="card-photo">{url && url !== failed
    ? <img src={url} alt="" loading={eager ? "eager" : "lazy"} referrerPolicy="no-referrer" onError={() => setFailed(url)} />
    : <ImageOff size={24} aria-label="Фото недоступно" />}</span>
}

function Highlight({ item }: { item: Listing }) {
  const drop = item.price_drop_percent
  if (drop && drop > 0) return <span className="saving"><TrendingDown size={15} />Цена снизилась на {drop}%</span>
  if (isBelowMarket(item)) {
    const median = item.market?.stats?.median ?? 0
    const diff = median > 0 ? Math.round(100 * (1 - item.listing.price_kzt! / median)) : 0
    if (diff) return <span className="saving">На {diff}% ниже рынка</span>
  }
  if (item.is_new) return <span className="fresh">Новое</span>
  if (item.analysis_stale) return <span className="reason">Оценка устарела</span>
  return <span className="reason">{assessmentStatus(item)}</span>
}

function Score({ score }: { score: number }) {
  return <span className="score" aria-label={"Оценка " + score + " из 10"}>{score}<small>/10</small></span>
}

function Favorite({ item, saving, toggle }: { item: Listing; saving: boolean; toggle: () => void }) {
  return <button className="icon-btn fav-btn" disabled={saving} onClick={toggle}
    aria-label={item.favorite ? "Убрать из избранного" : "В избранное"} aria-pressed={item.favorite}>
    <Bookmark size={21} fill={item.favorite ? "currentColor" : "none"} strokeWidth={1.8} />
  </button>
}

export function ListingCards({ items, select, toggle, saving, current }: {
  items: Listing[]; select: (item: Listing, trigger: HTMLElement) => void
  toggle: (item: Listing) => void; saving: ReadonlySet<number>; current?: number
}) {
  return <div className="feed">{items.map((item, index) => <article className="card" key={item.run_id + "-" + item.id} data-current={item.id === current}>
    <button className="card-main" onClick={event => select(item, event.currentTarget)}>
      <Thumbnail item={item} eager={index < 4} />
      <span className="card-body">
        <span className="card-title">{item.listing.title}</span>
        <span className="card-price">{price(item.listing.price_kzt)}</span>
        <Highlight item={item} />
        <span className="card-meta">{[item.listing.city, date(item.listing.published_at)].filter(Boolean).join(" · ")}</span>
      </span>
      {item.analysis && !item.analysis_stale && <Score score={item.analysis.score} />}
    </button>
    <Favorite item={item} saving={saving.has(item.id)} toggle={() => toggle(item)} />
  </article>)}</div>
}

function Block({ title, children }: { title: string; children: React.ReactNode }) {
  return <details className="detail-section">
    <summary>{title}<ChevronDown size={18} /></summary>
    <div className="block-content">{children}</div>
  </details>
}

function Questions({ questions }: { questions: string[] }) {
  const [copied, setCopied] = useState(false)
  const [failed, setFailed] = useState(false)
  async function copy() {
    try {
      await navigator.clipboard.writeText(questions.join("\n"))
      setCopied(true)
      setFailed(false)
    } catch { setFailed(true) }
  }
  return <Block title="Спросить у продавца">
    <p className="questions">{questions.join("\n")}</p>
    <button className="btn btn-outline" onClick={copy}>{copied ? <Check size={17} /> : <Copy size={17} />}
      {copied ? "Скопировано" : "Скопировать вопросы"}</button>
    {failed && <p role="alert">Выделите текст вопросов и скопируйте вручную.</p>}
  </Block>
}

function ComponentScores({ analysis: a }: { analysis: ListingAnalysis }) {
  const rows: [string, number | null | undefined][] = [
    ["Соответствие требованиям", a.requirements_score],
    ["Техническое состояние", a.condition_score],
    ["Достоверность объявления", a.trust_score],
    ["Выгодность цены", a.price_score],
    ["Риски покупки", a.risk_score],
  ]
  const present = rows.filter(([, value]) => value != null)
  if (!present.length) return null
  return <section className="score-components">
    <h4>Детализация оценки</h4>
    {present.map(([label, value]) => <div className="score-component" key={label}>
      <span>{label}</span>
      <span className="score-bar" aria-hidden="true"><span style={{ width: `${Math.max(0, Math.min(10, value ?? 0)) * 10}%` }} /></span>
      <strong>{value}/10</strong>
    </div>)}
  </section>
}

function Analysis({ analysis: a }: { analysis: ListingAnalysis }) {
  const groups: [string, string[] | undefined][] = [
    ["Почему подходит", a.pros], ["Что проверить", a.risks], ["Что видно на фото", a.photo_findings],
    ["Соответствие требованиям", a.matched_requirements], ["Не хватает данных", a.missing_information],
    ["Подтверждённые характеристики", a.confirmed_specs], ["Со слов продавца", a.seller_claims],
    ["Предположения модели", a.assumptions],
  ]
  return <>
    {!!a.questions_to_seller?.length && <Questions questions={a.questions_to_seller} />}
    <Block title="Подробный разбор">
      {a.confidence != null && <p>Уверенность модели {a.confidence}/10</p>}
      <ComponentScores analysis={a} />
      {groups.map(([label, lines]) => lines?.length ? <section key={label}>
        <h4>{label}</h4><ul>{lines.map((line, i) => <li key={i}>{line}</li>)}</ul>
      </section> : null)}
    </Block>
  </>
}

type DetailProps = {
  item: Listing; close: () => void; toggle: () => void; saving: boolean; returnFocus: () => void
  token: string; request: Request; wide: boolean; onFullscreen: (open: boolean) => void
  onUpdated?: (item: Listing) => void
}
export function ListingDetail({ item, close, toggle, saving, returnFocus, token, request, wide, onFullscreen, onUpdated }: DetailProps) {
  const { listing, analysis } = item
  const attributes = Object.entries(listing.attributes ?? {}).filter(([, v]) => v !== null && v !== "")
  const url = safeOlxLink(listing.url)
  const risk = analysis?.risks[0] ?? analysis?.missing_information?.[0]
  const stale = !!item.analysis_stale && !!analysis
  const [reanalyzing, setReanalyzing] = useState(false)
  const [reanalyzeError, setReanalyzeError] = useState("")
  async function reanalyze() {
    if (!token || reanalyzing) return
    setReanalyzing(true)
    setReanalyzeError("")
    try {
      const updated = await request<Listing>("/api/listings/" + item.id + "/reanalyze?run_id=" + item.run_id, token, { method: "POST" })
      onUpdated?.(updated)
    } catch (err) {
      setReanalyzeError(err instanceof Error ? err.message : "Не удалось пересчитать оценку.")
    } finally {
      setReanalyzing(false)
    }
  }
  const body = <>
    <div className="sheet-scroll detail-content">
      <Gallery listing={listing} onFullscreen={onFullscreen} />
      <div className="detail-copy">
        <div className="detail-price">{price(listing.price_kzt)}
          {!!item.price_drop_percent && <span className="saving"><TrendingDown size={16} /> −{item.price_drop_percent}%</span>}
        </div>
        <h2>{listing.title}</h2>
        <p className="subtitle">{[listing.city, date(listing.published_at)].filter(Boolean).join(" · ")}</p>
        <section className="verdict">
          {stale ? <>
            <h3>Оценка устарела</h3>
            <p className="market-note">Старые выводы ИИ скрыты, потому что рыночные данные или версия алгоритма изменились.</p>
            <button type="button" className="btn btn-outline" disabled={reanalyzing} onClick={() => void reanalyze()}>
              <RefreshCw size={16} className={reanalyzing ? "spin" : ""} />{reanalyzing ? "Пересчитываем…" : "Пересчитать оценку"}
            </button>
            {reanalyzeError && <p className="market-error" role="alert">{reanalyzeError}</p>}
          </> : <>
            <h3>{assessmentStatus(item)}{analysis && <Score score={analysis.score} />}</h3>
            {risk && <p className="risk"><strong>Риск</strong> · {risk}</p>}
            {analysis?.summary && <p>{analysis.summary}</p>}
          </>}
        </section>
        <Pricing item={item} request={request} token={token} onUpdated={onUpdated} />
        {listing.description?.trim() && <Block title="Описание продавца">
          <p className="seller-description">{listing.description}</p>
        </Block>}
        {analysis && (stale
          ? <details className="detail-section stale-analysis">
              <summary>Старая оценка ИИ (скрыта)<ChevronDown size={18} /></summary>
              <div className="block-content"><Analysis analysis={analysis} /></div>
            </details>
          : <Analysis analysis={analysis} />)}
        {!!attributes.length && <Block title="Характеристики"><dl className="facts">
          {attributes.map(([key, value]) => <div key={key}><dt>{key}</dt><dd>{typeof value === "boolean" ? value ? "Да" : "Нет" : String(value)}</dd></div>)}
        </dl></Block>}
      </div>
    </div>
    <div className="sheet-footer detail-actions with-chat">
      <Favorite item={item} saving={saving} toggle={toggle} />
      <ListingChat item={item} token={token} request={request} onOpen={onFullscreen} />
      {url ? <a className="btn btn-primary" href={url} target="_blank" rel="noopener noreferrer" onClick={event => {
        const webApp = telegramWebApp()
        if (webApp?.initData && webApp.openLink) { event.preventDefault(); webApp.openLink(url) }
      }}>Открыть на OLX <ArrowUpRight size={19} /></a> : <span>Ссылка недоступна</span>}
    </div>
  </>
  if (wide) return <aside className="detail-pane" aria-label="Объявление">{body}</aside>
  return <Dialog.Root open onOpenChange={open => { if (!open) close() }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="sheet detail-sheet" onCloseAutoFocus={event => { event.preventDefault(); returnFocus() }}
        onOpenAutoFocus={event => { event.preventDefault(); (event.currentTarget as HTMLElement)?.focus() }}>
        <Dialog.Title className="sr-only">Объявление</Dialog.Title>
        <Dialog.Description className="sr-only">{listing.title}</Dialog.Description>
        <Dialog.Close asChild><button className="icon-btn close-detail" aria-label="Закрыть объявление"><X size={20} /></button></Dialog.Close>
        {body}
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
