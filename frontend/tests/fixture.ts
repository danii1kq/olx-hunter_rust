import type { Page } from "@playwright/test"
import { defaultConfig, defaultPetFilters, type Config, type Listing, type PetCard, type PetFact, type PetProfile, type PetSearchResponse, type Run } from "../src/types"

const confirmed = (value?: string, quote?: string): PetFact => ({
  state: "confirmed", ...(value ? { value } : {}), ...(quote ? { quote } : {}),
})
const denied = (value?: string): PetFact => ({ state: "denied", ...(value ? { value } : {}) })
const unknown = (): PetFact => ({ state: "unknown" })

function petProfile(overrides: Partial<PetProfile> = {}): PetProfile {
  return {
    species: confirmed("cat", "Кошка"), name: confirmed("Мурка"), sex: confirmed("female"),
    age: confirmed("2 года"), age_months: 24, color: confirmed("рыжая"), breed: confirmed("домашняя"),
    litter_trained: confirmed("к лотку приучена"), scratching_post: unknown(), neutered: confirmed("стерилизована"),
    vaccinated: unknown(), parasites_treated: unknown(), passport: unknown(), temperament: confirmed("ласковая"),
    health: unknown(), food_care: unknown(), reason: unknown(), multiple_pets: denied("один питомец"),
    district: confirmed("Бостандыкский район"), handover: confirmed("самовывоз"), delivery: denied("без доставки"),
    quotes: [{ field: "litter_trained", quote: "к лотку приучена" }],
    missing_info: ["scratching_post", "vaccinated", "parasites_treated", "passport", "health", "food_care", "reason"],
    ...overrides,
  }
}

function petCards(): PetCard[] {
  const base = {
    first_seen_at: "2026-12-17T08:00:00Z", last_seen_at: "2026-12-17T08:00:00Z",
    expires_at: "2027-01-16T08:00:00Z", hidden: false, reasons: [] as string[],
  }
  const profileSuitable = petProfile()
  const profileClarify = petProfile({
    litter_trained: unknown(), scratching_post: confirmed("когтеточка"),
    missing_info: ["litter_trained", "vaccinated", "passport", "health"],
  })
  return [
    {
      ...base, id: 101, olx_id: "pet101", decision: "suitable", tab: "suitable", favorite: false,
      reasons: [],
      profile: profileSuitable,
      listing: {
        url: "https://www.olx.kz/d/obyavlenie/pet-101-IDpet101.html", title: "Мурка ищет добрые руки",
        price_kzt: 0, price_type: "free", city: "Алматы", district: "Бостандыкский район",
        published_at: "2026-12-15T08:00:00Z", created_at: "2026-12-15T08:00:00Z", bumped_at: "2026-12-16T08:00:00Z",
        description: "Отдадим в добрые руки кошечку. К лотку приучена, стерилизована. Очень ласковая и игривая.",
        image_url: "https://test.olxcdn.com/cat1", photos: ["https://test.olxcdn.com/cat1", "https://test.olxcdn.com/cat2"],
        attributes: { cat_breed: "Домашняя" }, category_id: 65,
      },
    },
    {
      ...base, id: 102, olx_id: "pet102", decision: "suitable", tab: "suitable", favorite: true,
      profile: petProfile({ name: confirmed("Барсик"), sex: confirmed("male"), age: confirmed("1 год"), age_months: 12, color: confirmed("серый"), neutered: confirmed("кастрирован") }),
      listing: {
        url: "https://www.olx.kz/d/obyavlenie/pet-102-IDpet102.html", title: "Барсик в хорошие руки",
        price_kzt: 0, price_type: "free", city: "Алматы", district: "Алмалинский район",
        published_at: "2026-12-14T08:00:00Z", created_at: "2026-12-14T08:00:00Z", bumped_at: "2026-12-15T08:00:00Z",
        description: "Отдам котика в хорошие руки. Знает лоток, кастрирован.",
        image_url: "https://test.olxcdn.com/cat3", photos: ["https://test.olxcdn.com/cat3"],
        attributes: {}, category_id: 65,
      },
    },
    {
      ...base, id: 103, olx_id: "pet103", decision: "clarify", tab: "clarify", favorite: false,
      reasons: ["litter_unknown"],
      profile: profileClarify,
      listing: {
        url: "https://www.olx.kz/d/obyavlenie/pet-103-IDpet103.html", title: "Кошечка в добрые руки",
        price_kzt: 0, price_type: "free", city: "Алматы", district: null,
        published_at: "2026-12-16T08:00:00Z", created_at: "2026-12-16T08:00:00Z", bumped_at: "2026-12-16T08:00:00Z",
        description: "Очень ласковая кошечка ищет дом. Характер спокойный.",
        image_url: "https://test.olxcdn.com/cat4", photos: ["https://test.olxcdn.com/cat4"],
        attributes: {}, category_id: 65,
      },
    },
  ]
}

