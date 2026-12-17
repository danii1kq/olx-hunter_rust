import { useEffect, useState } from "react"
import { ChevronDown, ExternalLink, RefreshCw } from "lucide-react"
import { comparabilityLabel, excludedReasonLabel, marketScopeLabel, price, safeOlxLink, date } from "../lib/listing"
import type { Request } from "../hooks/useSession"
import type { Listing, MarketAssessment, MarketBucket, MarketStats } from "../types"

type PricePoint = { recorded_at: string; price_kzt: number | null }

function plural(count: number) {
  const value = new Intl.PluralRules("ru").select(count)
  return value === "one" ? "объявление" : value === "few" ? "объявления" : "объявлений"
}

function deltaText(assessment: MarketAssessment, median: number, value: number | null) {
  const percent = assessment.delta_percent ?? (value != null ? (value - median) / median * 100 : null)
  const delta = assessment.delta_kzt ?? (value != null ? value - median : null)
  if (percent == null || delta == null) return null
  const rounded = Math.round(Math.abs(percent) * 10) / 10
  if (Math.abs(percent) < 0.05) return "На уровне рынка"
  return `На ${rounded}% ${percent < 0 ? "дешевле" : "дороже"} · ${delta < 0 ? "−" : "+"}${price(Math.abs(delta))}`
}

function MarketRuler({ stats, value }: { stats: MarketStats; value: number | null }) {
  const { low, median, high } = stats
  const points = [low, median, high, ...(value != null ? [value] : [])]
  const min = Math.min(...points)
  const max = Math.max(...points)
  const position = (n: number) => min === max ? 50 : 4 + (n - min) / (max - min) * 92
  return <>
    {value != null && <div className="ruler" aria-hidden="true">
      <span className="range" style={{ left: position(low) + "%", width: "calc(" + position(high) + "% - " + position(low) + "%)" }} />
      <span className="tick" style={{ left: position(median) + "%" }} />
      <span className="marker" style={{ left: position(value) + "%" }} />
    </div>}
    <div className="market-scale-labels">
      <span>{price(low)}</span>
      <strong>Медиана {price(median)}</strong>
      <span>{price(high)}</span>
    </div>
    {value != null && <div className="legend"><span>25-й процентиль - 75-й процентиль</span><span>Этот товар · {price(value)}</span></div>}
  </>
}

function bucketStatusLabel(bucket: MarketBucket) {
  if (bucket.status === "ok") return "медиана по этой выборке"
  if (bucket.status === "unreliable") return "цены слишком различаются"
  return `нужно ещё ${Math.max(0, bucket.required - bucket.found)}`
}

function MarketBuckets({ market }: { market: MarketAssessment | null | undefined }) {
  const buckets = [market?.city_bucket, market?.country_bucket].filter((bucket): bucket is MarketBucket => !!bucket)
  if (!buckets.length) return null
  return <div className="market-buckets">
    {buckets.map(bucket => <p key={bucket.label} className={"market-bucket market-bucket-" + bucket.status}>
      <strong>{bucket.label}</strong> · {bucket.found} {plural(bucket.found)} · {bucketStatusLabel(bucket)}
    </p>)}
  </div>
}

const productTypeLabels: Record<string, string> = {
  smartphone: "Смартфон", feature_phone: "Кнопочный телефон", tablet: "Планшет", ebook: "Электронная книга",
  graphics_tablet: "Графический планшет", laptop: "Ноутбук", desktop_pc: "Готовый компьютер", server: "Сервер",
  gpu: "Видеокарта", cpu: "Процессор", motherboard: "Материнская плата", ram: "Оперативная память",
  ssd: "SSD", hdd: "HDD", psu: "Блок питания", cooling: "Охлаждение", external_storage: "Внешний накопитель",
  peripheral: "Периферия", monitor: "Монитор", tv: "Телевизор", projector: "Проектор", console: "Игровая приставка",
  game: "Игра", headphones: "Наушники", portable_speaker: "Портативная колонка", speakers: "Акустика",
  amplifier: "Усилитель", turntable: "Проигрыватель", camera: "Фотоаппарат", lens: "Объектив",
  action_camera: "Экшн-камера", camcorder: "Видеокамера", refrigerator: "Холодильник",
  washing_machine: "Стиральная машина", vacuum_cleaner: "Пылесос", iron: "Утюг", dishwasher: "Посудомоечная машина",
  microwave: "Микроволновая печь", stove: "Плита", kettle: "Чайник", coffee_machine: "Кофемашина",
  multicooker: "Мультиварка", air_conditioner: "Кондиционер", heater: "Обогреватель", fan: "Вентилятор",
  air_purifier: "Очиститель воздуха", humidifier: "Увлажнитель воздуха", smartwatch: "Смарт-часы",
  router: "Роутер", ups: "ИБП", shaver_trimmer: "Бритва / триммер", hair_dryer: "Фен", scales: "Весы",
  phone_accessory: "Аксессуар для телефона", phone_part: "Запчасть для телефона", laptop_accessory: "Аксессуар для ноутбука",
  laptop_part: "Запчасть для ноутбука", tablet_accessory: "Аксессуар для планшета", gaming_accessory: "Игровой аксессуар",
  electronics_accessory: "Аксессуар / комплектующее", non_comparable: "Индивидуальное предложение",
}

