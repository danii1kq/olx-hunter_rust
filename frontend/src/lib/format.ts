function fmtPrice(value: number): string {
  return new Intl.NumberFormat("ru-RU").format(value)
}

export function priceRange(min: number | null, max: number | null) {
  if (min && max) return fmtPrice(min) + "–" + fmtPrice(max) + " ₸"
  if (min) return "от " + fmtPrice(min) + " ₸"
  if (max) return "до " + fmtPrice(max) + " ₸"
  return "Любой бюджет"
}

export function phaseLabel(phase: string) {
  return ({ queued: "В очереди", starting: "Запускаем поиск…", searching: "Собираем объявления…", analyzing: "Оцениваем объявления…", watching: "Следим", stopped: "Остановлено", error: "Ошибка", cancelled: "Отменено", completed: "Готово", partial: "Готово частично", failed: "Ошибка", interrupted: "Прервано", running: "Идёт поиск", idle: "Готов к поиску", retrying: "Повтор после ошибки БД", rate_limited: "Пауза из-за лимита модели", access_revoked: "Доступ отозван" } as Record<string, string>)[phase] ?? "Готов к поиску"
}

const skipReasonLabels: Record<string, string> = {
  price_above_limit: "дороже бюджета",
  price_below_limit: "дешевле нижней границы",
  wrong_city: "другой город",
  outside_age_window: "вне периода",
  missing_required_keyword: "нет обязательного слова",
  excluded_keyword: "исключающее слово",
  wrong_condition: "другое состояние",
  accessory_or_parts: "аксессуары/запчасти",
  bait_or_broken: "брак/приманка",
  unknown_price: "цена неизвестна",
}

export function skipSummary(reasons?: Record<string, number>) {
  if (!reasons) return ""
  const entries = Object.entries(reasons).filter(([, count]) => count > 0).sort((a, b) => b[1] - a[1])
  if (!entries.length) return ""
  const total = entries.reduce((sum, [, count]) => sum + count, 0)
  return ` · отсеяно ${total}: ` + entries.slice(0, 3).map(([reason, count]) => `${skipReasonLabels[reason] ?? "другое"} ${count}`).join(", ")
}

export function clock(value?: string | null) {
  return value ? new Date(value).toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" }) : ""
}
