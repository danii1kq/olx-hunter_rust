import { defineConfig } from "@playwright/test"

export default defineConfig({
  testDir: "./tests",
  workers: 2,
  retries: 0,
  use: {
    baseURL: "http://127.0.0.1:4187",
    locale: "ru-RU",
    timezoneId: "Asia/Almaty",
    viewport: { width: 375, height: 812 },
    hasTouch: true,
    isMobile: true,
    reducedMotion: "reduce",
    trace: "retain-on-failure",
  },
  projects: [
    { name: "chromium", use: { browserName: "chromium" } },
    { name: "webkit", use: { browserName: "webkit" } },
  ],
  webServer: {
    command: "npm run preview -- --host 127.0.0.1 --port 4187 --strictPort",
    url: "http://127.0.0.1:4187",
  },
})
