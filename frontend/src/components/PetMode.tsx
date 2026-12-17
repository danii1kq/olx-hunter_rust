import * as Dialog from "@radix-ui/react-dialog"
import { useEffect, useState } from "react"
import {
  ArrowUpRight, Bookmark, Check, ChevronDown, Copy, EyeOff, MapPin, PawPrint, Search, X,
} from "lucide-react"
import type { Request } from "../hooks/useSession"
import { date, safeImageUrl, safeOlxLink } from "../lib/listing"
import { defaultPetFilters, type PetCard, type PetFact, type PetFilters, type PetProfile, type PetSearchResponse } from "../types"
import { Gallery } from "./Gallery"

const fieldLabels: Record<string, string> = {
  species: "Вид", name: "Имя", sex: "Пол", age: "Возраст", color: "Окрас", breed: "Порода",
  litter_trained: "Лоток", scratching_post: "Когтеточка", neutered: "Стерилизация",
  vaccinated: "Прививки", parasites_treated: "Обработка от паразитов", passport: "Ветпаспорт",
  temperament: "Характер", health: "Здоровье", food_care: "Питание и уход", reason: "Причина отдачи",
  multiple_pets: "Несколько животных", district: "Район", handover: "Передача", delivery: "Доставка",
}

const reasonLabels: Record<string, string> = {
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

function factStateLabel(fact: PetFact) {
  if (fact.state === "confirmed") return "подтверждено"
  if (fact.state === "denied") return "нет"
  return "не указано"
}

function factValue(fact: PetFact | undefined, field?: string) {
  if (!fact) return "Не указано"
  if (fact.state === "unknown" && !fact.value) return "Не указано"
  if (field === "sex") {
    if (fact.value === "male") return fact.state === "confirmed" ? "Мальчик" : "Не указан"
    if (fact.value === "female") return fact.state === "confirmed" ? "Девочка" : "Не указан"
    if (fact.value === "mixed") return "Не указан"
  }
  if (field === "species" && fact.value === "cat") return "Кошка"
  if (!fact.value) return fact.state === "denied" ? "Нет" : "Не указано"
  return fact.value
}

function litterLabel(card: PetCard) {
  const fact = card.profile.litter_trained
  if (fact.state === "confirmed") return "К лотку приучен"
  if (fact.state === "denied") return "Не приучен к лотку"
  const value = (fact.value ?? "").toLowerCase()
  if (card.reasons.includes("litter_in_progress") || value.includes("приуча")) return "Приучается к лотку"
  if (card.reasons.includes("litter_in_gift") || value.includes("подар")) return "Лоток в подарок"
  if (card.reasons.includes("litter_ambiguous")) return "Лоток под вопросом"
  return "Лоток не указан"
}

function shortSummary(profile: PetProfile) {
  const age = factValue(profile.age, "age")
  const sex = factValue(profile.sex, "sex")
  const color = factValue(profile.color, "color")
  const breed = factValue(profile.breed, "breed")
  return [
    sex !== "Не указан" && sex !== "Не указано" ? sex : "",
    age !== "Не указано" ? age : "",
    color !== "Не указано" ? color : "",
    breed !== "Не указано" ? breed : "",
  ].filter(Boolean).join(" · ")
}

function ownerMessage(card: PetCard) {
  const questions: string[] = []
  const add = (text: string) => { if (!questions.includes(text)) questions.push(text) }
  if (card.reasons.includes("litter_in_progress")) add("приучается ли питомец к лотку сейчас и когда планируется завершить приучение")
  if (card.reasons.includes("litter_in_gift")) add("приучен ли питомец к лотку, ведь в объявлении лоток указан в подарок")
  if (card.reasons.includes("litter_unknown") || card.reasons.includes("litter_ambiguous")) add("приучен ли питомец к лотку")
  if (card.profile.litter_trained.state === "unknown" && questions.length === 0) add("приучен ли питомец к лотку")
  for (const field of card.profile.missing_info ?? []) {
    if (field === "litter_trained") continue
    const question = questionByField[field]
    if (question && questions.length < 5) add(question)
  }
  if (!questions.length) questions.push("расскажите подробнее о характере питомца и условиях передачи")
  return [
    "Здравствуйте! Интересует объявление «" + card.listing.title + "».",
    "Подскажите, пожалуйста: " + questions.join("; ") + ".",
    "Спасибо!",
  ].join("\n")
}

function Fact({ label, fact, field }: { label: string; fact: PetFact | undefined; field?: string }) {
  return <div className={"pet-fact fact-" + (fact?.state ?? "unknown")}>
    <dt>{label}</dt>
    <dd>
      <span>{factValue(fact, field)}</span>
      <small>{factStateLabel(fact ?? { state: "unknown" })}</small>
    </dd>
  </div>
}

function PetCardView({ card, onOpen, onFavorite, onHide, saving }: {
  card: PetCard
  onOpen: () => void
  onFavorite: () => void
  onHide: () => void
  saving: boolean
}) {
  const photo = safeImageUrl(card.listing.image_url) ?? safeImageUrl(card.listing.photos?.[0])
  const summary = shortSummary(card.profile)
  const place = card.listing.district || card.listing.city || "Алматы"
  return <article className="pet-card" data-decision={card.decision}>
    <button className="pet-card-main" onClick={onOpen} aria-label={"Открыть карточку: " + card.listing.title}>
      <span className="card-photo pet-card-photo">
        {photo ? <img src={photo} alt="" loading="lazy" referrerPolicy="no-referrer" /> : <PawPrint size={26} aria-hidden="true" />}
      </span>
      <span className="pet-card-body">
        <span className="card-title pet-card-title">{card.listing.title}</span>
        {summary && <span className="pet-card-summary">{summary}</span>}
        <span className="pet-badges">
          <span className="pet-badge pet-badge-free">Бесплатно</span>
          <span className="pet-badge"><MapPin size={13} />{place}</span>
          <span className={"pet-badge pet-badge-litter " + (card.decision === "suitable" ? "is-good" : "is-clarify")}>{litterLabel(card)}</span>
        </span>
        <span className="pet-card-meta">{date(card.listing.created_at ?? card.listing.published_at)}</span>
      </span>
    </button>
    <div className="pet-card-actions">
      <button type="button" className="icon-btn fav-btn pet-fav" aria-label={card.favorite ? "Убрать из избранного" : "В избранное"}
        aria-pressed={card.favorite} disabled={saving} onClick={onFavorite}>
        <Bookmark size={21} fill={card.favorite ? "currentColor" : "none"} strokeWidth={1.8} />
      </button>
      <button type="button" className="icon-btn pet-hide" aria-label="Скрыть объявление" disabled={saving} onClick={onHide}>
        <EyeOff size={21} strokeWidth={1.8} />
      </button>
    </div>
  </article>
}

function PetDetail({ card, onClose, onFavorite, onHide, onFullscreen, saving }: {
  card: PetCard
  onClose: () => void
  onFavorite: () => void
  onHide: () => void
  onFullscreen: (open: boolean) => void
  saving: boolean
}) {
  const [copied, setCopied] = useState(false)
  const [copyFailed, setCopyFailed] = useState(false)
  const profile = card.profile
  const missing = (profile.missing_info ?? []).filter(field => field in fieldLabels && field !== "species")
  const reasonLines = card.reasons.map(reason => reasonLabels[reason]).filter((value): value is string => !!value)
  const url = safeOlxLink(card.listing.url)
  const description = card.listing.description?.trim() || "Описание не указано."
  async function copyMessage() {
    try {
      await navigator.clipboard.writeText(ownerMessage(card))
      setCopied(true)
      setCopyFailed(false)
    } catch {
      setCopyFailed(true)
    }
  }
  const body = <>
    <div className="sheet-scroll detail-content pet-detail-content">
      <Gallery listing={card.listing} onFullscreen={onFullscreen} />
      <div className="detail-copy">
        <div className="detail-price pet-free-price">Бесплатно</div>
        <h2>{card.listing.title}</h2>
        <p className="subtitle">{[card.listing.city, card.listing.district, date(card.listing.created_at ?? card.listing.published_at)].filter(Boolean).join(" · ")}</p>
        <div className="pet-detail-tags">
          <span className={"pet-badge pet-badge-litter " + (card.decision === "suitable" ? "is-good" : "is-clarify")}>{litterLabel(card)}</span>
          {!!shortSummary(profile) && <span className="pet-badge">{shortSummary(profile)}</span>}
        </div>

        <section className="pet-detail-section">
          <h3>Характеристики</h3>
          <dl className="pet-facts">
            <Fact label="Вид" fact={profile.species} field="species" />
            <Fact label="Имя" fact={profile.name} field="name" />
            <Fact label="Пол" fact={profile.sex} field="sex" />
            <Fact label="Возраст" fact={profile.age} field="age" />
            <Fact label="Окрас" fact={profile.color} field="color" />
            <Fact label="Порода" fact={profile.breed} field="breed" />
            <Fact label="Несколько животных" fact={profile.multiple_pets} field="multiple_pets" />
            <Fact label="Район" fact={profile.district} field="district" />
          </dl>
        </section>

        <section className="pet-detail-section">
          <h3>Уход и здоровье</h3>
          <dl className="pet-facts">
            <Fact label="Лоток" fact={profile.litter_trained} field="litter_trained" />
            <Fact label="Когтеточка" fact={profile.scratching_post} field="scratching_post" />
            <Fact label="Стерилизация" fact={profile.neutered} field="neutered" />
            <Fact label="Прививки" fact={profile.vaccinated} field="vaccinated" />
            <Fact label="Паразиты" fact={profile.parasites_treated} field="parasites_treated" />
            <Fact label="Ветпаспорт" fact={profile.passport} field="passport" />
            <Fact label="Характер" fact={profile.temperament} field="temperament" />
            <Fact label="Здоровье" fact={profile.health} field="health" />
            <Fact label="Питание и уход" fact={profile.food_care} field="food_care" />
            <Fact label="Причина отдачи" fact={profile.reason} field="reason" />
          </dl>
        </section>

        <section className="pet-detail-section pet-transfer">
          <h3>Передача</h3>
          <dl className="pet-facts">
            <Fact label="Как передают" fact={profile.handover} field="handover" />
            <Fact label="Доставка" fact={profile.delivery} field="delivery" />
          </dl>
        </section>

        <section className="pet-detail-section pet-clarify">
          <h3>Что уточнить</h3>
          {reasonLines.length || missing.length ? <ul>
            {reasonLines.map(line => <li key={line}>{line}</li>)}
            {missing.map(field => <li key={field}>Не указано: {fieldLabels[field].toLowerCase()}</li>)}
          </ul> : <p className="pet-all-good">Все ключевые данные указаны в объявлении.</p>}
          <button type="button" className="btn btn-outline pet-copy" onClick={() => void copyMessage()}>
            {copied ? <Check size={17} /> : <Copy size={17} />}
            {copied ? "Скопировано" : "Скопировать сообщение владельцу"}
          </button>
          {copyFailed && <p role="alert">Выделите текст и скопируйте вручную.</p>}
        </section>

        <details className="detail-section pet-description" open>
          <summary>Оригинальное описание<ChevronDown size={18} /></summary>
          <div className="block-content pet-source-text">{description}</div>
        </details>

        {!!profile.quotes?.length && <details className="detail-section">
          <summary>Цитаты из объявления<ChevronDown size={18} /></summary>
          <div className="block-content">
            <ul className="pet-quotes">
              {profile.quotes.slice(0, 12).map((quote, index) => <li key={index}>
                <strong>{fieldLabels[quote.field] ?? quote.field}:</strong> {quote.quote}
              </li>)}
            </ul>
          </div>
        </details>}
      </div>
    </div>
    <div className="sheet-footer detail-actions pet-detail-actions">
      <button type="button" className="btn btn-outline" onClick={onFavorite} disabled={saving} aria-pressed={card.favorite}>
        <Bookmark size={18} fill={card.favorite ? "currentColor" : "none"} />
        {card.favorite ? "В избранном" : "В избранное"}
      </button>
      <button type="button" className="btn btn-outline" onClick={onHide} disabled={saving}>
        <EyeOff size={18} />Скрыть
      </button>
      {url ? <a className="btn btn-primary" href={url} target="_blank" rel="noopener noreferrer" onClick={event => {
        const webApp = (window as unknown as { Telegram?: { WebApp?: { initData?: string; openLink?: (link: string) => void } } }).Telegram?.WebApp
        if (webApp?.initData && webApp.openLink) {
          event.preventDefault()
          webApp.openLink(url)
        }
      }}>Открыть на OLX <ArrowUpRight size={19} /></a> : <span>Ссылка недоступна</span>}
    </div>
  </>
  return <Dialog.Root open onOpenChange={open => { if (!open) onClose() }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="sheet detail-sheet pet-detail-sheet"
        onOpenAutoFocus={event => { event.preventDefault(); (event.currentTarget as HTMLElement)?.focus() }}>
        <Dialog.Title className="sr-only">Карточка питомца</Dialog.Title>
        <Dialog.Description className="sr-only">{card.listing.title}</Dialog.Description>
        <Dialog.Close asChild><button type="button" className="icon-btn close-detail" aria-label="Закрыть карточку питомца"><X size={20} /></button></Dialog.Close>
        {body}
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}

export function PetMode({ request, token, onDetailChange }: {
  request: Request
  token: string
  onDetailChange: (open: boolean) => void
}) {
  const [filters, setFilters] = useState<PetFilters>(defaultPetFilters)
  const [result, setResult] = useState<PetSearchResponse | null>(null)
  const [tab, setTab] = useState<"suitable" | "clarify">("suitable")
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState("")
  const [selected, setSelected] = useState<PetCard | null>(null)
  const [detailFullscreen, setDetailFullscreen] = useState(false)
  const [saving, setSaving] = useState<ReadonlySet<number>>(new Set())

  useEffect(() => {
    onDetailChange(!!selected || detailFullscreen)
  }, [selected, detailFullscreen, onDetailChange])
  useEffect(() => () => onDetailChange(false), [onDetailChange])

  function updateFilter<K extends keyof PetFilters>(key: K, value: PetFilters[K]) {
    setFilters(old => ({ ...old, [key]: value }))
  }
  function patchCard(id: number, patch: Partial<PetCard>) {
    setResult(old => old ? { ...old, cards: old.cards.map(card => card.id === id ? { ...card, ...patch } : card) } : old)
    setSelected(old => old?.id === id ? { ...old, ...patch } : old)
  }
  async function runSearch() {
    if (loading) return
    setLoading(true)
    setError("")
    setSelected(null)
    try {
      const payload: PetFilters = {
        ...filters,
        city: filters.city.trim() || "Алматы",
        species: "cat",
        price: "free",
        notifications: false,
        sex: filters.sex || null,
        age_group: filters.age_group || null,
        breed: filters.breed?.trim() || null,
      }
      const response = await request<PetSearchResponse>("/api/pets/search", token, {
        method: "POST", body: JSON.stringify(payload),
      })
      setResult(response)
      const hasSuitable = response.cards.some(card => card.decision === "suitable")
      setTab(hasSuitable ? "suitable" : "clarify")
    } catch (err) {
      setError(err instanceof Error ? err.message : "Не удалось выполнить поиск питомцев.")
    } finally {
      setLoading(false)
    }
  }
  async function toggleFavorite(card: PetCard) {
    if (!token || saving.has(card.id)) return
    setSaving(old => new Set(old).add(card.id))
    try {
      const next = !card.favorite
      const response = await request<{ favorite: boolean }>("/api/pets/" + card.id + "/favorite", token, {
        method: "POST", body: JSON.stringify({ favorite: next }),
      })
      patchCard(card.id, { favorite: response.favorite })
    } catch (err) {
      setError(err instanceof Error ? err.message : "Не удалось обновить избранное.")
    } finally {
      setSaving(old => { const next = new Set(old); next.delete(card.id); return next })
    }
  }
  async function hideCard(card: PetCard) {
    if (!token || saving.has(card.id)) return
    setSaving(old => new Set(old).add(card.id))
    try {
      await request<{ hidden: boolean }>("/api/pets/" + card.id + "/hide", token, {
        method: "POST", body: JSON.stringify({ hidden: true }),
      })
      setResult(old => old ? { ...old, cards: old.cards.filter(entry => entry.id !== card.id) } : old)
      if (selected?.id === card.id) setSelected(null)
    } catch (err) {
      setError(err instanceof Error ? err.message : "Не удалось скрыть объявление.")
    } finally {
      setSaving(old => { const next = new Set(old); next.delete(card.id); return next })
    }
  }

  const suitable = result?.cards.filter(card => card.decision === "suitable") ?? []
  const clarify = result?.cards.filter(card => card.decision === "clarify") ?? []
  const visible = tab === "suitable" ? suitable : clarify

  return <div className="pet-mode">
    <section className="pet-filters" aria-label="Параметры поиска питомцев">
      <div className="pet-filter-heading">
        <PawPrint size={22} aria-hidden="true" />
        <div>
          <h2>Бесплатные кошки в Алматы</h2>
          <p>Проверяем отдачу, приученность к лотку и условия передачи</p>
        </div>
      </div>
      <div className="pet-filter-grid">
        <label className="field pet-field-city">
          <span>Город</span>
          <input value={filters.city} onChange={event => updateFilter("city", event.target.value)} />
        </label>
        <label className="field">
          <span>Пол</span>
          <select value={filters.sex ?? ""} onChange={event => updateFilter("sex", event.target.value || null)}>
            <option value="">Любой</option>
            <option value="female">Девочка</option>
            <option value="male">Мальчик</option>
          </select>
        </label>
        <label className="field">
          <span>Возраст</span>
          <select value={filters.age_group ?? ""} onChange={event => updateFilter("age_group", event.target.value || null)}>
            <option value="">Любой</option>
            <option value="kitten">Котёнок до года</option>
            <option value="adult">Взрослая</option>
            <option value="senior">Пожилая</option>
          </select>
        </label>
        <label className="field">
          <span>Порода</span>
          <input value={filters.breed ?? ""} placeholder="Любая" onChange={event => updateFilter("breed", event.target.value || null)} />
        </label>
        <label className="field">
          <span>Свежесть</span>
          <select value={filters.max_age_days} onChange={event => updateFilter("max_age_days", Number(event.target.value))}>
            <option value={7}>За 7 дней</option>
            <option value={14}>За 14 дней</option>
            <option value={30}>За 30 дней</option>
          </select>
        </label>
      </div>
      <div className="pet-checks">
        <label className="check"><input type="checkbox" checked={filters.include_suburbs} onChange={event => updateFilter("include_suburbs", event.target.checked)} /><span>Показывать пригороды</span></label>
        <label className="check"><input type="checkbox" checked={filters.require_litter_trained} onChange={event => updateFilter("require_litter_trained", event.target.checked)} /><span>Лоток обязателен</span></label>
        <label className="check"><input type="checkbox" checked={filters.require_neutered} onChange={event => updateFilter("require_neutered", event.target.checked)} /><span>Стерилизация (не обязательно)</span></label>
        <label className="check"><input type="checkbox" checked={filters.require_vaccinated} onChange={event => updateFilter("require_vaccinated", event.target.checked)} /><span>Прививки (не обязательно)</span></label>
      </div>
      <div className="pet-filter-actions">
        <span className="pet-default-note">Только бесплатно · Алматы · без Telegram-уведомлений</span>
        <button type="button" className="btn btn-primary pet-search-btn" onClick={() => void runSearch()} disabled={loading}>
          <Search size={18} />{loading ? "Ищем объявления..." : "Найти кошек"}
        </button>
      </div>
    </section>

    {error && <p className="notice notice-error" role="alert">{error}</p>}

    {result && <div className="pet-results">
      <p className="pet-counts" role="status">
        Найдено {result.counts.found} · подходят {suitable.length} · уточнить {clarify.length} · исключено {result.counts.excluded}
        {result.counts.duplicates > 0 ? " · дублей " + result.counts.duplicates : ""}
      </p>
      <div className="tabs pet-tabs" role="tablist" aria-label="Результаты поиска питомцев">
        <button type="button" role="tab" aria-pressed={tab === "suitable"} aria-selected={tab === "suitable"} onClick={() => setTab("suitable")}>
          Подходят<small>{suitable.length}</small>
        </button>
        <button type="button" role="tab" aria-pressed={tab === "clarify"} aria-selected={tab === "clarify"} onClick={() => setTab("clarify")}>
          Уточнить<small>{clarify.length}</small>
        </button>
      </div>
      {visible.length ? <div className="pet-feed">
        {visible.map(card => <PetCardView key={card.id} card={card} saving={saving.has(card.id)}
          onOpen={() => setSelected(card)}
          onFavorite={() => void toggleFavorite(card)}
          onHide={() => void hideCard(card)} />)}
      </div> : <div className="empty pet-empty">
        <PawPrint size={34} />
        <h2>{tab === "suitable" ? "Пока нет подтверждённых кошек" : "Нет карточек для уточнения"}</h2>
        <p>{tab === "suitable" ? "Проверьте вкладку «Уточнить» или измените параметры поиска." : "Попробуйте изменить фильтры или повторить поиск позже."}</p>
      </div>}
    </div>}

    {!result && !loading && !error && <div className="empty pet-empty pet-start">
      <PawPrint size={34} />
      <h2>Найдём бесплатных кошек</h2>
      <p>По умолчанию ищем в Алматы без пригородов, за последние 7 дней. Вкладка «Подходят» покажет подтверждённую приученность к лотку, «Уточнить» - объявления, где лоток не указан или описан неоднозначно.</p>
    </div>}

    {loading && !result && <div className="empty pet-loading" role="status"><PawPrint size={34} /><h2>Ищем кошек на OLX</h2><p>Проверяем категории «Кошки» и «Животные даром».</p></div>}

    {selected && <PetDetail key={selected.id + "-" + selected.favorite} card={selected} saving={saving.has(selected.id)}
      onClose={() => setSelected(null)}
      onFullscreen={setDetailFullscreen}
      onFavorite={() => void toggleFavorite(selected)}
      onHide={() => void hideCard(selected)} />}
  </div>
}
