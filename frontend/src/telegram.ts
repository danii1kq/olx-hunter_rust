type TelegramWebApp = {
  initData?: string
  colorScheme?: string
  themeParams?: { bg_color?: string }
  ready?: () => void
  expand?: () => void
  setHeaderColor?: (color: string) => void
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
