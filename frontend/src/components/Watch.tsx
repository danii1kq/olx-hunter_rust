import * as Dialog from "@radix-ui/react-dialog"
import { ChevronRight, Clock3, LoaderCircle, Radar, Search, Square, X } from "lucide-react"
import { clock, phaseLabel } from "../lib/format"
import type { useMonitor } from "../hooks/useMonitor"

type Monitor = ReturnType<typeof useMonitor>
export function WatchBar({ monitor: m, start, open }: {
  monitor: Monitor; start: (watch: boolean) => void; open: (target: HTMLElement) => void
}) {
  const { watch, watching, job, command, running } = m
  if (watching || command === "stop") {
    const next = clock(watch?.next_cycle_at)
    const failed = !!(watch?.last_error || m.statusIssue)
    return <button className={"watch-bar" + (failed ? " has-error" : "")} onClick={e => open(e.currentTarget)}>
      <span className="watch-dot" />
      <strong>{command === "stop" ? "Останавливаем…" : failed ? "Проблема с проверкой" : "Следим"}</strong>
      <span>{failed ? "Подробнее" : next && job.phase === "watching" ? "Следующая проверка в " + next :
        job.phase === "watching" ? "Наблюдение активно" : phaseLabel(job.phase)}</span>
      <ChevronRight size={17} />
    </button>
  }
  if (running || command) return <div role="status" className="progress">
    <LoaderCircle size={18} className="spin" />{command ? "Запускаем…" : phaseLabel(job.phase)}
    {!!job.run?.saved && <span>Найдено {job.run.saved}</span>}
  </div>
  return <div className="start-actions">
    <button className="btn btn-primary" onClick={() => start(false)}><Search size={18} /> Найти</button>
    <button className="btn btn-outline" onClick={() => start(true)}><Radar size={18} /> Следить</button>
  </div>
}

export function WatchPanel({ monitor: m, close, stop, edit, returnFocus }: {
  monitor: Monitor; close: () => void; stop: () => void; edit: () => void; returnFocus: () => void
}) {
  const state = m.watch
  const format = (date?: string | null) => date ? new Date(date).toLocaleString("ru-RU", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" }) : "Пока неизвестно"
  return <Dialog.Root open onOpenChange={opened => { if (!opened) close() }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="sheet" onCloseAutoFocus={e => { e.preventDefault(); returnFocus() }}>
        <div className="sheet-head">
          <div><Dialog.Title>Наблюдение</Dialog.Title>
            <Dialog.Description>{state?.profile?.query ?? m.job.run?.profile.query ?? "Текущий поиск"}</Dialog.Description></div>
          <Dialog.Close asChild><button className="icon-btn" aria-label="Закрыть"><X size={20} /></button></Dialog.Close>
        </div>
        <div className="sheet-scroll watch-info">
          <h3><Clock3 size={18} /> {phaseLabel(m.job.phase)}</h3>
          <dl className="facts">
            <div><dt>Последняя успешная</dt><dd>{format(state?.last_success_at)}</dd></div>
            <div><dt>Следующая проверка</dt><dd>{format(state?.next_cycle_at)}</dd></div>
            {state?.interval_seconds && <div><dt>Интервал</dt><dd>{state.interval_seconds % 60 === 0 ? state.interval_seconds / 60 + " мин" : state.interval_seconds + " с"}</dd></div>}
            {state?.last_status && <div><dt>Последний цикл</dt><dd>{phaseLabel(state.last_status)}</dd></div>}
          </dl>
          {state?.last_error && <p role="alert" className="form-error">{state.last_error}</p>}
        </div>
        <div className="sheet-footer">
          <button className="btn btn-primary" onClick={edit} disabled={!!m.command}>Изменить поиск</button>
          <button className="btn btn-ghost destructive" disabled={!!m.command || !m.watching} onClick={stop}>
            <Square size={15} />{m.command === "stop" ? "Останавливаем…" : "Остановить наблюдение"}</button>
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>
}
