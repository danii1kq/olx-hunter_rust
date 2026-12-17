import { ListingChat } from "./ListingChat"
import * as Dialog from "@radix-ui/react-dialog"
import { useEffect, useState } from "react"
import {
  ArrowUpRight, Bookmark, Check, ChevronDown, Copy, EyeOff, MapPin, PawPrint, RefreshCw, RotateCcw, SlidersHorizontal, X,
} from "lucide-react"
import type { Request } from "../hooks/useSession"
import { date, safeImageUrl, safeOlxLink } from "../lib/listing"
import { defaultPetFilters, type PetCard, type PetFact, type PetFilters, type PetSearchResponse } from "../types"
import { Gallery } from "./Gallery"

import { telegramWebApp } from "../telegram"
import { PetFiltersSheet, PetStart, preferences } from "./PetSearch"

const fieldLabels: Record<string, string> = {
  species: "Вид", name: "Имя", sex: "Пол", age: "Возраст", color: "Окрас", breed: "Порода",
  litter_trained: "Лоток", scratching_post: "Когтеточка", neutered: "Стерилизация",
  vaccinated: "Прививки", parasites_treated: "Обработка от паразитов", passport: "Ветпаспорт",
  temperament: "Характер", health: "Здоровье", food_care: "Питание и уход", reason: "Причина отдачи",
  multiple_pets: "Несколько животных", district: "Район", handover: "Передача", delivery: "Доставка",
}

const reasonLabels: Record<string, string> = {
  unknown_age: "Уточните возраст",
  unknown_sex: "Уточните пол",
  litter_in_progress: "Сейчас приучается к лотку",
  litter_in_gift: "Лоток предлагают в подарок, приученность не подтверждена",
  litter_unknown: "Не указано, приучен ли питомец к лотку",
  litter_ambiguous: "Приученность к лотку описана неоднозначно",
  litter_ambiguous_partial: "Приученность к лотку неполная",
  neutered_required: "Не подтверждена стерилизация",
  vaccinated_required: "Не подтверждены прививки",
}

const questionByField: Record<string, string> = {
  litter_trained: "приучен ли питомец к лотку",
  neutered: "стерилизован или кастрирован питомец",
  vaccinated: "сделаны ли прививки",
  parasites_treated: "обработан ли питомец от паразитов",
  passport: "есть ли ветеринарный паспорт",
  health: "есть ли особенности здоровья",
  sex: "какого пола питомец",
  age: "сколько питомцу месяцев или лет",
  breed: "какой породы питомец",
  color: "какого окраса питомец",
  temperament: "какой у питомца характер",
  food_care: "какой корм и уход ему нужны",
  reason: "почему питомца отдают",
  multiple_pets: "сколько животных в объявлении",
  district: "в каком районе Алматы находится питомец",
  handover: "как удобно забрать питомца",
  delivery: "возможна ли доставка",
  name: "как зовут питомца",
  scratching_post: "приучен ли питомец к когтеточке",
}


function litter(card: PetCard) {
  if (card.profile.litter_trained.state === "confirmed") return "Знает лоток"
  if (card.profile.litter_trained.state === "denied") return "Не приучен к лотку"
  if (card.reasons.includes("litter_in_progress")) return "Приучается к лотку"
  return "Уточнить про лоток"
}

function summary(card: PetCard) {
  const { sex, age, color } = card.profile
  return [sex.value === "male" ? "Мальчик" : sex.value === "female" ? "Девочка" : "",
    age.value, color.value].filter(Boolean).join(" · ")
}

function PetPhoto({ card }: { card: PetCard }) {
  const [failed, setFailed] = useState(false)
  const photo = safeImageUrl(card.listing.image_url) ?? safeImageUrl(card.listing.photos?.[0])
  return <span className="pet-photo">{photo && !failed
    ? <img src={photo} alt="" loading="lazy" referrerPolicy="no-referrer" onError={() => setFailed(true)} />
    : <PawPrint size={29} />}
    {photo && !failed && card.listing.photos.length > 1 && <small>{card.listing.photos.length} фото</small>}
  </span>
}

type Actions = {
  card: PetCard; saving: boolean; favorite: () => void; hide: () => void
}

function Save({ card, saving, favorite }: Actions) {
  return <button className="icon-btn pet-save" aria-pressed={card.favorite} disabled={saving}
    aria-label={card.favorite ? "В избранном" : "В избранное"} onClick={favorite}>
    <Bookmark size={21} fill={card.favorite ? "currentColor" : "none"} />
  </button>
}

