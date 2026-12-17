import { useEffect, useRef, useState } from "react"
import { defaultResultFilters, type ResultFilterValues } from "../components/ResultFilters"
import type { Listing, Run } from "../types"
import type { Request } from "./useSession"
import { selectionFeedback } from "../telegram"

const pageSize = 24
export type Filter = "interesting" | "all" | "clarify"
type View = { filter: Filter; values: ResultFilterValues; search: string }
type Page = { path: string; items: Listing[]; offset: number; more: boolean; revision: string }
type Options = {
  request: Request; token?: string; scope: string; run?: Run | null; visible: boolean
  cycle?: string | null; refresh: number; onError: (error: string) => void
}

function catalogPath(run: Run | null | undefined, favorites: boolean, view: View) {
  if (!run && !favorites) return ""
  const { values, filter, search } = view
  const params = new URLSearchParams({ sort: values.sort, limit: String(pageSize + 1) })
  if (favorites) params.set("favorites", "true")
  else if (run) params.set("run_id", String(run.id))
  if (filter === "interesting") params.set("included", "true")
  if (filter === "clarify") params.set("verdict", "clarify")
  if (search.trim()) params.set("q", search.trim())
  if (values.min) params.set("min_price_kzt", values.min)
  if (values.max) params.set("max_price_kzt", values.max)
  if (values.condition) params.set("condition", values.condition)
  if (values.priceDrop) params.set("price_drop", "true")
  if (values.onlyNew) params.set("new", "true")
  if (values.minScore) params.set("min_score", values.minScore)
  if (values.hasMedian) params.set("has_median", "true")
  if (values.discountMin) params.set("discount_min", values.discountMin)
  return "/api/listings?" + params
}

