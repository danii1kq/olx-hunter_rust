export type Config = {
  query: string
  city: string
  max_price_kzt: number | null
  min_price_kzt: number | null
  max_age_hours: number
  min_score: number
  desired: string[]
  red_flags: string[]
  reference_price_kzt: number | null
  category_id: number | null
  request_delay_seconds: number
  max_pages: number
  max_navigations: number
  watch_interval_seconds: number
  ai: { model: string; fallback_model: string | null; max_per_run: number; max_per_day: number; workers: number }
}

export type Listing = {
  id: number
  run_id: number
  listing: { url: string; title: string; price_kzt: number | null; city: string | null; published_at: string | null; image_url?: string | null; attributes?: Record<string, string | number | boolean | null> }
  analysis: { score: number; summary: string; pros: string[]; risks: string[]; verdict: string } | null
  favorite: boolean
  included: boolean
  reason: string | null
}

export type Run = {
  id: number
  started_at: string
  status: string
  profile: Pick<Config, "query" | "city" | "min_price_kzt" | "max_price_kzt" | "min_score" | "category_id">
  saved: number
  analyzed: number
  included: number
  pending: number
  needs_retry: number
  collection_finished: boolean
  collection_error: string | null
  analysis_error: string | null
  analysis_retry_at: string | null
  stats?: { collection_seconds?: number; model_seconds?: number; processed?: number } | null
}
export type Job = { phase: string; run_id: number | null; run: Run | null; processed: number; error: string | null; watch?: boolean }
export type Bootstrap = { token: string; mode?: string; setup_completed: boolean; has_key: boolean; config: Config | null }
export type CategoryNode = { id: number; name: string; parent_id: number; path: string }
export type CategorySuggestion = { category_id: number | null; name?: string; path?: string[] }
export type TelegramAuth = { token: string; user_id: number; access: boolean; is_admin: boolean }
export type AccessUser = { user_id: number; chat_id: number; username: string | null; first_name: string | null; access: boolean; is_admin: boolean }

export const defaultConfig: Config = {
  query: "", city: "", min_price_kzt: null, max_price_kzt: 200000, max_age_hours: 72, min_score: 8,
  desired: [], red_flags: [], reference_price_kzt: null, category_id: null,
  request_delay_seconds: 0.2, max_pages: 50, max_navigations: 500, watch_interval_seconds: 120,
  ai: { model: "muse-ember-1.1-free", fallback_model: "hy4-flash", max_per_run: 20, max_per_day: 50, workers: 8 },
}
