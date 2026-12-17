export type Config = {
  query: string
  city: string
  city_id?: number | null
  mode?: "goods" | "pet_adoption"
  max_price_kzt: number | null
  min_price_kzt: number | null
  max_age_hours: number
  min_score: number
  desired: string[]
  red_flags: string[]
  required_keywords: string[]
  excluded_keywords: string[]
  condition: "new" | "used" | null
  reference_price_kzt: number | null
  category_id: number | null
  request_delay_seconds: number
  max_pages: number
  max_navigations: number
  watch_interval_seconds: number
  ai: { model: string; fallback_model: string | null; max_per_run: number; max_per_day: number; workers: number }
}

export type MarketStats = {
  median: number
  low: number
  high: number
  count: number
  scope: string
  comparability: string
}

export type MarketSample = {
  url: string
  title: string
  price_kzt: number
  city?: string | null
  published_at?: string | null
  seller_id?: string | null
}

export type MarketBucket = {
  scope: string
  label: string
  status: string
  found: number
  required: number
  stats?: MarketStats | null
  message?: string | null
}

export type ProductSpecs = {
  storage_gb?: number | null
  ram_gb?: number | null
  vram_gb?: number | null
  cpu?: string | null
  gpu?: string | null
  display_inches?: number | null
  resolution?: string | null
  refresh_hz?: number | null
  panel?: string | null
  storage_type?: string | null
  interface?: string | null
  form_factor?: string | null
  modules?: number | null
  memory_type?: string | null
  frequency_mhz?: number | null
  wattage_w?: number | null
  load_kg?: number | null
  volume_l?: number | null
  power_w?: number | null
  btu?: number | null
  area_m2?: number | null
  inverter?: boolean | null
  lens_mount?: string | null
  focal_length_mm?: string | null
  aperture?: string | null
  kit?: string | null
  platform?: string | null
  revision?: string | null
  media_type?: string | null
  connectivity?: string | null
  network?: string | null
  socket?: string | null
  charging_w?: number | null
  compatibility?: string[]
  extra?: Record<string, string>
}

export type ProductIdentity = {
  category?: string
  product_type?: string
  category_id?: number | null
  olx_category?: string | null
  brand?: string | null
  series?: string | null
  model?: string | null
  family?: string | null
  generation?: string | null
  variant?: string
  specs?: ProductSpecs
  storage_gb?: number | null
  ram_gb?: number | null
  cpu?: string | null
  gpu?: string | null
  format?: string | null
  board_vendor?: string | null
  condition?: string | null
  bundle_type?: string
  identity_confidence?: number
  missing_specs?: string[]
  conflicts?: string[]
  model_key?: string | null
  base_model_key?: string | null
  display_name?: string
  exclusion?: string | null
  multiple_models?: boolean
  recognition_version?: number
}

export type SimilarSample = MarketSample & {
  product_type: string
  model_label: string
  differences: string[]
}

export type ComponentPrice = {
  component: string
  label: string
  median_kzt: number
  samples: number
}

export type ComponentEstimate = {
  total_known_kzt: number
  priced: ComponentPrice[]
  unpriced: string[]
  note: string
}

export type MarketAssessment = {
  version?: number
  status: string
  stats?: MarketStats | null
  found: number
  required: number
  model_key?: string | null
  model_label?: string | null
  city: string
  updated_at: string
  source?: string
  samples?: MarketSample[]
  excluded_count?: number
  excluded_reasons?: Record<string, number>
  message?: string | null
  target_price_kzt?: number | null
  delta_kzt?: number | null
  delta_percent?: number | null
  city_bucket?: MarketBucket | null
  country_bucket?: MarketBucket | null
  expires_at?: string | null
  product_type?: string | null
  identity?: ProductIdentity | null
  similar_products?: SimilarSample[]
  component_estimate?: ComponentEstimate | null
}

