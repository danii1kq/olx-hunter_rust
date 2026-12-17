import * as Dialog from "@radix-ui/react-dialog"
import { Check, ChevronRight, LoaderCircle, MapPin, Search, SlidersHorizontal, X } from "lucide-react"
import { useState } from "react"
import { defaultPetFilters, type PetFilters } from "../types"

// Almaty skyline and a cat on a windowsill. Kept inline for the two Telegram themes.
function WindowCat() {
  return <svg className="pet-art" viewBox="0 0 320 155" aria-hidden="true" fill="none">
    <defs><clipPath id="window"><path d="M33 143V91C33 39 95 5 159 5s125 34 125 86v52Z" /></clipPath></defs>
    <g clipPath="url(#window)">
      <path fill="var(--tint)" d="M22 0h280v145H22z" />
      <circle fill="#ffbf62" cx="218" cy="52" r="27" />
      <path fill="#adc7f8" d="m14 109 60-55 22 17 49-41 59 61 32-22 67 42v39H14Z" />
      <path fill="#f6faff" d="m112 58 33-28 33 34-22-11-6 8-14-12-9 9 4-11ZM51 75l23-21 21 17-18-6-5 9-6-7Z"/>
      <path fill="#668fe3" d="m27 111 64-32 33 19 31-22 59 31 60-23 32 26v36H27Z"/>
      <path fill="#395aa8" d="M29 110h29V96h16v9h12v-4h17v15h72v-6h33V97h19v15h16V99h20v11h31v38H29Z"/>
      <path stroke="#395aa8" strokeWidth="2" d="M252 105V43m-3 56 3-34 4 34m-8-33h8m-7 5h6"/>
    </g>
    <path stroke="#173567" strokeWidth="3" d="M13 143h295" strokeLinecap="round"/>
    <path fill="#142c5b" d="M80 141q-4-14 14-19-17-17-11-38l-3-43q-1-7 6-3l31 18q20-6 37-1l27-21q6-4 6 3l-3 45q13 29-9 44l15 16Z"/>
    <path fill="#fff6ed" d="M102 142q6-18 17-27 11-9 14-29 4 22 16 29 16 11 17 27"/>
    <path fill="#ffaf94" d="m88 49 18 12-15 9Zm89-3-15 13 15 8Z"/>
    {[109,157].map(x=><g key={x}><ellipse cx={x} cy="86" rx="11" ry="12" fill="#ffce6e"/><ellipse cx={x+2} cy="84" rx="6" ry="9" fill="#122441"/><circle cx={x+4} cy="80" r="2.6" fill="white"/></g>)}
    <path fill="#f68e81" d="M127 99q6-3 12 0l-6 6Z" />
    <path stroke="#132d56" strokeWidth="2" d="M133 104q-5 7-10 2m10-2q5 7 10 2" />
    <g stroke="#fff6ed" strokeWidth="2" strokeLinecap="round"><path d="m98 104-34-5m35 12-33 6m104-13 36-6m-36 13 32 5"/></g>
    <g fill="#fff6ed" stroke="#142c5b" strokeWidth="2.5" strokeLinecap="round">
      {[100,170].map(x=><path key={x} transform={"translate("+x+" 0)"} d="M-16 141c0-19 32-19 32 0 0 13-32 13-32 0Zm11 7v-7m10 7v-7"/>)}
    </g>
  </svg>
}

const choices = {
  age_group: [["", "Любой"], ["kitten", "До года"], ["adult", "1-8 лет"], ["senior", "Старше 8"]],
  sex: [["", "Любой"], ["female", "Девочка"], ["male", "Мальчик"]],
} as const

export function preferences(f: PetFilters) {
  return [
    f.age_group && choices.age_group.find(([k]) => k === f.age_group)?.[1],
    f.sex && choices.sex.find(([k]) => k === f.sex)?.[1],
    f.breed, f.require_litter_trained && "Знают лоток", f.require_neutered && "Стерилизация",
    f.require_vaccinated && "Прививки", f.include_suburbs && "С пригородами",
    "За " + f.max_age_days + " дней",
  ].filter(Boolean).join(" · ")
}