const statusLabels: Record<string, string> = {
  ok: "Надёжная медиана", insufficient: "Недостаточно аналогов", unreliable: "Цены слишком различаются",
  excluded: "Не участвует в точной выборке", unknown_model: "Модель не распознана",
  non_comparable: "Индивидуальное предложение без рыночной медианы",
}

function MarketAnalytics({ item, market, refreshing, error, notice, refresh, setRefreshError }: {
  item: Listing
  market: MarketAssessment | null | undefined
  refreshing: boolean
  error: string
  notice: string
  refresh: () => void
  setRefreshError: (value: string) => void
}) {
  const value = item.listing.price_kzt
  const stats = market?.status === "ok" && market.stats && ["high", "medium"].includes(market.stats.comparability)
    ? market.stats
    : null
  const samples = market?.samples ?? []
  const similar = market?.similar_products ?? []
  const identity = market?.identity
  const estimate = market?.component_estimate
  const excluded = Object.entries(market?.excluded_reasons ?? {}).filter(([, count]) => count > 0).sort((a, b) => b[1] - a[1])
  const status = market?.status ?? "insufficient"
  const delta = stats ? deltaText(market!, stats.median, value) : null

  return <section className="market" aria-label="Рыночная стоимость">
    <div className="market-head">
      <h3>Рыночная стоимость</h3>
      <button type="button" className="btn btn-ghost btn-small market-refresh" disabled={refreshing} onClick={refresh}>
        <RefreshCw size={15} className={refreshing ? "spin" : ""} />{refreshing ? "Обновляем…" : "Обновить"}
      </button>
    </div>
    {error && <p className="market-error" role="alert">{error} <button type="button" className="btn btn-ghost btn-small" onClick={() => setRefreshError("")}>Скрыть</button></p>}
    {notice && <p className="market-notice" role="status">{notice}</p>}

    {market && <div className="market-recognition">
      <p className="market-model"><strong>{productTypeLabels[market.product_type ?? identity?.product_type ?? ""] ?? "Товар"}</strong>
        {market.model_label ? ` · ${market.model_label}` : ""}</p>
      {identity && <p className="market-meta">
        {identity.brand ? `бренд ${identity.brand}` : "бренд не указан"}
        {identity.series ? ` · линейка ${identity.series}` : ""}
        {identity.generation ? ` · поколение ${identity.generation}` : ""}
        {identity.variant && identity.variant !== "base" ? ` · модификация ${identity.variant.replace(/_/g, " ")}` : ""}
        {identity.condition ? ` · ${identity.condition === "new" ? "новый" : "б/у"}` : " · состояние не указано"}
        {identity.identity_confidence != null ? ` · достоверность распознавания ${identity.identity_confidence}%` : ""}
      </p>}
      {!!identity?.missing_specs?.length && <p className="market-note">Не хватает характеристик: {identity.missing_specs.map(excludedReasonLabel).join(", ")}.</p>}
      {!!identity?.conflicts?.length && <p className="market-note">Противоречия в характеристиках: {identity.conflicts.map(excludedReasonLabel).join(", ")}.</p>}
    </div>}

    {stats && market ? <>
      <div className="market-labels">
        <strong>{price(stats.median)}</strong>
        {delta && <span className={(market.delta_percent ?? (value != null ? value - stats.median : 0)) < 0 ? "saving" : ""}>{delta}</span>}
      </div>
      <MarketRuler stats={stats} value={value} />
      <p className="market-meta">
        {stats.count} {plural(stats.count)} {marketScopeLabel(stats.scope)} · сопоставимость {comparabilityLabel(stats.comparability)}
        {market.updated_at ? ` · обновлено ${new Date(market.updated_at).toLocaleString("ru-RU", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" })}` : ""}
      </p>
      <MarketBuckets market={market} />
      <p className="market-note">Это цены предложений на OLX; фактические цены завершённых сделок сервису неизвестны.</p>
    </> : <div className="market-warning" role="status">
      <strong>{statusLabels[status] ?? "Недостаточно аналогов для медианы"}</strong>
      <p>{market?.message ?? `Найдено ${market?.found ?? 0} из ${market?.required ?? 8} необходимых аналогов.`}</p>
      <MarketBuckets market={market} />
      {!market?.message && <p>Похожие товары показываются отдельно и не влияют на медиану: сравнение идёт только по точной модели и конфигурации.</p>}
      <p className="market-note">Это цены предложений на OLX; фактические цены завершённых сделок сервису неизвестны.</p>
    </div>}

    {estimate && <details className="detail-section market-component-estimate">
      <summary>Сумма ориентиров по компонентам: {price(estimate.total_known_kzt)}<ChevronDown size={18} /></summary>
      <div className="block-content">
        <dl className="facts">{estimate.priced.map(component => <div key={component.component}>
          <dt>{component.label} · {component.samples} предл.</dt><dd>{price(component.median_kzt)}</dd>
        </div>)}</dl>
        {!!estimate.unpriced.length && <p className="market-note">Нет надёжной оценки: {estimate.unpriced.join(", ")}.</p>}
        <p className="market-note">{estimate.note}</p>
      </div>
    </details>}

    {samples.length > 0 && <details className="detail-section market-samples">
      <summary>Точные аналоги ({samples.length})<ChevronDown size={18} /></summary>
      <div className="block-content">
        <ul className="analogs">{samples.map((sample, index) => {
          const url = safeOlxLink(sample.url)
          return <li key={sample.url + index}>
            <a href={url ?? undefined} target="_blank" rel="noopener noreferrer" onClick={event => { if (!url) event.preventDefault() }}>
              <span>{sample.title}</span>
              <small>{[sample.city, sample.published_at ? date(sample.published_at) : null].filter(Boolean).join(" · ")}</small>
              <strong>{price(sample.price_kzt)} {url && <ExternalLink size={13} />}</strong>
            </a>
          </li>
        })}</ul>
        <p className="market-note">Выборка: {market?.city || "город не указан"} и Казахстан, объявления до 30 дней, без запчастей, рассрочки, копий, дублей, неизвестного состояния и продавца. Влияние одного продавца ограничено двумя объявлениями.</p>
      </div>
    </details>}

    {similar.length > 0 && <details className="detail-section market-similar">
      <summary>Похожие товары ({similar.length}) - не входят в медиану<ChevronDown size={18} /></summary>
      <div className="block-content">
        <ul className="analogs">{similar.map((sample, index) => {
          const url = safeOlxLink(sample.url)
          return <li key={sample.url + index}>
            <a href={url ?? undefined} target="_blank" rel="noopener noreferrer" onClick={event => { if (!url) event.preventDefault() }}>
              <span>{sample.model_label || sample.title}</span>
              <small>{sample.differences.join(" · ")}</small>
              <strong>{price(sample.price_kzt)} {url && <ExternalLink size={13} />}</strong>
            </a>
          </li>
        })}</ul>
        <p className="market-note">Эти объявления отличаются моделью, модификацией или характеристиками и приведены только для справки.</p>
      </div>
    </details>}

    {excluded.length > 0 && <details className="detail-section market-excluded">
      <summary>Исключённые объявления: {market?.excluded_count ?? excluded.reduce((sum, [, count]) => sum + count, 0)}<ChevronDown size={18} /></summary>
      <div className="block-content"><dl className="facts">{excluded.map(([reason, count]) => <div key={reason}>
        <dt>{excludedReasonLabel(reason)}</dt><dd>{count}</dd>
      </div>)}</dl></div>
    </details>}

    <details className="detail-section market-method">
      <summary>Как рассчитана цена<ChevronDown size={18} /></summary>
      <div className="block-content">
        <p>Сравниваются только точные аналоги того же типа, модели, модификации, состояния и обязательных характеристик. Похожие товары, другие бренды и категории в медиану не входят.</p>
        <p>Нужно минимум 8 свежих объявлений не старше 30 дней с известным продавцом; надёжность выборки проверяется по IQR 1.5 и ценовым кластерам. Один продавец влияет не более чем двумя объявлениями.</p>
        <p>Надёжная медиана города приоритетнее выборки Казахстана. Все проценты и разница в тенге рассчитаны сервером; ИИ объясняет результат и не придумывает цены.</p>
      </div>
    </details>
  </section>
}

