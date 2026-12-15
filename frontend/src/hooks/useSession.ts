import { useCallback, useEffect, useRef, useState } from "react"
import { initTelegram, syncTelegramColors, telegramInitData, telegramMainButton, telegramWebApp, watchTelegramChrome } from "../telegram"
import type { Bootstrap, TelegramAuth } from "../types"

export class ApiError extends Error {
  constructor(message: string, readonly status: number) { super(message) }
}

async function api<T>(path: string, token: string, options: RequestInit = {}): Promise<T> {
  const response = await fetch(path, { ...options, headers: { ...(options.body ? { "Content-Type": "application/json" } : {}), ...(token ? { Authorization: `Bearer ${token}` } : {}), ...(options.method && options.method !== "GET" ? { "X-Local-Token": token } : {}), ...options.headers } })
  if (!response.ok) {
    const data = await response.json().catch(() => ({}))
    throw new ApiError(typeof data.detail === "string" ? data.detail : "Не удалось выполнить запрос", response.status)
  }
  return response.json() as Promise<T>
}

function preferredTheme() {
  const webApp = telegramWebApp()
  if (webApp?.initData && (webApp.colorScheme === "light" || webApp.colorScheme === "dark")) return webApp.colorScheme
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"
}

function savedTheme() {
  try {
    const saved = localStorage.getItem("olx-hunter-theme")
    return saved === "light" || saved === "dark" ? saved : null
  } catch {
    return null
  }
}

export type Request = typeof api

export function useSession() {
  const [boot, setBoot] = useState<Bootstrap | null>(null)
  const authRequest = useRef<Promise<TelegramAuth> | null>(null)
  const [bootAttempt, setBootAttempt] = useState(0)
  const [bootError, setBootError] = useState(false)
  const [sessionExpired, setSessionExpired] = useState(false)
  const [needsTelegram, setNeedsTelegram] = useState(false)
  const [authToken, setAuthToken] = useState<string | null>(null)
  const [tgUser, setTgUser] = useState<{ user_id: number; access: boolean; is_admin: boolean } | null>(null)
  const manualTheme = useRef(savedTheme())
  const [theme, setTheme] = useState(() => manualTheme.current ?? preferredTheme())

  const request = useCallback(async <T,>(path: string, token: string, options?: RequestInit) => {
    try {
      return await api<T>(path, token, options)
    } catch (error) {
      if (token && error instanceof ApiError && error.status === 401 && !options?.signal?.aborted) {
        setSessionExpired(true)
      }
      throw error
    }
  }, [])

  useEffect(() => {
    document.documentElement.dataset.theme = theme
    syncTelegramColors()
  }, [theme])

  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)")
    const handler = () => { if (!manualTheme.current) setTheme(preferredTheme()) }
    media.addEventListener("change", handler)
    return () => media.removeEventListener("change", handler)
  }, [])

  useEffect(() => {
    const viewport = window.visualViewport
    if (!viewport) return
    const root = document.documentElement
    const resize = () => {
      const obscured = Math.max(0, window.innerHeight - viewport.height - viewport.offsetTop)
      const keyboard = viewport.scale === 1 && obscured > 100
      root.style.setProperty("--keyboard", keyboard ? obscured + "px" : "0px")
      root.toggleAttribute("data-keyboard", keyboard)
    }
    viewport.addEventListener("resize", resize)
    viewport.addEventListener("scroll", resize)
    return () => {
      viewport.removeEventListener("resize", resize)
      viewport.removeEventListener("scroll", resize)
    }
  }, [])

  function toggleTheme() {
    const next = theme === "dark" ? "light" : "dark"
    manualTheme.current = next
    try { localStorage.setItem("olx-hunter-theme", next) } catch { /* Theme remains set for this session. */ }
    setTheme(next)
  }

  useEffect(() => {
    let cancelled = false
    async function load() {
      initTelegram()
      const initData = telegramInitData()
      try {
        let bearer = ""
        if (initData) {
          authRequest.current ??= api<TelegramAuth>("/api/telegram/auth", "", {
            method: "POST",
            body: JSON.stringify({ init_data: initData }),
          }).catch((error: unknown) => {
            authRequest.current = null
            throw error
          })
          const auth = await authRequest.current
          if (cancelled) return
          setTgUser({ user_id: auth.user_id, access: auth.access, is_admin: auth.is_admin })
          if (!auth.access) return
          bearer = auth.token
        }
        const value = await api<Bootstrap>("/api/bootstrap", bearer)
        if (cancelled) return
        if (bearer) setAuthToken(bearer)
        setBoot(value)
      } catch (error) {
        if (cancelled) return
        if (error instanceof ApiError && error.status === 401) {
          if (initData) setSessionExpired(true)
          else setNeedsTelegram(true)
        } else {
          setBootError(true)
        }
      }
    }
    void load()
    return () => { cancelled = true }
  }, [bootAttempt])

  const token = sessionExpired || (tgUser && !tgUser.access) ? undefined : (authToken ?? boot?.token)

  useEffect(() => watchTelegramChrome(() => {
    if (!manualTheme.current) setTheme(preferredTheme())
  }), [])

  useEffect(() => { telegramMainButton()?.hide?.() }, [])
  return { boot, setBoot, token, tgUser, request, theme, toggleTheme, sessionExpired, needsTelegram, bootError,
    retryBoot() { setBootError(false); setBootAttempt(value => value + 1) } }
}