type Options = {
  theme?: "light" | "dark"
  active?: boolean
  setup?: boolean
  saved?: string
  stopFails?: boolean
  listFails?: boolean
  pricesFail?: boolean
  admin?: boolean
  local?: boolean
  watchFailed?: boolean
}

export async function openHunter(page: Page, options: Options = {}) {
  const errors: string[] = []
  page.on("pageerror", error => errors.push(error.message))
  const config: Config = { ...defaultConfig, city: "Алматы", query: "ThinkPad T14" }
  const state = {
    active: options.active ?? true,
    profile: config,
    saved: { ...config, query: options.saved ?? config.query },
    pendingStop: 0,
    commands: [] as string[],
    requests: [] as URL[],
    items: [] as Listing[],
    petCards: petCards(),
    petSearchId: 501,
    petSearchFilters: defaultPetFilters,
    errors,
  }
  const photo = "https://test.olxcdn.com/photo"
  for (let id = 1; id <= 55; id++) state.items.push({
    id, run_id: 41, included: true, favorite: id === 2, reason: null,
    analysis_stale: id === 3,
    listing: { title: "ThinkPad T14 Gen " + id + ", 16 ГБ, SSD 512 ГБ, хорошее состояние", price_kzt: 139000 + id * 1000,
      city: "Алматы", url: "https://www.olx.kz/d/obyavlenie/thinkpad-ID" + id + ".html",
      published_at: "2026-12-01T08:00:00Z", image_url: photo, photos: [photo, photo + "2"] },
    analysis: { verdict: "inspect", score: 9, requirements_score: 9, condition_score: 8, trust_score: 8, price_score: 7, risk_score: 8,
      summary: "Подходит по характеристикам.", pros: ["Хорошая цена"],
      risks: ["Неизвестен износ батареи"], questions_to_seller: ["Сколько держит батарея?"] },
    market: id === 2 ? {
      version: 6, status: "unreliable", stats: null, found: 8, required: 8,
      model_key: "laptop:lenovo:thinkpad:t14", model_label: "Lenovo ThinkPad T14 · 16/512 ГБ",
      city: "Алматы", updated_at: "2026-12-01T08:00:00Z", source: "observations",
      samples: [], excluded_count: 2, excluded_reasons: { outlier: 2 },
      city_bucket: { scope: "model_memory_city", label: "Алматы", status: "insufficient", found: 1, required: 8, stats: null, message: null },
      country_bucket: { scope: "model_memory_country", label: "Казахстан", status: "unreliable", found: 8, required: 8, stats: null, message: "Выборка распадается на разные ценовые группы." },
      message: "Надёжная медиана пока недоступна. Выборка распадается на разные ценовые группы.",
    } : {
      version: 6, status: "ok",
      product_type: "laptop",
      identity: { product_type: "laptop", brand: "lenovo", series: "thinkpad", generation: "t14", model: "thinkpad_t14", variant: "base", condition: "used", identity_confidence: 95, display_name: "Lenovo ThinkPad T14", missing_specs: [], conflicts: [], specs: { storage_gb: 512, ram_gb: 16 } },
      stats: { median: 168000, count: 12, low: 147000, high: 183000, scope: "model_memory_city", comparability: "high" },
      found: 12, required: 8, model_key: "laptop:lenovo:thinkpad:t14", model_label: "Lenovo ThinkPad T14 · 16/512 ГБ",
      city: "Алматы", updated_at: "2026-12-01T08:00:00Z", source: "observations",
      city_bucket: { scope: "model_memory_city", label: "Алматы", status: "ok", found: 12, required: 8, stats: { median: 168000, count: 12, low: 147000, high: 183000, scope: "model_memory_city", comparability: "high" } },
      country_bucket: { scope: "model_memory_country", label: "Казахстан", status: "ok", found: 15, required: 8, stats: { median: 169000, count: 15, low: 149000, high: 184000, scope: "model_memory_country", comparability: "high" } },
      samples: [
        { url: "https://www.olx.kz/d/obyavlenie/analog-ID901.html", title: "Lenovo ThinkPad T14 Gen 2 16/512", price_kzt: 165000, city: "Алматы", published_at: "2026-11-30T08:00:00Z" },
        { url: "https://www.olx.kz/d/obyavlenie/analog-ID902.html", title: "Lenovo ThinkPad T14 Gen 2 16/512 SSD", price_kzt: 171000, city: "Алматы", published_at: "2026-11-29T08:00:00Z" },
      ],
      excluded_count: 2, excluded_reasons: { seller_limit: 1, outlier: 1 },
      target_price_kzt: 139000 + id * 1000, delta_kzt: (139000 + id * 1000) - 168000,
      delta_percent: Math.round(((139000 + id * 1000) - 168000) / 168000 * 1000) / 10,
      similar_products: [{
        url: "https://www.olx.kz/d/obyavlenie/similar-ID903.html",
        title: "Lenovo ThinkPad T14 256GB 8GB",
        price_kzt: 185000, city: "Алматы", published_at: "2026-11-28T08:00:00Z",
        product_type: "laptop", model_label: "Lenovo ThinkPad T14 · 8/256 ГБ",
        differences: ["накопитель: 512 ГБ", "ОЗУ: 8 ГБ"],
      }],
      component_estimate: {
        total_known_kzt: 205000,
        priced: [
          { component: "cpu", label: "Процессор", median_kzt: 45000, samples: 3 },
          { component: "gpu", label: "Видеокарта", median_kzt: 110000, samples: 3 },
          { component: "ram", label: "Оперативная память", median_kzt: 20000, samples: 3 },
          { component: "storage", label: "Накопитель", median_kzt: 30000, samples: 3 },
        ],
        unpriced: [],
        note: "Справочная сумма известных рыночных ориентиров компонентов. Это не медиана готового компьютера.",
      },
    },
    price_drop_percent: id % 2 === 1 ? 8 : null,
  })

  await page.addInitScript(({ theme, local }) => {
    if (local) return
    let back: (() => void) | undefined
    let visible = false
    window.addEventListener("test-back", () => { if (visible) back?.() })
    Object.assign(window, { Telegram: { WebApp: {
      initData: "test", colorScheme: theme, safeAreaInset: { top: 18, bottom: 17 },
      BackButton: {
        onClick: (cb: () => void) => { back = cb }, offClick: () => { back = undefined },
        show: () => { visible = true }, hide: () => { visible = false },
      },
      openLink: (url: string) => document.body.dataset.link = url,
    } } })
  }, { theme: options.theme ?? "light", local: !!options.local })
  await page.route("https://telegram.org/**", route => route.fulfill({ contentType: "application/javascript", body: "" }))
  await page.route("https://test.olxcdn.com/**", route => route.fulfill({
    contentType: "image/svg+xml", body: '<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120"><rect width="200" height="120" fill="#64748b"/></svg>',
  }))
  let pricesFail = !!options.pricesFail
  let listFails = !!options.listFails
  await page.route("**/api/**", async route => {
    const req = route.request()
    const url = new URL(req.url())
    const q = url.searchParams
    const path = url.pathname.slice(5)
    const method = req.method()
    state.requests.push(url)
    if (method !== "GET" && path !== "telegram/auth") state.commands.push(path)
    const respond = (json: unknown, status = 200) => route.fulfill({ json, status })
    const run: Run = {
      id: 41, profile: state.profile, status: state.active ? "watching" : "completed",
      started_at: "2026-12-01T08:00:00Z", saved: state.items.length, included: state.items.length,
      analyzed: state.items.length, pending: 0, needs_retry: 0, collection_finished: true,
      collection_error: null, analysis_error: null, analysis_retry_at: null,
    }
    if (path === "telegram/auth") return respond({ token: "test", access: true, user_id: 7, is_admin: !!options.admin })
    if (path === "bootstrap") return respond({ mode: options.local ? "local" : "telegram", token: "test",
      config: options.setup === false ? null : state.saved, setup_completed: options.setup !== false, has_key: true })
    if (path === "pets/library") return respond({ latest: null, marked: state.petCards.filter(c => c.favorite || c.hidden) })
    if (path === "pets/search" && method === "POST") {
      state.petSearchFilters = { ...defaultPetFilters, ...req.postDataJSON() }
      const visible = state.petCards.filter(card => !card.hidden)
      const suitable = visible.filter(card => card.decision === "suitable").length
      const clarify = visible.filter(card => card.decision === "clarify").length
      const response: PetSearchResponse = {
        id: state.petSearchId, status: "completed", created_at: "2026-12-17T08:00:00Z",
        expires_at: "2027-01-16T08:00:00Z", filters: state.petSearchFilters,
        counts: { found: visible.length, fetched: visible.length + 1, duplicates: 1, suitable, clarify, excluded: 1, too_old: 0, reasons: { paid: 1 } },
        stats: { counts: {}, sources: [] }, cards: visible.map(card => ({ ...card })),
      }
      return respond(response)
    }
    if (path === "pets/search/501" && method === "GET") {
      const visible = state.petCards.filter(card => !card.hidden)
      const response: PetSearchResponse = {
        id: 501, status: "completed", created_at: "2026-12-17T08:00:00Z",
        expires_at: "2027-01-16T08:00:00Z", filters: state.petSearchFilters,
        counts: {
          found: visible.length, fetched: visible.length + 1, duplicates: 1,
          suitable: visible.filter(card => card.decision === "suitable").length,
          clarify: visible.filter(card => card.decision === "clarify").length,
          excluded: 1, too_old: 0, reasons: { paid: 1 },
        },
        stats: { counts: {}, sources: [] }, cards: visible.map(card => ({ ...card })),
      }
      return respond(response)
    }
    if (path.startsWith("pets/") && path.endsWith("/favorite") && method === "POST") {
      const id = Number(path.split("/")[1])
      const card = state.petCards.find(entry => entry.id === id)!
      const body = req.postDataJSON() as { favorite?: boolean }
      card.favorite = body.favorite ?? !card.favorite
      return respond({ id, favorite: card.favorite })
    }
    if (path.startsWith("pets/") && path.endsWith("/hide") && method === "POST") {
      const id = Number(path.split("/")[1])
      const card = state.petCards.find(entry => entry.id === id)!
      const body = req.postDataJSON() as { hidden?: boolean }
      card.hidden = body.hidden ?? true
      return respond({ id, hidden: card.hidden })
    }
    if (path.startsWith("pets/") && method === "GET") {
      const id = Number(path.split("/")[1])
      return respond({ ...state.petCards.find(entry => entry.id === id)! })
    }
    if (path === "scans/current") {
      if (state.pendingStop && --state.pendingStop === 0) state.active = false
      return respond({ run, phase: state.active ? "watching" : "completed", run_id: run.id, watch: state.active, error: null })
    }
    if (path === "watch" && method === "GET") {
      const market_worker = options.watchFailed ? {
        state: "retrying", pending: 2, running: null, processed: 5, coalesced: 3, dropped: 0, retries: 1,
        last_error: "Не удалось обновить рыночные данные", last_started_at: "2026-12-01T09:00:00Z",
        last_finished_at: "2026-12-01T09:00:01Z", next_retry_at: "2026-12-01T09:05:00Z", capacity: 64,
      } : {
        state: "idle", pending: 0, running: null, processed: 0, coalesced: 0, dropped: 0, retries: 0,
        last_error: null, last_started_at: null, last_finished_at: null, next_retry_at: null, capacity: 64,
      }
      return respond(options.watchFailed ? {
        active: false, running: false, profile: state.profile, run_id: run.id, interval_seconds: 120,
        next_cycle_at: null, last_success_at: "2026-12-01T08:00:00Z", last_status: "error",
        last_error: "database is locked", market_worker,
      } : {
        active: state.active, running: state.active, profile: state.profile, run_id: run.id, interval_seconds: 120,
        next_cycle_at: "2026-12-01T08:02:00Z", last_success_at: "2026-12-01T08:00:00Z", last_status: "completed", market_worker,
      })
    }
    if (path === "watch/stop") {
      if (options.stopFails) return respond({ detail: "Остановка не подтверждена" }, 503)
      state.pendingStop = 2
      return respond({ stopping: true })
    }
    if (path === "watch" || path === "scans") {
      if (state.active) return respond({ detail: "Поиск ещё активен" }, 409)
      state.profile = state.saved
      state.active = path === "watch"
      return respond({ started: true }, 202)
    }
    if (path === "settings") {
      state.saved = req.postDataJSON().config
      return respond({ has_key: true })
    }
    if (path === "profiles") return respond({ profiles: [{ id: 1, name: "Телефон", profile: { ...config, query: "iPhone 15" } }] })
    if (path === "runs") return respond([run])
    if (path === "listings") {
      if (listFails) { listFails = false; return respond({}, 503) }
      const offset = Number(q.get("offset") ?? 0)
      const limit = Number(q.get("limit") ?? 200)
      const discountMin = q.has("discount_min") ? Number(q.get("discount_min")) : null
      const filtered = state.items.filter(item =>
        (!q.has("favorites") || item.favorite) && (!q.has("price_drop") || item.price_drop_percent) &&
        (!q.has("q") || item.listing.title.includes(q.get("q")!)) &&
        (!q.has("verdict") || item.analysis?.verdict === q.get("verdict")) &&
        (!q.has("has_median") || item.market?.status === "ok") &&
        (discountMin == null || (item.market?.status === "ok" && item.market.stats != null && item.listing.price_kzt != null &&
          (item.market.stats.median - item.listing.price_kzt) / item.market.stats.median * 100 >= discountMin))
      )
      if (q.get("sort") === "discount") {
        filtered.sort((a, b) => {
          const score = (item: Listing) => item.market?.status === "ok" && item.market.stats && item.listing.price_kzt != null
            ? (item.market.stats.median - item.listing.price_kzt) / item.market.stats.median : -1
          return score(b) - score(a)
        })
      }
      return respond(filtered.slice(offset, offset + limit))
    }
    if (path.endsWith("/market/refresh")) {
      const id = Number(path.split("/")[1])
      const runId = Number(q.get("run_id") ?? 41)
      const item = state.items.find(entry => entry.id === id && entry.run_id === runId)!
      item.market = {
        version: 6, status: "ok",
        product_type: "laptop",
        identity: { product_type: "laptop", brand: "lenovo", series: "thinkpad", generation: "t14", variant: "base", condition: "used", identity_confidence: 95, display_name: "Lenovo ThinkPad T14", missing_specs: [], conflicts: [], specs: { storage_gb: 512, ram_gb: 16 } },
        stats: { median: 165000, count: 15, low: 150000, high: 180000, scope: "model_memory_city", comparability: "high" },
        found: 15, required: 8, model_key: "laptop:lenovo:thinkpad:t14", model_label: "Lenovo ThinkPad T14 · 16/512 ГБ",
        city: "Алматы", updated_at: "2026-12-01T09:00:00Z", source: "olx",
        city_bucket: { scope: "model_memory_city", label: "Алматы", status: "ok", found: 15, required: 8, stats: { median: 165000, count: 15, low: 150000, high: 180000, scope: "model_memory_city", comparability: "high" } },
        country_bucket: { scope: "model_memory_country", label: "Казахстан", status: "ok", found: 15, required: 8, stats: { median: 165000, count: 15, low: 150000, high: 180000, scope: "model_memory_country", comparability: "high" } },
        samples: item.market?.samples ?? [], excluded_count: 1, excluded_reasons: { outlier: 1 },
        target_price_kzt: item.listing.price_kzt, delta_kzt: (item.listing.price_kzt ?? 0) - 165000,
        delta_percent: Math.round(((item.listing.price_kzt ?? 0) - 165000) / 165000 * 1000) / 10,
      }
      return respond({ ...item })
    }
    if (path.endsWith("/reanalyze")) {
      const id = Number(path.split("/")[1])
      const runId = Number(q.get("run_id") ?? 41)
      const item = state.items.find(entry => entry.id === id && entry.run_id === runId)!
      item.analysis_stale = false
      item.analysis = { ...item.analysis!, score: 8, price_score: 8, summary: "Обновлённая оценка." }
      return respond({ ...item })
    }
    if (path.endsWith("/favorite")) {
      const id = Number(path.split("/")[1])
      const favorite = req.postDataJSON().favorite
      state.items.find(item => item.id === id)!.favorite = favorite
      return respond({ ids: [id], favorite })
    }
    if (path.endsWith("/prices")) {
      if (pricesFail) { pricesFail = false; return respond({}, 500) }
      return respond([{ price_kzt: 152000, recorded_at: "2026-11-01T08:00:00Z" }, { price_kzt: 140000, recorded_at: "2026-11-02T08:00:00Z" }])
    }
    if (path === "stats") return respond({ saved: 55, runs: 1, included: 55, attempts_today: 11, saved_profiles: 1 })
    if (path === "categories") return respond({ categories: [] })
    if (path === "access/users") return respond({ users: [] })
    if (path === "admin/stats") return respond({ outbox: {}, active_watches: [], attempts_today: 0, pending_queue: 0, stale_cards: 1,
      watches_health: { ok: true, active_count: 1, problem_run_id: null, problem_status: null, problem_error: null,
        rows: [{ owner_user_id: 7, run_id: 41, interval_seconds: 120, active: true, last_cycle_at: "2026-12-01T08:00:00Z", last_success_at: "2026-12-01T08:00:00Z", next_cycle_at: "2026-12-01T08:02:00Z", last_status: "completed", last_error: null }] },
      delivery: { worker_alive: true, heartbeat_age_seconds: 3, outbox: {}, webhook_outbox: {} },
      market_worker: { state: "idle", pending: 0, running: null, processed: 4, coalesced: 2, dropped: 0, retries: 0, last_error: null, last_started_at: "2026-12-01T08:00:00Z", last_finished_at: "2026-12-01T08:00:01Z", next_retry_at: null, capacity: 64 },
      sqlite: { errors: 0, retries: 0, max_ms: 12, last_error: null },
      recognition: { total_cards: 4, recognized_cards: 3, recognized_share_percent: 75, categories: { smartphone: { total: 3, recognized: 2, recognized_share_percent: 66.7, with_median: 2, median_share_percent: 66.7 }, laptop: { total: 1, recognized: 1, recognized_share_percent: 100, with_median: 1, median_share_percent: 100 } } },
      market: { total_cards: 4, with_median: 3, median_share_percent: 75, statuses: { ok: 3, unreliable: 1 }, excluded_reasons: { outlier: 2 },
        observations_fresh: 18, observations_total: 20, observations_by_source: { search: 12, olx: 8 }, cache_fresh: 2, cache_total: 2,
        refresh_used_hour: 1, refresh_remaining_hour: 9, refresh_limit_hour: 10, olx_errors_total: 2, olx_errors_today: 1 } })
    return respond({})
  })
  await page.goto("/")
  return state
}

export async function back(page: Page) {
  await page.evaluate(() => window.dispatchEvent(new Event("test-back")))
}
