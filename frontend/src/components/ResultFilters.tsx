import * as Dialog from "@radix-ui/react-dialog"
import { X } from "lucide-react"
import { useState } from "react"

export type ResultFilterValues = {
  min: string
  max: string
  sort: string
  condition: string
  priceDrop: boolean
  onlyNew: boolean
  minScore: string
  hasMedian: boolean
  discountMin: string
}
export const defaultResultFilters: ResultFilterValues = {
  min: "", max: "", sort: "score", condition: "", priceDrop: false, onlyNew: false, minScore: "",
  hasMedian: false, discountMin: "",
}
const sortOptions = [["score", "По оценке"], ["discount", "По скидке к рынку"], ["price", "Сначала дешевле"], ["recent", "Сначала новые"]] as const

export function ResultFilters({ initial, apply, close, returnFocus }: {
  initial: ResultFilterValues
  apply: (values: ResultFilterValues) => void
  close: () => void
  returnFocus: () => void
}) {
  const [values, setValues] = useState(initial)
  const invalid = !!(values.min && values.max && Number(values.min) > Number(values.max))
  const scoreInvalid = !!values.minScore && (Number(values.minScore) < 1 || Number(values.minScore) > 10)

  return <Dialog.Root open onOpenChange={(open) => { if (!open) close() }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="sheet filter-sheet" onCloseAutoFocus={(event) => { event.preventDefault(); returnFocus() }}>
        <div className="sheet-head">
          <div><Dialog.Title>Фильтры</Dialog.Title><Dialog.Description>Цена, состояние, метки и порядок выдачи</Dialog.Description></div>
          <Dialog.Close asChild><button type="button" className="icon-btn" aria-label="Закрыть"><X size={20} /></button></Dialog.Close>
        </div>
        <form onSubmit={(event) => { event.preventDefault(); if (!invalid && !scoreInvalid) apply(values) }}>
          <div className="sheet-scroll filter-fields">
            <fieldset>
              <legend>Цена, ₸</legend>
              <div className="field-grid">
                <label className="field"><span>От</span><input className="input" inputMode="numeric" maxLength={12} value={values.min}
                  onChange={(event) => setValues({ ...values, min: event.target.value.replace(/\D/g, "") })} placeholder="Любая" /></label>
                <label className="field"><span>До</span><input className="input" inputMode="numeric" maxLength={12} value={values.max}
                  onChange={(event) => setValues({ ...values, max: event.target.value.replace(/\D/g, "") })} placeholder="Любая" /></label>
              </div>
              {invalid && <p className="form-error" role="alert">Цена «от» должна быть меньше или равна цене «до».</p>}
            </fieldset>
            <fieldset>
              <legend>Характеристики</legend>
              <div className="field-grid">
                <label className="field"><span>Состояние</span>
                  <select className="input" value={values.condition} onChange={(event) => setValues({ ...values, condition: event.target.value })}>
                    <option value="">Любое</option>
                    <option value="new">Новый</option>
                    <option value="used">Б/у</option>
                  </select>
                </label>
                <label className="field"><span>Оценка от</span><input className="input" inputMode="numeric" maxLength={2} value={values.minScore}
                  onChange={(event) => setValues({ ...values, minScore: event.target.value.replace(/\D/g, "") })} placeholder="Любая" /></label>
              </div>
              <div className="sort-options">
                <label className="sort-option"><input type="checkbox" checked={values.hasMedian} onChange={(event) => setValues({ ...values, hasMedian: event.target.checked })} />Есть медиана</label>
                <label className="sort-option"><input type="checkbox" checked={values.discountMin === "10"} onChange={(event) => setValues({ ...values, discountMin: event.target.checked ? "10" : "" })} />Ниже рынка на 10%+</label>
                <label className="sort-option"><input type="checkbox" checked={values.discountMin === "20"} onChange={(event) => setValues({ ...values, discountMin: event.target.checked ? "20" : "" })} />Ниже рынка на 20%+</label>
                <label className="sort-option"><input type="checkbox" checked={values.priceDrop} onChange={(event) => setValues({ ...values, priceDrop: event.target.checked })} />Цена снижена</label>
                <label className="sort-option"><input type="checkbox" checked={values.onlyNew} onChange={(event) => setValues({ ...values, onlyNew: event.target.checked })} />Новые за 48 часов</label>
              </div>
              {scoreInvalid && <p className="form-error" role="alert">Порог оценки должен быть от 1 до 10.</p>}
            </fieldset>
            <fieldset>
              <legend>Сортировка</legend>
              {sortOptions.map(([id, label]) => <label key={id} className="sort-option"><input type="radio" name="sort" value={id} checked={values.sort === id}
                onChange={() => setValues({ ...values, sort: id })} />{label}</label>)}
            </fieldset>
          </div>
          <div className="sheet-footer filter-actions">
            <button type="button" className="btn btn-outline" onClick={() => apply(defaultResultFilters)}>Сбросить</button>
            <button type="submit" className="btn btn-primary" disabled={invalid || scoreInvalid}>Применить</button>
          </div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
