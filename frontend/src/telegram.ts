type TelegramWebApp = {
  initData?: string
  colorScheme?: string
  themeParams?: {
    bg_color?: string
    text_color?: string
    hint_color?: string
    link_color?: string
    button_color?: string
    button_text_color?: string
    secondary_bg_color?: string
  }
  ready?: () => void
  expand?: () => void
  setHeaderColor?: (color: string) => void
  setBackgroundColor?: (color: string) => void
  setBottomBarColor?: (color: string) => void
  onEvent?: (event: string, handler: () => void) => void
  offEvent?: (event: string, handler: () => void) => void
  safeAreaInset?: { top?: number; bottom?: number; left?: number; right?: number }
  contentSafeAreaInset?: { top?: number; bottom?: number; left?: number; right?: number }
  BackButton?: {
    show?: () => void
    hide?: () => void
    onClick?: (handler: () => void) => void
    offClick?: (handler: () => void) => void
  }
  MainButton?: {
    setText?: (text: string) => void
    show?: () => void
    hide?: () => void
    onClick?: (handler: () => void) => void
    offClick?: (handler: () => void) => void
  }
  [key: string]: unknown
}

declare global {
  interface Window {
    Telegram?: { WebApp?: TelegramWebApp }
  }
}

export function telegramWebApp(): TelegramWebApp | null {
  return window.Telegram?.WebApp ?? null
}

export function telegramInitData(): string | null {
  const data = telegramWebApp()?.initData
  return data && data.length > 0 ? data : null
}

export function isTelegramMiniApp(): boolean {
  return telegramInitData() !== null
}

/** Applies Telegram theme params as CSS variables (with own fallbacks). */
export function applyThemeVars(): void {
  const webApp = telegramWebApp()
  const params = webApp?.themeParams
  if (!webApp || !params) return
  const root = document.documentElement.style
  const set = (name: string, value?: string) => {
    if (value) root.setProperty(name, value)
  }
  set("--tg-bg", params.bg_color)
  set("--tg-text", params.text_color)
  set("--tg-hint", params.hint_color)
  set("--tg-link", params.link_color)
  set("--tg-button", params.button_color)
  set("--tg-button-text", params.button_text_color)
  set("--tg-secondary-bg", params.secondary_bg_color)
  if (params.bg_color) {
    try {
      webApp.setHeaderColor?.(params.bg_color)
      webApp.setBackgroundColor?.(params.bg_color)
      webApp.setBottomBarColor?.(params.secondary_bg_color ?? params.bg_color)
    } catch {
      // Older Telegram clients do not expose every color method.
    }
  }
}

/** Applies Telegram theme/expansion as early as possible. */
export function initTelegram(): void {
  const webApp = telegramWebApp()
  if (!webApp) return
  try {
    webApp.ready?.()
    webApp.expand?.()
    applyThemeVars()
    if (webApp.colorScheme === "light" || webApp.colorScheme === "dark") {
      document.documentElement.dataset.theme = webApp.colorScheme
    }
    if (webApp.themeParams?.bg_color) {
      webApp.setHeaderColor?.(webApp.themeParams.bg_color)
    }
  } catch {
    // A browser without full Mini App support keeps the regular theme.
  }
}

export function telegramMainButton() {
  return telegramWebApp()?.MainButton ?? null
}

export function telegramBackButton() {
  return telegramWebApp()?.BackButton ?? null
}

export function applySafeAreas(): void {
  const webApp = telegramWebApp()
  if (!webApp) return
  const root = document.documentElement.style
  const content = webApp.contentSafeAreaInset ?? webApp.safeAreaInset
  root.setProperty("--tg-content-top", `${content?.top ?? 0}px`)
  root.setProperty("--tg-safe-bottom", `${webApp.safeAreaInset?.bottom ?? 0}px`)
}

/** Subscribes to theme and safe-area changes; returns an unsubscribe fn. */
export function watchTelegramChrome(onTheme: () => void): () => void {
  const webApp = telegramWebApp()
  if (!webApp?.onEvent) return () => {}
  const themed = () => {
    applyThemeVars()
    onTheme()
  }
  const events: Array<[string, () => void]> = [
    ["themeChanged", themed],
    ["safeAreaChanged", applySafeAreas],
    ["contentSafeAreaChanged", applySafeAreas],
    ["viewportChanged", applySafeAreas],
  ]
  applySafeAreas()
  for (const [event, handler] of events) webApp.onEvent(event, handler)
  return () => {
    for (const [event, handler] of events) webApp.offEvent?.(event, handler)
  }
}
