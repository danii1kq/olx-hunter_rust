import { useEffect, useState } from "react"
import { Bookmark, Search, SlidersHorizontal, X } from "lucide-react"
import { defaultResultFilters } from "./ResultFilters"
import type { useCatalog } from "../hooks/useCatalog"
import { selectionFeedback } from "../telegram"

type Catalog = ReturnType<typeof useCatalog>

export function CatalogTools({ catalog, open, showSearch, onSearch, count }: {
  catalog: Catalog; open: (trigger: HTMLElement) => void; count?: number
  showSearch: boolean; onSearch: (open: boolean) => void
}) {
  const { view, update } = catalog
  const [text, setText] = useState(view.search)
  useEffect(() => { setText(view.search) }, [view.search])
  useEffect(() => {
    if (text === view.search) return
    const timer = window.setTimeout(() => update({ search: text }), 240)
    return () => window.clearTimeout(timer)
  }, [text, view.search, view.values, view.filter])
  const dirty = JSON.stringify(view.values) !== JSON.stringify(defaultResultFilters)
  const expanded = showSearch || !!view.search
  function close() {
    setText("")
    update({ search: "" })
    onSearch(false)
  }
  return <div className="tools">
    <div className="toolbar">
      <div className="tabs" role="group" aria-label="Отбор по оценке">
        {([["interesting", "Подходят"], ["all", "Все"], ["clarify", "Уточнить"]] as const).map(([value, label]) =>
          <button key={value} aria-pressed={view.filter === value}
            onClick={() => { update({ filter: value }); selectionFeedback() }}>
            {label}{value === "interesting" && count != null && !dirty && !view.search && count < 1000 && <small>{count}</small>}
          </button>)}
      </div>
      <button className="icon-btn" aria-label="Поиск по результатам" aria-expanded={expanded}
        onClick={() => expanded ? close() : onSearch(true)}><Search size={20} /></button>
      <button className={"icon-btn filter-button" + (dirty ? " is-filtered" : "")} aria-label="Фильтры и сортировка"
        onClick={e => open(e.currentTarget)}><SlidersHorizontal size={20} /></button>
    </div>
    {expanded && <div className="search-box">
      <Search size={18} /><input autoFocus={showSearch} type="search" maxLength={200} value={text}
        aria-label="Найти в результатах" placeholder="Найти в результатах" onChange={e => setText(e.target.value)}
        onKeyDown={e => { if (e.key === "Escape") close(); if (e.key === "Enter") e.currentTarget.blur() }} />
      <button className="icon-btn" aria-label="Закрыть поиск" onClick={close}><X size={18} /></button>
    </div>}
  </div>
}

export function EmptyCatalog({ catalog, favorites, working, goHome }: {
  catalog: Catalog; favorites: boolean; working: boolean; goHome: () => void
}) {
  const { view, update, hasPath } = catalog
  const filtered = view.search || JSON.stringify(view.values) !== JSON.stringify(defaultResultFilters) ||
    (view.filter !== "all" && (favorites || view.filter === "clarify"))
  const saved = favorites && !filtered
  return <section className="empty">
    {saved ? <Bookmark /> : <Search />}
    <h2>{saved ? "В избранном пока пусто" : filtered ? "Совпадений нет" : working ? "Ищем объявления" :
      !hasPath ? "Запустите первый поиск" : "Пока ничего не подошло"}</h2>
    <p>{saved ? "Нажмите на закладку у объявления, чтобы вернуться к нему позже." :
      filtered ? "Попробуйте другой запрос или ослабьте условия." :
      working ? "Находки появятся здесь по мере обработки." :
      !hasPath ? "Выберите «Найти» для разовой проверки или «Следить» для регулярного поиска." :
      "Попробуйте изменить требования или расширить бюджет."}</p>
    {filtered ? <button className="btn btn-outline" onClick={() => update({ search: "", filter: "all", values: defaultResultFilters })}>Сбросить фильтры</button>
      : saved ? <button className="btn btn-outline" onClick={goHome}>К находкам</button>
      : hasPath && view.filter !== "all" && <button className="btn btn-outline" onClick={() => update({ filter: "all" })}>Показать все объявления</button>}
  </section>
}