export function useCatalog({ request, token, scope, run, visible, cycle, refresh, onError }: Options) {
  const [views, setViews] = useState<Record<string, View>>({})
  const [pages, setPages] = useState<Record<string, Page>>({})
  const [issue, setIssue] = useState("")
  const [loadingMore, setLoadingMore] = useState(false)
  const [reload, setReload] = useState(0)
  const [selected, setSelected] = useState<Listing | null>(null)
  const [saving, setSaving] = useState<ReadonlySet<number>>(new Set())
  const savingIds = useRef(new Set<number>())
  const moreRequest = useRef<AbortController | null>(null)
  const favorites = scope === "favorites"
  const view: View = views[scope] ?? { filter: scope === "listings" ? "interesting" : "all", values: defaultResultFilters, search: "" }
  const path = scope === "history" ? "" : catalogPath(run, favorites, view)
  const current = path && pages[scope]?.path === path ? pages[scope] : undefined
  const revision = run && !favorites ? [run.id, run.saved, run.included, run.analyzed, run.pending, run.status, cycle].join("/") : ""
  const [staged, setStaged] = useState<Page | null>(null)
  const latest = useRef(current)
  latest.current = current

  function update(change: Partial<View>) {
    setViews(old => ({ ...old, [scope]: { ...view, ...change } }))
    setSelected(null)
    window.scrollTo(0, 0)
  }

  useEffect(() => {
    if (!token || !path || !visible) return
    const controller = new AbortController()
    const { signal } = controller
    // Revalidate all visible pages, including price changes below the fold.
    // Request one extra item to distinguish the last page at the API limit.
    const size = Math.max(pageSize, latest.current?.offset ?? 0)
    async function read() {
      const rows: Listing[] = []
      while (rows.length <= size) {
        const limit = Math.min(500, size + 1 - rows.length)
        const url = new URL(path, window.location.origin)
        url.searchParams.set("limit", String(limit))
        if (rows.length) url.searchParams.set("offset", String(rows.length))
        const batch = await request<Listing[]>(url.pathname + url.search, token!, { signal })
        if (signal.aborted) return
        rows.push(...batch)
        if (batch.length < limit) break
      }
      setIssue("")
      const page = { path, items: rows.slice(0, size), offset: size, more: rows.length > size, revision }
      const before = latest.current
      if (before && before.offset > size) return
      // Never reorder a populated list underneath the reader.
      const changed = before?.items.length && JSON.stringify(before.items) !== JSON.stringify(page.items)
      if (changed && (before.revision !== revision || window.scrollY > 0)) {
        setStaged(page)
      } else {
        setStaged(null)
        setPages(old => ({ ...old, [scope]: page }))
      }
    }
    void read().catch(() => { if (!signal.aborted) setIssue(path) })
    return () => controller.abort()
  }, [token, request, path, revision, reload, refresh, scope, visible])

  useEffect(() => () => moreRequest.current?.abort(), [path, reload])
  async function more() {
    if (!token || !current?.more || moreRequest.current) return
    const { offset } = current
    const controller = new AbortController()
    moreRequest.current = controller
    setLoadingMore(true)
    try {
      const next = await request<Listing[]>(path + "&offset=" + offset, token, { signal: controller.signal })
      if (controller.signal.aborted) return
      setPages(old => {
        const previous = old[scope]
        if (previous?.path !== path || previous.offset !== offset) return old
        const ids = new Set(previous.items.map(item => item.id))
        const items = [...previous.items, ...next.slice(0, pageSize).filter(item => !ids.has(item.id))]
        return { ...old, [scope]: { ...previous, items, offset: offset + pageSize, more: next.length > pageSize } }
      })
    } catch {
      if (!controller.signal.aborted) onError("Не удалось загрузить следующую страницу.")
    } finally {
      moreRequest.current = null
      setLoadingMore(false)
    }
  }

  async function toggle(item: Listing) {
    if (!token || savingIds.current.has(item.id)) return
    savingIds.current.add(item.id)
    setSaving(new Set(savingIds.current))
    try {
      const saved = await request<{ ids: number[]; favorite: boolean }>("/api/listings/" + item.id + "/favorite", token, {
        method: "PUT", body: JSON.stringify({ favorite: !item.favorite }),
      })
      const ids = new Set(saved.ids)
      const mark = (entry: Listing) => ids.has(entry.id) ? { ...entry, favorite: saved.favorite } : entry
      if (favorites) moreRequest.current?.abort()
      const patch = (page: Page) => {
        const items = !saved.favorite && page.path.includes("favorites=true")
          ? page.items.filter(entry => !ids.has(entry.id)) : page.items.map(mark)
        return { ...page, items, offset: page.offset - (page.items.length - items.length) }
      }
      setPages(old => Object.fromEntries(Object.entries(old).map(([key, page]) => [key, patch(page)])))
      setStaged(old => old && patch(old))
      setSelected(old => old && mark(old))
      selectionFeedback()
    } catch { onError("Не удалось обновить избранное.") }
    finally {
      savingIds.current.delete(item.id)
      setSaving(new Set(savingIds.current))
    }
  }

  function patchItem(runId: number, id: number, patch: Partial<Listing>) {
    const matches = (item: Listing) => item.id === id && item.run_id === runId
    const apply = (item: Listing) => matches(item) ? { ...item, ...patch } : item
    setPages(old => Object.fromEntries(Object.entries(old).map(([key, page]) => {
      if (!page.items.some(matches)) return [key, page]
      return [key, { ...page, items: page.items.map(apply) }]
    })))
    setStaged(old => old ? { ...old, items: old.items.map(apply) } : old)
    setSelected(old => old && matches(old) ? { ...old, ...patch } : old)
  }

  const changes = staged?.path === path ? staged : null
  const previousIds = changes && new Set(current?.items.map(item => item.id))
  const hasNew = previousIds && changes?.items.some(item => !previousIds.has(item.id))
  return { view, update, patchItem, selected, setSelected, items: current?.items ?? [], saving, toggle, loadingMore, more,
    hasMore: !!current?.more, hasPath: !!path, loading: !!path && !current && issue !== path, issue: !!path && issue === path,
    retry: () => setReload(n => n + 1), hasChanges: !!changes, hasNew,
    showChanges() {
      if (!changes) return
      moreRequest.current?.abort()
      setPages(old => ({ ...old, [scope]: changes }))
      setStaged(null)
      setSelected(null)
      window.scrollTo(0, 0)
    },
  }
}