export type ListingAnalysis = {
  score: number
  confidence?: number | null
  requirements_score?: number | null
  condition_score?: number | null
  trust_score?: number | null
  price_score?: number | null
  risk_score?: number | null
  summary: string
  pros: string[]
  risks: string[]
  verdict: string
  matched_requirements?: string[]
  missing_information?: string[]
  questions_to_seller?: string[]
  photo_findings?: string[]
  confirmed_specs?: string[]
  seller_claims?: string[]
  assumptions?: string[]
}

export type ListingFields = {
  url: string
  title: string
  price_kzt: number | null
  price_type?: string
  city: string | null
  district?: string | null
  published_at: string | null
  created_at?: string | null
  bumped_at?: string | null
  description?: string
  image_url?: string | null
  photos?: string[] | null
  attributes?: Record<string, string | number | boolean | null>
}

export type Listing = {
  id: number
  run_id: number
  listing: ListingFields
  analysis: ListingAnalysis | null
  favorite: boolean
  included: boolean
  reason: string | null
  market?: MarketAssessment | null
  price_drop_percent?: number | null
  is_new?: boolean
  analysis_stale?: boolean
}

export type FactState = "confirmed" | "denied" | "unknown"

export type PetFact = {
  state: FactState
  value?: string | null
  quote?: string | null
}

export type PetProfile = {
  species: PetFact
  name: PetFact
  sex: PetFact
  age: PetFact
  age_months?: number | null
  color: PetFact
  breed: PetFact
  litter_trained: PetFact
  scratching_post: PetFact
  neutered: PetFact
  vaccinated: PetFact
  parasites_treated: PetFact
  passport: PetFact
  temperament: PetFact
  health: PetFact
  food_care: PetFact
  reason: PetFact
  multiple_pets: PetFact
  district: PetFact
  handover: PetFact
  delivery: PetFact
  quotes?: { field: string; quote: string }[]
  missing_info?: string[]
}

export type PetFilters = {
  city: string
  include_suburbs: boolean
  species: string
  sex: string | null
  age_group: string | null
  breed: string | null
  price: string
  require_litter_trained: boolean
  require_neutered: boolean
  require_vaccinated: boolean
  max_age_days: number
  notifications: boolean
}

export type PetCard = {
  id: number
  olx_id: string
  listing: ListingFields & {
    description: string
    price_type: string
    photos: string[]
    attributes: Record<string, string | number | boolean | null>
    category_id?: number | null
  }
  profile: PetProfile
  decision: "suitable" | "clarify" | "excluded" | string
  tab: string
  reasons: string[]
  favorite: boolean
  hidden: boolean
  first_seen_at: string
  last_seen_at: string
  expires_at: string
}

export type PetSearchCounts = {
  found: number
  fetched: number
  duplicates: number
  suitable: number
  clarify: number
  excluded: number
  too_old: number
  reasons?: Record<string, number>
}

export type PetSearchResponse = {
  id: number
  status: string
  created_at: string
  expires_at: string
  filters: PetFilters
  counts: PetSearchCounts
  stats?: unknown
  cards: PetCard[]
}

export type MarketWorkerStatus = {
  state: string
  pending: number
  due?: number
  running: string | null
  processed: number
  coalesced: number
  dropped: number
  retries: number
  done?: number
  failed?: number
  by_status?: Record<string, number>
  last_error: string | null
  last_started_at: string | null
  last_finished_at: string | null
  next_retry_at: string | null
  capacity: number
}

export type WatchState = {
  profile?: Config | null
  active: boolean
  running: boolean
  run_id: number | null
  interval_seconds: number | null
  use_ai?: boolean | null
  last_cycle_at: string | null
  last_success_at?: string | null
  next_cycle_at: string | null
  last_status?: string | null
  last_error: string | null
  market_worker?: MarketWorkerStatus
}

