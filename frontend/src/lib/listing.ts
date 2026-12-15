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
  return !!item.market && ["high", "medium"].includes(item.market.comparability) && item.listing.price_kzt !== null && item.listing.price_kzt < item.market.median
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

export function assessmentStatus(item: Listing) {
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

export function date(value: string | null) {
  if (!value) return "Дата не указана"
  const parsed = new Date(value)
  if (parsed.toDateString() === new Date().toDateString()) return parsed.toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" })
  return Number.isNaN(parsed.valueOf()) ? "Дата не указана" : new Intl.DateTimeFormat("ru-RU", { day: "numeric", month: "short" }).format(parsed)
}

export function safeOlxLink(value: string): string | null {
  try {
    const url = new URL(value)
    return url.protocol === "https:" && ["olx.kz", "www.olx.kz"].includes(url.hostname) && !url.username && !url.password && !url.port ? url.href : null
  } catch {
    return null
  }
}

export function safeImageUrl(value?: string | null): string | null {
  if (!value) return null
  try {
    const url = new URL(value)
    const host = url.hostname
    return url.protocol === "https:" && (host === "olxcdn.com" || host.endsWith(".olxcdn.com")) && !url.username && !url.password && (!url.port || url.port === "443") ? url.href : null
  } catch {
    return null
  }
}

