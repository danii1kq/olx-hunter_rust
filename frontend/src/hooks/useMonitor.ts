import { useCallback, useEffect, useRef, useState } from "react"
import type { Job, OwnerStats, Run, WatchState } from "../types"
import { ApiError, type Request } from "./useSession"

const active = new Set(["queued", "starting", "searching", "analyzing", "watching"])
const idle: Job = { phase: "idle", run_id: null, run: null, processed: 0, error: null, watch: false }

export function useMonitor(request: Request, token?: string) {
  const [job, setJob] = useState<Job>(idle)
  const [watch, setWatch] = useState<WatchState | null>(null)
  const [statusIssue, setStatusIssue] = useState(false)
  const [historyIssue, setHistoryIssue] = useState(false)
  const [runs, setRuns] = useState<Run[]>([])
  const [owner, setOwner] = useState<OwnerStats | null>(null)
  const [loading, setLoading] = useState(true)
  const [visible, setVisible] = useState(!document.hidden)
  const [tick, setTick] = useState(0)
  const [command, setCommand] = useState("")
  const locked = useRef(false)
  const running = active.has(job.phase)
  const watching = !!(job.watch || watch?.active)
  const refresh = useCallback(() => setTick(n => n + 1), [])

  useEffect(() => {
    function change() {
      setVisible(!document.hidden)
      if (!document.hidden) refresh()
    }
    document.addEventListener("visibilitychange", change)
    return () => document.removeEventListener("visibilitychange", change)
  }, [refresh])

  useEffect(() => {
    if (!token || !visible || command) return
    const controller = new AbortController()
    const { signal } = controller
    let timer: number
    async function poll() {
      if (signal.aborted || document.hidden) return
      const [scan, state] = await Promise.allSettled([
        request<Job>("/api/scans/current", token!, { signal }),
        request<WatchState>("/api/watch", token!, { signal }),
      ])
      if (signal.aborted) return
      const failed = scan.status === "rejected" || state.status === "rejected"
      setStatusIssue(failed)
      if (scan.status === "fulfilled") setJob(scan.value)
      if (state.status === "fulfilled") setWatch(state.value)
      if (failed || (state.status === "fulfilled" && state.value.active) ||
        (scan.status === "fulfilled" && active.has(scan.value.phase))) {
        timer = window.setTimeout(poll, failed || (scan.status === "fulfilled" && scan.value.phase === "watching") ? 5000 : 2000)
      }
    }
    void poll()
    return () => { controller.abort(); window.clearTimeout(timer) }
  }, [request, token, visible, tick, command])

  const historyPhase = running ? "active" : job.phase
  useEffect(() => {
    if (!token || !visible) return
    const controller = new AbortController()
    const { signal } = controller
    request<Run[]>("/api/runs", token, { signal })
      .then(value => { if (!signal.aborted) { setRuns(value); setHistoryIssue(false) } })
      .catch(() => { if (!signal.aborted) setHistoryIssue(true) })
      .finally(() => { if (!signal.aborted) setLoading(false) })
    request<OwnerStats>("/api/stats", token, { signal })
      .then(value => { if (!signal.aborted) setOwner(value) })
      .catch(() => { /* Optional summary */ })
    return () => controller.abort()
  }, [request, token, visible, tick, job.run_id, historyPhase])

  async function stop() {
    const timeout = AbortSignal.timeout(15000)
    try {
      await request("/api/watch/stop", token!, { method: "POST", signal: timeout })
    } catch (error) {
      if (!(error instanceof ApiError && error.status === 409)) throw error
    }
    // A successful stop only acknowledges cancellation. Both the worker
    // and its persistent watch must be idle before scheduling another job.
    while (!timeout.aborted) {
      const [current, state] = await Promise.all([
        request<Job>("/api/scans/current", token!, { signal: timeout }),
        request<WatchState>("/api/watch", token!, { signal: timeout }),
      ])
      setJob(current)
      setWatch(state)
      if (!active.has(current.phase) && !current.watch && !state.active && !state.running) return
      await new Promise(resolve => setTimeout(resolve, 350))
    }
    throw new Error("Остановка ещё не подтверждена. Проверьте статус наблюдения.")
  }

  async function execute(action: "scan" | "watch" | "restart" | "stop" | "resume", run?: Run, retry = false) {
    if (!token || locked.current) throw new Error("Дождитесь завершения предыдущего действия.")
    locked.current = true
    setCommand(action)
    try {
      if (action === "stop" || action === "restart") await stop()
      if (action === "stop") return
      const observe = action === "watch" || action === "restart"
      const path = run ? "/api/runs/" + run.id + "/resume-analysis" : observe ? "/api/watch" : "/api/scans"
      await request(path, token, { method: "POST", body: JSON.stringify(run ? { retry_failed: retry } : {}) })
      setJob({ ...idle, phase: "queued", watch: observe, run: run ?? null, run_id: run?.id ?? null })
    } catch (error) {
      if (error instanceof ApiError) throw error
      throw new Error("Не удалось подтвердить действие. Проверьте подключение и статус поиска.")
    } finally {
      setCommand("")
      locked.current = false
      refresh()
    }
  }

  const latest = (job.run?.id ?? 0) >= (runs[0]?.id ?? 0) ? job.run : runs[0]
  return { job, watch, running, watching, busy: !!command || running || watching, command, visible, tick,
    loading, historyIssue, statusIssue, runs, owner, latest, execute, refresh }
}