export type AdminStats = {
  outbox: Record<string, number>
  webhook_outbox?: Record<string, number>
  runs: Record<string, number>
  attempts_today: number
  attempts_by_outcome?: Record<string, number>
  answered_models?: Record<string, number>
  fallback_reasons?: Record<string, number>
  avg_model_ms?: number | null
  pending_queue: number
  stale_cards?: number
  watches_health?: {
    ok: boolean
    active_count: number
    problem_run_id: number | null
    problem_status: string | null
    problem_error: string | null
    rows: { owner_user_id: number; run_id: number | null; interval_seconds: number; active: boolean; use_ai?: boolean; last_cycle_at: string | null; last_success_at?: string | null; next_cycle_at: string | null; last_status?: string; last_error: string | null }[]
  }
  delivery?: { worker_alive: boolean; heartbeat_age_seconds: number | null; outbox: Record<string, number>; webhook_outbox: Record<string, number> }
  market_worker?: MarketWorkerStatus
  sqlite?: { errors: number; retries: number; max_ms: number; last_error: string | null }
  recognition?: {
    total_cards: number
    recognized_cards: number
    recognized_share_percent: number
    categories: Record<string, { total: number; recognized: number; recognized_share_percent: number; with_median: number; median_share_percent: number }>
    olx_categories?: Record<string, { category_id?: number | null; name: string; path?: string | null; product_type: string; total: number; recognized: number; recognized_share_percent: number; with_median: number; median_share_percent: number; exact_analogs_total: number; avg_exact_analogs?: number | null }>
  }
  market?: {
    total_cards: number
    with_median: number
    median_share_percent: number
    statuses: Record<string, number>
    excluded_reasons: Record<string, number>
    observations_fresh: number
    observations_total: number
    observations_by_source: Record<string, number>
    cache_fresh: number
    cache_total: number
    refresh_used_hour: number
    refresh_remaining_hour: number
    refresh_limit_hour: number
    refresh_pages_limit?: number
    max_job_attempts?: number
    olx_errors_total: number
    olx_errors_today: number
  }
  active_watches: { owner_user_id: number; run_id: number | null; interval_seconds: number; use_ai?: boolean; last_cycle_at: string | null; last_success_at?: string | null; next_cycle_at: string | null; last_status?: string; last_error: string | null }[]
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
  stale?: number
  collection_finished: boolean
  collection_error: string | null
  analysis_error: string | null
  analysis_retry_at: string | null
  stats?: { collection_seconds?: number; model_seconds?: number; processed?: number; collection_pages?: number; offers_scanned?: number; skipped_reasons?: Record<string, number> } | null
}
export type Job = { phase: string; run_id: number | null; run: Run | null; processed: number; error: string | null; watch?: boolean }
export type Bootstrap = { token: string; mode?: string; setup_completed: boolean; has_key: boolean; config: Config | null }
export type CategoryNode = { id: number; name: string; parent_id: number; path: string }
export type CategorySuggestion = { category_id: number | null; name?: string; path?: string[] }
export type SavedProfile = { id: number; name: string; profile: Config; created_at: string; updated_at: string }
export type OwnerStats = {
  runs: number
  saved: number
  included: number
  attempts_today: number
  outbox: Record<string, number>
  saved_profiles: number
  watch?: { active: boolean; run_id: number | null; interval_seconds: number; last_cycle_at: string | null; last_success_at?: string | null; next_cycle_at: string | null; last_status?: string; last_error: string | null } | null
}
export type TelegramAuth = { token: string; user_id: number; access: boolean; is_admin: boolean }
export type AccessUser = { user_id: number; chat_id: number; username: string | null; first_name: string | null; access: boolean; is_admin: boolean }

export const defaultPetFilters: PetFilters = {
  city: "Алматы", include_suburbs: false, species: "cat", sex: null, age_group: null, breed: null,
  price: "free", require_litter_trained: true, require_neutered: false, require_vaccinated: false,
  max_age_days: 7, notifications: false,
}

export const defaultConfig: Config = {
  query: "", city: "", min_price_kzt: null, max_price_kzt: 200000, max_age_hours: 72, min_score: 8,
  desired: [], red_flags: [], required_keywords: [], excluded_keywords: [], condition: null, reference_price_kzt: null, category_id: null,
  request_delay_seconds: 0.2, max_pages: 50, max_navigations: 500, watch_interval_seconds: 120,
  ai: { model: "muse-ember-1.1-free", fallback_model: "hy4-flash", max_per_run: 20, max_per_day: 50, workers: 8 },
}