function PetRow({ open, ...props }: Actions & { open: () => void }) {
  const { card, hide, saving } = props
  const { listing, profile } = card
  return <article className="pet-card">
    <button className="pet-card-main" onClick={open}>
      <PetPhoto card={card} />
      <span className="pet-info">
        <strong>{listing.title}</strong>
        {summary(card) && <span>{summary(card)}</span>}
        <span className={profile.litter_trained.state === "confirmed" ? "pet-positive" : "pet-doubt"}>
          {profile.litter_trained.state === "confirmed" && <Check size={15} />}{litter(card)}
        </span>
        <small>{listing.district?.replace(/ район$/i, "") || listing.city} · {date(listing.created_at ?? listing.published_at)}</small>
      </span>
    </button>
    <aside><Save {...props} /><button className="icon-btn pet-hide" aria-label={card.hidden ? "Вернуть в выдачу" : "Скрыть объявление"}
      onClick={hide} disabled={saving}>{card.hidden ? <RotateCcw size={18} /> : <EyeOff size={18}/>}</button></aside>
  </article>
}

function PetDetail({ close, request, token, ...props }: Actions & { close: () => void; request: Request; token: string }) {
  const { card, saving, hide } = props
  const { profile, listing } = card
  const [copy, setCopy] = useState<"ready"|"ok"|"manual">("ready")
  const [error, setError] = useState("")
  const url = safeOlxLink(listing.url)
  const missing = ["litter_trained","age","sex","vaccinated","neutered","food_care","health","handover","scratching_post"]
    .filter(field => (profile[field as keyof typeof profile] as PetFact)?.state === "unknown")
    .map(field => questionByField[field]).slice(0,3)
  const message = "Здравствуйте! Пишу по объявлению «" + listing.title + "». Питомец ещё ищет дом? " +
    (missing.length ? "Подскажите, пожалуйста, " + missing.join(", ") + "? " : "") + "Когда можно познакомиться?"
  const why = card.reasons.map(k => reasonLabels[k]).filter(Boolean)
  const facts = (title: string, fields: string[]) => {
    const known = fields.filter(k => (profile[k as keyof typeof profile] as PetFact)?.state !== "unknown")
    if (!known.length) return null
    return <section className="pet-block"><h3>{title}</h3><dl>{known.map(k => {
      const fact = profile[k as keyof typeof profile] as PetFact
      const binary = ["neutered","vaccinated","parasites_treated","passport","scratching_post","delivery"].includes(k)
      return <div key={k}><dt>{fieldLabels[k]}</dt><dd>{binary ? fact.state === "confirmed" ? "Да" : "Нет" : fact.value}</dd></div>
    })}</dl></section>
  }
  return <Dialog.Root open onOpenChange={v => !v && close()}><Dialog.Portal>
    <Dialog.Overlay className="dialog-overlay" />
    <Dialog.Content className="sheet detail-sheet pet-detail-sheet"
      onOpenAutoFocus={e => { e.preventDefault(); (e.currentTarget as HTMLElement).focus() }}>
      <Dialog.Close className="icon-btn close-detail" aria-label="Закрыть карточку питомца"><X size={20} /></Dialog.Close>
      <div className="sheet-scroll detail-content">
        <Gallery listing={listing} onFullscreen={() => {}} />
        <div className="detail-copy">
          <div className="pet-loc"><MapPin size={15}/>{listing.district || listing.city} · {date(listing.created_at ?? listing.published_at)}</div>
          <Dialog.Title>{listing.title}</Dialog.Title>
          <Dialog.Description>{[summary(card), "Бесплатно"].filter(Boolean).join(" · ")}</Dialog.Description>
          <div className="pet-proof">
            <strong>{litter(card)}</strong>
            {profile.litter_trained.quote && <p>«{profile.litter_trained.quote}»</p>}
            {why.map(line => <p key={line}>{line}</p>)}
          </div>
          {facts("О питомце", ["name","breed","temperament","multiple_pets","reason"])}
          {facts("Уход и здоровье", ["neutered","vaccinated","parasites_treated","passport","scratching_post","health","food_care"])}
          {facts("Передача", ["handover","delivery"])}
          <details className="detail-section" open><summary>Описание хозяина<ChevronDown size={18}/></summary>
            <p className="pet-description">{listing.description || "Без описания"}</p>
          </details>
          <section className="pet-block pet-note">
            <h3>Что уточнить</h3><p>{message}</p>
            <button className="btn btn-outline" onClick={async () => {
              try { await navigator.clipboard.writeText(message); setCopy("ok") } catch { setCopy("manual") }
            }}>{copy === "ok" ? <Check size={17}/> : <Copy size={17}/>}{copy === "ok" ? "Скопировано" : "Скопировать сообщение владельцу"}</button>
            {copy === "manual" && <small role="alert">Выделите и скопируйте текст выше.</small>}
          </section>
          <button className="btn btn-ghost pet-hide" onClick={hide} disabled={saving}>
            {card.hidden ? <RotateCcw size={17}/> : <EyeOff size={17}/>}{card.hidden ? "Вернуть в выдачу" : "Скрыть объявление"}
          </button>
          {error && <p role="alert">{error}</p>}
        </div>
      </div>
      <div className="sheet-footer detail-actions with-chat">
        <Save {...props} />
        <ListingChat item={card} token={token} request={request} />
        {url ? <a className="btn btn-primary" href={url} target="_blank" rel="noopener noreferrer" onClick={e => {
          const tg = telegramWebApp()
          if (tg?.initData && tg.openLink) {
            e.preventDefault()
            try { tg.openLink(url) } catch { setError("Не удалось открыть OLX") }
          }
        }}>Открыть на OLX <ArrowUpRight size={18}/></a> : <span>Ссылка недоступна</span>}
      </div>
    </Dialog.Content>
  </Dialog.Portal></Dialog.Root>
}