function PriceChart({ points }: { points: PricePoint[] }) {
  const valid = points.filter((point): point is PricePoint & { price_kzt: number } => point.price_kzt != null && point.price_kzt > 0)
  if (valid.length < 2) return <p>Изменений цены пока нет.</p>
  const values = valid.map(p => p.price_kzt)
  const min = Math.min(...values)
  const max = Math.max(...values)
  const times = valid.map(p => Date.parse(p.recorded_at))
  const duration = times[times.length - 1] - times[0]
  const coords = values.map((value, i) => ({
    x: 6 + 288 * (duration > 0 ? (times[i] - times[0]) / duration : i / (values.length - 1)),
    y: max === min ? 36 : 66 - 60 * (value - min) / (max - min),
  }))
  return <>
    <svg className="price-chart" viewBox="0 0 300 72" role="img" aria-label={"История цены от " + price(min) + " до " + price(max)}>
      <polyline fill="none" stroke="currentColor" strokeWidth="2" points={coords.map(p => p.x + "," + p.y).join(" ")} />
      {coords.map((point, index) => <circle key={index} cx={point.x} cy={point.y} r="3" fill="currentColor" />)}
    </svg>
    <dl className="facts">{[...valid].reverse().map((p, i) => <div key={i}>
      <dt>{new Date(p.recorded_at).toLocaleString("ru-RU", { dateStyle: "medium", timeStyle: "short" })}</dt><dd>{price(p.price_kzt)}</dd>
    </div>)}</dl>
  </>
}

