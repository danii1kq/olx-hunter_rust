type TelegramWebApp = {
  initData?: string
  colorScheme?: string
  themeParams?: { bg_color?: string }
  ready?: () => void
  expand?: () => void
  setHeaderColor?: (color: string) => void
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

/** Applies Telegram theme/expansion as early as possible. */
export function initTelegram(): void {
  const webApp = telegramWebApp()
  if (!webApp) return
  try {
    webApp.ready?.()
    webApp.expand?.()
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
  const events: Array<[string, () => void]> = [
    ["themeChanged", onTheme],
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
