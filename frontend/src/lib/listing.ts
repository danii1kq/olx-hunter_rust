import type { Listing } from "../types"

export function price(value: number | null) {
  return value === null ? "Цена не указана" : `${new Intl.NumberFormat("ru-RU").format(value)} ₸`
}

export function marketScopeLabel(scope: string) {
  switch (scope) {
    case "model_memory_city": return "той же модели и памяти в вашем городе"
    case "model_city": return "той же модели в вашем городе"
    case "model_memory_country": return "той же модели и памяти по Казахстану"
    case "model_country": return "той же модели по Казахстану"
    default: return "по точным аналогам"
  }
}

export function isBelowMarket(item: Listing) {
  const stats = item.market?.status === "ok" ? item.market.stats : null
  return !!stats && ["high", "medium"].includes(stats.comparability) && item.listing.price_kzt !== null && item.listing.price_kzt < stats.median
}

export function excludedReasonLabel(reason: string) {
  const labels: Record<string, string> = {
    too_old: "старше 30 дней",
    storage_mismatch: "другая память",
    unknown_storage: "не указана память",
    ambiguous_storage: "несколько объёмов памяти",
    storage_conflict: "противоречие в памяти",
    variant_mismatch: "другая модификация",
    condition_mismatch: "другое состояние",
    ram_mismatch: "другая оперативная память",
    cpu_mismatch: "другой процессор",
    multiple_models: "несколько моделей в объявлении",
    accessory_or_parts: "аксессуар или запчасть",
    damaged_or_bait: "неисправный товар или приманка",
    installment_or_service: "рассрочка, обмен или услуга",
    replica: "копия или реплика",
    duplicate: "дубль публикации",
    seller_limit: "лимит объявлений одного продавца",
    outlier: "выброс по цене",
    invalid_price: "некорректная цена",
    unknown_seller: "неизвестный продавец",
    unknown_date: "неизвестная дата публикации",
    format_mismatch: "другой форм-фактор",
    multiple_items: "несколько устройств в объявлении",
    legacy_ineligible: "исключено старым фильтром",
    gpu_mismatch: "другая видеокарта",
    unknown_condition: "не указано состояние",
    type_mismatch: "другой тип товара",
    model_mismatch: "другая модель",
    display_mismatch: "другая диагональ",
    resolution_mismatch: "другое разрешение",
    refresh_mismatch: "другая частота экрана",
    panel_mismatch: "другая матрица",
    media_mismatch: "другой носитель / издание",
    revision_mismatch: "другая ревизия",
    edition_mismatch: "другое издание",
    platform_mismatch: "другая платформа",
    btu_mismatch: "другая мощность BTU",
    area_mismatch: "другая площадь",
    inverter_mismatch: "другой тип компрессора",
    power_mismatch: "другая мощность",
    load_mismatch: "другая загрузка",
    volume_mismatch: "другой объём",
    mount_mismatch: "другой байонет",
    focal_mismatch: "другое фокусное расстояние",
    aperture_mismatch: "другая светосила",
    socket_mismatch: "другой сокет",
    memory_type_mismatch: "другой тип памяти",
    capacity_mismatch: "другой объём",
    ram_spec_mismatch: "другие характеристики ОЗУ",
    form_factor_mismatch: "другой форм-фактор",
    storage_type_mismatch: "другой тип накопителя",
    interface_mismatch: "другой интерфейс",
    connectivity_mismatch: "другое подключение",
    bundle_mismatch: "другая комплектация",
    compatibility_mismatch: "другая совместимость",
    missing_specs: "не хватает характеристик",
    missing_model: "модель не подтверждена",
    non_comparable: "индивидуальное предложение без рынка",
  }
  return labels[reason] ?? reason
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
    multiple_items: "Несколько устройств в объявлении",
    installment_or_service: "Рассрочка, обмен или услуга",
    retrying: "Повтор после ошибки БД",
    rate_limited: "Пауза из-за лимита модели",
    access_revoked: "Доступ отозван",
    stopped: "Остановлено",
    non_comparable: "Индивидуальное предложение",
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

