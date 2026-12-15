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
  HapticFeedback?: { selectionChanged?: () => void }
  ready?: () => void
  expand?: () => void
  openLink?: (url: string) => void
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

export function syncTelegramColors(): void {
  const webApp = telegramWebApp()
  if (!webApp?.initData) return
  const styles = getComputedStyle(document.documentElement)
  const background = styles.getPropertyValue("--bg").trim()
  const surface = styles.getPropertyValue("--surface").trim()
  try {
    webApp.setHeaderColor?.(surface)
    webApp.setBackgroundColor?.(background)
    webApp.setBottomBarColor?.(surface)
  } catch {
    // Older Telegram clients may restrict custom chrome colors.
  }
}

/** Applies Telegram theme/expansion as early as possible. */
export function initTelegram(): void {
  const webApp = telegramWebApp()
  if (!webApp?.initData) return
  try {
    webApp.ready?.()
    webApp.expand?.()
    syncTelegramColors()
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
  if (!webApp?.initData) return
  const root = document.documentElement.style
  for (const side of ["top", "right", "bottom", "left"] as const) {
    const device = webApp.safeAreaInset?.[side] ?? 0
    const chrome = webApp.contentSafeAreaInset?.[side] ?? 0
    root.setProperty(`--tg-inset-${side}`, `${device + chrome}px`)
  }
}

/** Subscribes to theme and safe-area changes; returns an unsubscribe fn. */
export function watchTelegramChrome(onTheme: () => void): () => void {
  const webApp = telegramWebApp()
  if (!webApp?.initData) return () => {}
  const events: Array<[string, () => void]> = [
    ["themeChanged", onTheme],
    ["safeAreaChanged", applySafeAreas],
    ["contentSafeAreaChanged", applySafeAreas],
    ["viewportChanged", applySafeAreas],
  ]
  applySafeAreas()
  for (const [event, handler] of events) webApp.onEvent?.(event, handler)
  return () => {
    for (const [event, handler] of events) webApp.offEvent?.(event, handler)
  }
}

export function selectionFeedback() {
  try {
    if (!window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      telegramWebApp()?.HapticFeedback?.selectionChanged?.()
    }
  } catch { /* Haptics are optional on older clients. */ }
}