type Library = { latest: PetSearchResponse | null; marked: PetCard[] }
type Tab = "suitable" | "clarify" | "hidden"

export function PetMode({ request, token, bookmarks, findPets, onDetailChange }: {
  request: Request; token: string; bookmarks: boolean; findPets: () => void; onDetailChange: (open: boolean) => void
}) {
  const [data, setData] = useState<Library>({ latest: null, marked: [] })
  const [tab, setTab] = useState<Tab>("suitable")
  const [loading, setLoading] = useState(true)
  const [searching, setSearching] = useState(false)
  const [error, setError] = useState("")
  const [options, setOptions] = useState(false)
  const [selected, select] = useState<number | null>(null)
  const [saving, setSaving] = useState<ReadonlySet<number>>(new Set())
  const [undo, setUndo] = useState<PetCard | null>(null)
  const { latest, marked } = data
  const filters = latest?.filters ?? defaultPetFilters
  const cards = latest?.cards ?? []
  const visible = cards.filter(c => !c.hidden)
  const saved = marked.filter(c => c.favorite && !c.hidden)
  const hidden = marked.filter(c => c.hidden)
  const shown = bookmarks ? saved : tab === "hidden" ? hidden : visible.filter(c => c.decision === tab)
  const detail = shown.find(c => c.id === selected)
  const partial = (latest?.stats as { sources?: { errors: number; error?: string }[] })?.sources?.some(s => s.errors || s.error)
  useEffect(() => {
    onDetailChange(!!detail || options)
    return () => onDetailChange(false)
  }, [!!detail, options, onDetailChange])
  useEffect(() => {
    if (!undo) return
    const id = window.setTimeout(() => setUndo(null), 5500)
    return () => clearTimeout(id)
  }, [undo])
  useEffect(() => {
    const ctrl = new AbortController()
    request<Library>("/api/pets/library", token, { signal: ctrl.signal }).then(res => {
      if (!ctrl.signal.aborted) {
        setData(res)
        if (res.latest?.cards.length && !res.latest.cards.some(c => c.decision === "suitable")) setTab("clarify")
      }
    }).catch(() => {
      if (!ctrl.signal.aborted) setError("Не удалось загрузить прошлый поиск. Попробуйте открыть раздел снова.")
    }).finally(() => { if (!ctrl.signal.aborted) setLoading(false) })
    return () => ctrl.abort()
  }, [request,token])
  async function search(query: PetFilters) {
    if (searching) return
    setSearching(true); setError(""); setOptions(false); setUndo(null)
    try {
      const result = await request<PetSearchResponse>("/api/pets/search", token, {
        method: "POST", body: JSON.stringify(query), signal: AbortSignal.timeout(75000),
      })
      setData(old => ({ latest: result, marked: old.marked.map(c => result.cards.find(o => o.id === c.id) ?? c) }))
      setTab(result.cards.some(c => c.decision === "suitable") || !result.cards.length ? "suitable" : "clarify")
      window.scrollTo(0,0)
    } catch { setError("Не удалось обновить объявления. Повторите поиск чуть позже.") }
    finally { setSearching(false) }
  }
  async function mark(card: PetCard, key: "favorite" | "hidden", value: boolean) {
    if (saving.has(card.id)) return
    setSaving(old => new Set(old).add(card.id)); setError("")
    try {
      const res = await request<Record<string,boolean>>("/api/pets/" + card.id + (key === "favorite" ? "/favorite" : "/hide"),
        token, { method: "POST", body: JSON.stringify({ [key]: value }) })
      const updated = { ...card, [key]: res[key] }
      setData(old => {
        const others = old.marked.filter(c => c.id !== card.id)
        const marked = updated.favorite || updated.hidden ? [updated, ...others] : others
        return { marked, latest: old.latest && { ...old.latest, cards: old.latest.cards.map(c => c.id === card.id ? updated : c) } }
      })
      if (key === "hidden") {
        select(null); setUndo(value ? updated : null)
        if (!value && !cards.some(c => c.id === card.id)) {
          const library = await request<Library>("/api/pets/library", token)
          setData(library)
        }
      } else if (bookmarks && !value) select(null)
    } catch { setError("Не удалось сохранить изменение. Попробуйте ещё раз.") }
    finally { setSaving(old => { const next = new Set(old); next.delete(card.id); return next }) }
  }
  function actions(card: PetCard) {
    return { card, saving: saving.has(card.id) || searching, favorite: () => void mark(card, "favorite", !card.favorite),
      hide: () => void mark(card, "hidden", !card.hidden) }
  }
  if (loading) return <div className="pet-wait" role="status">Загружаем подборку…</div>
  const empty = bookmarks ? "Здесь будут сохранённые кошки" : tab === "hidden" ? "Нет скрытых объявлений" :
    tab === "clarify" ? "Нет объявлений для уточнения" : "Пока нет совпадений"
  return <div className="pet-mode">
    {error && <div className="toast toast-error" role="alert">{error}<button className="icon-btn" aria-label="Закрыть ошибку" onClick={() => setError("")}><X size={18}/></button></div>}
    {!bookmarks && !latest && tab !== "hidden" && <PetStart filters={filters} busy={searching} search={() => search(filters)} edit={() => setOptions(true)} />}
    {!bookmarks && latest && <div className="pet-results">
      <div className="pet-query">
        <button onClick={() => setOptions(true)} disabled={searching}>
          <SlidersHorizontal size={19}/><span>Фильтры<small>{preferences(filters)}</small></span>
        </button>
        <button className="btn btn-primary" disabled={searching || saving.size > 0} onClick={() => search(filters)}>
          <RefreshCw size={16} className={searching ? "spin" : ""}/>{searching ? "Ищем…" : "Обновить"}
        </button>
      </div>
      <p role="status">{searching ? "Проверяем новые объявления на OLX…" :
        "Бесплатно в Алматы · Поиск " + date(latest.created_at)}</p>
      {partial && <p className="form-error">OLX вернул часть объявлений. Обновите подборку позже.</p>}
    </div>}
    {!bookmarks && (latest || tab === "hidden") && <div className="tabs pet-tabs" role="tablist" aria-label="Результаты поиска питомцев">
      {(["suitable","clarify","hidden"] as const).map(key => {
        const count = key === "hidden" ? hidden.length : visible.filter(c => c.decision === key).length
        if (key === "hidden" && !count && key !== tab) return null
        return <button key={key} role="tab" aria-selected={key === tab} aria-pressed={key === tab} onClick={() => setTab(key)}>
          {{ suitable: "Подходят", clarify: "Уточнить", hidden: "Скрытые" }[key]}<small>{count}</small>
        </button>
      })}
    </div>}
    {tab === "clarify" && !bookmarks && shown.length > 0 && <p className="pet-hint">В объявлении не хватает сведений. Откройте карточку, чтобы скопировать вопросы хозяину.</p>}
    {!latest && !bookmarks && tab !== "hidden" && hidden.length > 0 && <button className="btn btn-ghost" onClick={() => setTab("hidden")}>Скрытые ({hidden.length})</button>}
    {shown.map(card => <PetRow key={card.id} {...actions(card)} open={() => select(card.id)} />)}
    {!shown.length && (bookmarks || latest || tab === "hidden") && <div className="empty">
      <PawPrint /><h2>{empty}</h2>
      <p>{bookmarks ? "Нажмите на закладку у объявления, чтобы сохранить его здесь." : "Попробуйте другие условия или вернитесь к подборке."}</p>
      <button className="btn btn-outline" onClick={() => bookmarks ? findPets() : tab === "suitable" ? setOptions(true) : setTab("suitable")}>
        {bookmarks ? "К питомцам" : tab === "suitable" ? "Изменить фильтры" : "К подборке"}
      </button>
    </div>}
    {options && <PetFiltersSheet filters={filters} close={() => setOptions(false)} apply={search}/>}
    {detail && <PetDetail request={request} token={token} key={detail.id} {...actions(detail)} close={() => select(null)} />}
    {undo && !detail && !options && <div className="toast" role="status">Объявление скрыто<button className="btn" onClick={() => mark(undo, "hidden", false)}>Отменить</button></div>}
  </div>
}