export function Pricing({ item, request, token, onUpdated }: {
  item: Listing; request: Request; token: string; onUpdated?: (item: Listing) => void
}) {
  const [points, setPoints] = useState<PricePoint[] | null>(null)
  const [error, setError] = useState(false)
  const [retry, setRetry] = useState(0)
  const [market, setMarket] = useState<MarketAssessment | null | undefined>(item.market)
  const [refreshing, setRefreshing] = useState(false)
  const [refreshError, setRefreshError] = useState("")
  const [notice, setNotice] = useState("")
  useEffect(() => { setMarket(item.market) }, [item.id, item.market])
  useEffect(() => { setRefreshError(""); setNotice("") }, [item.id])
  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    setError(false)
    setPoints(null)
    request<PricePoint[]>("/api/listings/" + item.id + "/prices", token, { signal })
      .then(result => { if (!signal.aborted) setPoints(result) })
      .catch(() => { if (!signal.aborted) setError(true) })
    return () => controller.abort()
  }, [item.id, item.listing.price_kzt, request, token, retry])
  async function refreshMarket() {
    if (refreshing) return
    setRefreshing(true)
    setRefreshError("")
    setNotice("")
    try {
      const fresh = await request<Listing>("/api/listings/" + item.id + "/market/refresh?run_id=" + item.run_id, token, { method: "POST" })
      setMarket(fresh.market)
      onUpdated?.(fresh)
      setNotice("Рыночные данные обновлены.")
    } catch (err) {
      setRefreshError(err instanceof Error ? err.message : "Не удалось обновить рыночные данные.")
    } finally {
      setRefreshing(false)
    }
  }
  return <>
    <MarketAnalytics item={item} market={market} refreshing={refreshing} error={refreshError} notice={notice}
      refresh={() => void refreshMarket()} setRefreshError={setRefreshError} />
    <details className="detail-section">
      <summary>История цены<ChevronDown size={18} /></summary>
      <div className="block-content">{error ?
        <p role="alert">Не удалось загрузить цены. <button className="btn btn-ghost" onClick={() => setRetry(n => n + 1)}>Повторить</button></p> :
        points ? <PriceChart points={points} /> : <p>Загружаем цены…</p>}
      </div>
    </details>
  </>
}
