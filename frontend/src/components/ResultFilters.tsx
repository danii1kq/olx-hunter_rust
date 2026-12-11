import * as Dialog from "@radix-ui/react-dialog"
import { X } from "lucide-react"
import { useState } from "react"

export type ResultFilterValues = { min: string; max: string; sort: string }
const sortOptions = [["score", "По оценке"], ["price", "Сначала дешевле"], ["recent", "Сначала новые"]] as const

export function ResultFilters({ initial, apply, close, returnFocus }: {
  initial: ResultFilterValues
  apply: (values: ResultFilterValues) => void
  close: () => void
  returnFocus: () => void
}) {
  const [values, setValues] = useState(initial)
  const invalid = !!(values.min && values.max && Number(values.min) > Number(values.max))

  return <Dialog.Root open onOpenChange={(open) => { if (!open) close() }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="sheet filter-sheet" onCloseAutoFocus={(event) => { event.preventDefault(); returnFocus() }}>
        <div className="sheet-head">
          <div><Dialog.Title>Фильтры</Dialog.Title><Dialog.Description>Диапазон цены и порядок выдачи</Dialog.Description></div>
          <Dialog.Close asChild><button type="button" className="icon-btn" aria-label="Закрыть"><X size={20} /></button></Dialog.Close>
        </div>
        <form onSubmit={(event) => { event.preventDefault(); if (!invalid) apply(values) }}>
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
              <legend>Сортировка</legend>
              {sortOptions.map(([id, label]) => <label key={id} className="sort-option"><input type="radio" name="sort" value={id} checked={values.sort === id}
                onChange={() => setValues({ ...values, sort: id })} />{label}</label>)}
            </fieldset>
          </div>
          <div className="sheet-footer filter-actions">
            <button type="button" className="btn btn-outline" onClick={() => apply({ min: "", max: "", sort: "score" })}>Сбросить</button>
            <button type="submit" className="btn btn-primary" disabled={invalid}>Применить</button>
          </div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