export function PetStart({ filters, edit, search, busy }: {
  filters: PetFilters; edit: () => void; search: () => void; busy: boolean
}) {
  return <section className="pet-start">
    <WindowCat />
    <h2>{busy ? "Ищем кошек в Алматы" : "Кошки в добрые руки"}</h2>
    <p>{busy ? "Проверяем условия отдачи и убираем дубликаты из двух разделов OLX." :
      "Соберём бесплатные объявления с OLX и проверим, что хозяева пишут про лоток."}</p>
    <div className="pet-where"><MapPin size={20} /><span>Алматы</span><small>{filters.include_suburbs ? "И пригороды" : "Только город"}</small></div>
    <button className="pet-custom" onClick={edit} disabled={busy}>
      <SlidersHorizontal size={20} /><span>Настроить поиск<small>{preferences(filters)}</small></span><ChevronRight size={19} />
    </button>
    <button className="btn btn-primary" disabled={busy} onClick={search}>
      {busy ? <LoaderCircle className="spin" size={20}/> : <Search size={20}/>}{busy ? "Ищем на OLX…" : "Найти кошек"}
    </button>
    <small>Разовый поиск без уведомлений</small>
  </section>
}

export function PetFiltersSheet({ filters, apply, close }: {
  filters: PetFilters; apply: (f: PetFilters) => void; close: () => void
}) {
  const [draft, set] = useState(filters)
  return <Dialog.Root open onOpenChange={open => { if (!open) close() }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="sheet pet-options">
        <div className="sheet-head">
          <div><Dialog.Title>Кого ищем?</Dialog.Title><Dialog.Description>Бесплатно в Алматы</Dialog.Description></div>
          <Dialog.Close className="icon-btn" aria-label="Закрыть фильтры"><X /></Dialog.Close>
        </div>
        <div className="sheet-scroll settings-fields">
          {(["age_group", "sex"] as const).map(key => <fieldset key={key}>
            <legend>{key === "sex" ? "Пол" : "Возраст"}</legend>
            <div>{choices[key].map(([value, label]) => <button key={value} aria-pressed={(draft[key] ?? "") === value}
              onClick={() => set({ ...draft, [key]: value || null })}>{label}</button>)}</div>
          </fieldset>)}
          <div className="field-grid">
            <label className="field"><span>Порода</span><input className="input" maxLength={48} placeholder="Любая" value={draft.breed ?? ""}
              onChange={e => set({ ...draft, breed: e.target.value || null })} /></label>
            <label className="field"><span>Опубликованы</span><select className="input" value={draft.max_age_days}
              onChange={e => set({ ...draft, max_age_days: Number(e.target.value) })}>
              {[7, 14, 30].map(n => <option value={n} key={n}>За {n} дней</option>)}
            </select></label>
          </div>
          <div>{([
            ["require_litter_trained", "Приучены к лотку"],
            ["require_neutered", "Только стерилизованные"],
            ["require_vaccinated", "Только привитые"],
            ["include_suburbs", "Включить пригороды Алматы"],
          ] as const).map(([key, label]) => <button key={key} role="switch" aria-checked={draft[key]}
            onClick={() => set({ ...draft, [key]: !draft[key] })}>{label}<span><Check size={12} /></span></button>)}</div>
          {draft.require_litter_trained && <p className="form-hint">Если про лоток ничего не сказано, объявление попадёт во вкладку «Уточнить».</p>}
        </div>
        <div className="sheet-footer">
          <button className="btn btn-ghost" onClick={() => set(defaultPetFilters)}>Сбросить</button>
          <button className="btn btn-primary" onClick={() => apply({ ...draft, breed: draft.breed?.trim() || null })}>Найти кошек</button>
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
