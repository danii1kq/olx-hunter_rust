import { expect, test } from "@playwright/test"
import { back, openHunter } from "./fixture"

for (const [width, height] of [[320, 640], [375, 812], [390, 844], [430, 932], [1280, 860]]) {
  for (const theme of ["light", "dark"] as const) {
    test(theme + " · " + width + " · читаемый каталог и карточка", async ({ page }) => {
      await page.setViewportSize({ width, height })
      const state = await openHunter(page, { theme })
      await expect(page.locator("html")).toHaveAttribute("data-theme", theme)
      await expect(page.locator(".watch-bar")).toContainText("Следим")
      await expect(page.locator(".card-main")).toHaveCount(24)
      await page.evaluate(() => document.fonts.ready)
      const metrics = await page.evaluate(() => {
        const nav = document.querySelector("nav")!.getBoundingClientRect().top
        const cards = [...document.querySelectorAll(".card")].map(el => el.getBoundingClientRect())
        return {
          visible: cards.filter(rect => rect.bottom <= nav).length,
          overflow: document.documentElement.scrollWidth > innerWidth,
          price: document.querySelector(".card-price")!.getBoundingClientRect().bottom,
          small: [...document.querySelectorAll("button")].filter(el => {
            const rect = el.getBoundingClientRect()
            return rect.width && (rect.height < 44 || rect.width < 44)
          }).map(el => el.className),
        }
      })
      expect(metrics.overflow).toBe(false)
      expect(metrics.price).toBeLessThan(400)
      expect(metrics.small).toEqual([])
      if (width >= 375 && width < 960) expect(metrics.visible).toBeGreaterThanOrEqual(3)
      await page.locator(".card-main").first().click()
      await expect(page.locator(".risk")).toBeInViewport()
      await expect(page.locator(".detail-actions")).toBeInViewport()
      await expect(page.locator(".ruler")).toBeVisible()
      if (width >= 960) {
        await expect(page.locator(".detail-pane")).toBeVisible()
        await page.locator(".card-main").nth(1).click()
        await expect(page.locator(".market-warning")).toBeVisible()
        await expect(page.locator(".ruler")).toHaveCount(0)
      }
      expect(state.errors).toEqual([])
    })
  }
}

test("профиль на будущее и безопасный перезапуск", async ({ page }) => {
  const state = await openHunter(page, { saved: "Другой запрос" })
  await expect(page.locator(".watch-bar")).toBeVisible()
  await expect(page.locator("h1")).toHaveText("ThinkPad T14")
  await page.locator(".profile-card").click()
  await page.getByText("Телефон", { exact: true }).click()
  await expect(page.getByLabel("Что ищем?")).toHaveValue("iPhone 15")
  await page.getByText("Сохранить на будущее").click()
  await expect(page.locator(".sheet")).toHaveCount(0)
  expect(state.commands).toEqual(["settings"])
  await expect(page.locator("h1")).toHaveText("ThinkPad T14")
  await page.getByLabel("Настройки поиска", { exact: true }).first().click()
  await page.getByText("Применить и перезапустить").click()
  await expect(page.locator(".sheet")).toHaveCount(0)
  await expect(page.locator("h1")).toHaveText("iPhone 15")
  expect(state.commands).toEqual(["settings", "settings", "watch/stop", "watch"])
  expect(state.errors).toEqual([])
})

test("ошибка остановки не запускает второй поиск", async ({ page }) => {
  const state = await openHunter(page, { stopFails: true })
  await expect(page.locator(".watch-bar")).toBeVisible()
  await page.getByLabel("Настройки поиска", { exact: true }).click()
  await page.getByText("Применить и перезапустить").click()
  await expect(page.locator(".form-error")).toContainText("Перезапуск не подтверждён")
  expect(state.commands).toEqual(["settings", "watch/stop"])
})

test("избранное, фильтры и позиция после возврата из истории", async ({ page }) => {
  const state = await openHunter(page)
  await page.locator(".card .fav-btn").first().click()
  await expect(page.locator(".card .fav-btn").first()).toHaveAttribute("aria-pressed", "true")
  await page.getByLabel("Фильтры и сортировка").click()
  await page.getByText("Цена снижена").click()
  await page.getByRole("button", { name: "Применить" }).click()
  await expect(page.locator(".card-title").nth(1)).toContainText("Gen 3,")
  await page.getByText("Показать ещё").click()
  await expect(page.locator(".card-main")).toHaveCount(28)
  await page.evaluate(() => window.scrollTo(0, 1000))
  await page.getByRole("button", { name: "Избранное", exact: true }).click()
  await expect(page.locator(".card-main")).toHaveCount(2)
  await page.getByText("История", { exact: true }).click()
  await page.locator(".history-open").click()
  await expect(page.getByText("Отправить CSV в чат")).toBeVisible()
  await back(page)
  await expect(page.locator(".history-open")).toBeVisible()
  await back(page)
  await expect(page.locator(".is-filtered")).toBeVisible()
  await expect(page.locator(".card-main")).toHaveCount(28)
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeCloseTo(1000, 0)
  expect(state.requests.some(url => url.searchParams.get("offset") === "24" && url.searchParams.has("price_drop"))).toBeTruthy()
  expect(state.errors).toEqual([])
})

test("первый вход, валидация, разовый поиск и наблюдение", async ({ page }) => {
  const state = await openHunter(page, { setup: false, active: false })
  await page.getByText("Настроить поиск").click()
  await expect(page.locator(".form-error")).toHaveText("Укажите, что хотите найти.")
  await page.getByLabel("Что ищем?").fill("ThinkPad T14")
  await page.getByLabel("Город", { exact: true }).fill("Алматы")
  await page.getByText("Настроить поиск").click()
  await page.getByText("Найти", { exact: true }).click()
  await page.getByText("Следить", { exact: true }).click()
  await page.locator(".watch-bar").click()
  await page.getByText("Остановить наблюдение").click()
  await expect(page.getByText("Следить", { exact: true })).toBeVisible()
  expect(state.commands).toEqual(["settings", "scans", "watch", "watch/stop"])
  expect(state.errors).toEqual([])
})

test("ошибки выдачи и истории цен, фото, переход на OLX и кнопка назад", async ({ page }) => {
  const state = await openHunter(page, { listFails: true, pricesFail: true })
  await page.getByText("Повторить", { exact: true }).click()
  await page.locator(".card-main").first().click()
  await page.getByText("История цены", { exact: true }).click()
  await page.getByText("Повторить", { exact: true }).click()
  await expect(page.locator(".price-chart")).toBeVisible()
  await page.getByLabel("Открыть фото на весь экран").click()
  await page.locator(".lightbox .photo-next").click()
  await expect(page.locator(".lightbox .counter")).toHaveText("2 / 2")
  await back(page)
  await expect(page.locator(".lightbox")).toHaveCount(0)
  await expect(page.locator(".detail-sheet")).toBeVisible()
  await page.getByText("Открыть на OLX").click()
  await expect(page.locator("body")).toHaveAttribute("data-link", state.items[0].listing.url)
  await back(page)
  await expect(page.locator(".detail-sheet")).toHaveCount(0)
  expect(state.errors).toEqual([])
})

test("поиск в результатах, сброс, локальный экспорт", async ({ page }) => {
  await openHunter(page, { active: false, local: true })
  await page.getByLabel("Поиск по результатам").click()
  await page.getByLabel("Найти в результатах").fill("нет такого")
  await page.getByText("Сбросить фильтры").click()
  await expect(page.locator(".card-main")).toHaveCount(24)
  await page.getByText("История", { exact: true }).click()
  await page.locator(".history-open").click()
  await expect(page.getByText("Скачать CSV")).toHaveAttribute("href", "/api/runs/41/export")
})

test("обновление цен не сдвигает список, скрытая вкладка не опрашивается", async ({ page }) => {
  await page.clock.install()
  const state = await openHunter(page)
  await expect(page.locator(".card-main")).toHaveCount(24)
  await page.evaluate(() => {
    window.scrollTo(0, 700)
    Object.defineProperty(document, "hidden", { value: true, configurable: true })
    document.dispatchEvent(new Event("visibilitychange"))
  })
  const calls = () => state.requests.filter(url => url.pathname.endsWith("/watch")).length
  const initial = calls()
  state.items[0].listing.price_kzt = 110000
  await page.clock.fastForward(6000)
  expect(calls()).toEqual(initial)
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { value: false, configurable: true })
    document.dispatchEvent(new Event("visibilitychange"))
  })
  await expect(page.getByRole("button", { name: "Есть обновления" })).toBeInViewport()
  await expect(page.locator(".card-price").first()).toHaveText("140 000 ₸")
  expect(await page.evaluate(() => window.scrollY)).toBeCloseTo(700, 0)
  await page.getByText("Есть обновления").click()
  await expect(page.locator(".card-price").first()).toHaveText("110 000 ₸")
  expect(await page.evaluate(() => window.scrollY)).toBe(0)
  expect(state.errors).toEqual([])
})

test("смена темы, доступ к администрированию, сохранение профиля", async ({ page }) => {
  const state = await openHunter(page, { admin: true })
  await page.getByLabel("Тёмная тема").click()
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark")
  await page.getByLabel("Настройки поиска", { exact: true }).click()
  await page.getByText("Администрирование", { exact: true }).click()
  await expect(page.getByText("Статистика сервиса")).toBeVisible()
  await back(page)
  await page.getByText("Мои поиски", { exact: true }).click()
  await page.getByLabel("Название профиля").fill("Для учёбы")
  await page.getByText("Сохранить профиль", { exact: true }).click()
  await expect(page.getByText("Профиль «Для учёбы» сохранён.")).toBeVisible()
  expect(state.commands).toEqual(["profiles"])
  expect(state.errors).toEqual([])
})

test("фотографии листаются свайпом, вопросы можно скопировать", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { value: {
      writeText: async (text: string) => { document.body.dataset.copied = text },
    } })
  })
  await openHunter(page)
  await page.locator(".card-main").first().click()
  await page.locator(".gallery").evaluate(el => {
    for (const [type, x] of [["touchstart", 250], ["touchend", 48]] as const) {
      const touch = { clientX: x, clientY: 110 }
      const event = new Event(type, { bubbles: true })
      Object.assign(event, { touches: type === "touchstart" ? [touch] : [], changedTouches: [touch] })
      el.dispatchEvent(event)
    }
  })
  await expect(page.locator(".counter")).toHaveText("2 / 2")
  await page.getByText("Спросить у продавца").click()
  await page.getByText("Скопировать вопросы").click()
  await expect(page.locator("body")).toHaveAttribute("data-copied", "Сколько держит батарея?")
})

test("рыночные аналоги, причины исключения и обновление данных", async ({ page }) => {
  const state = await openHunter(page)
  await page.locator(".card-main").first().click()
  await expect(page.getByText("Рыночная стоимость")).toBeVisible()
  await expect(page.locator(".market-labels")).toContainText("168 000 ₸")
  await expect(page.locator(".market-recognition")).toContainText("Ноутбук")
  await expect(page.locator(".market-recognition")).toContainText("достоверность распознавания 95%")
  await page.getByText("Точные аналоги (2)").click()
  await expect(page.locator(".market-samples .analogs li")).toHaveCount(2)
  await page.getByText("Похожие товары (1) - не входят в медиану").click()
  await expect(page.locator(".market-similar")).toContainText("накопитель: 512 ГБ")
  await expect(page.locator(".market-similar")).toContainText("185 000 ₸")
  await page.getByText("Сумма ориентиров по компонентам: 205 000 ₸").click()
  await expect(page.locator(".market-component-estimate")).toContainText("Процессор")
  await page.getByText("Исключённые объявления: 2").click()
  await expect(page.getByText("выброс по цене")).toBeVisible()
  await page.getByText("Как рассчитана цена").click()
  await expect(page.locator(".market-method")).toContainText("надёжность выборки")
  await page.getByRole("button", { name: "Обновить", exact: true }).click()
  await expect(page.locator(".market-notice")).toContainText("обновлены")
  await expect(page.locator(".market-labels")).toContainText("165 000 ₸")
  expect(state.commands).toContain("listings/1/market/refresh")
  expect(state.errors).toEqual([])
})

test("устаревшая оценка не показывает числовой балл в списке и предупреждает об остановленном наблюдении", async ({ page }) => {
  const state = await openHunter(page, { watchFailed: true, active: false })
  await expect(page.locator(".card").nth(0).locator(".score")).toBeVisible()
  await expect(page.locator(".card").nth(2).locator(".score")).toHaveCount(0)
  await expect(page.locator(".watch-bar")).toContainText("Наблюдение остановлено из-за ошибки")
  await expect(page.locator(".watch-bar")).toContainText("database is locked")
  await page.locator(".watch-bar").click()
  await expect(page.getByText("Фоновое обновление рынка")).toBeVisible()
  await expect(page.getByText("Повтор после ошибки", { exact: false })).toBeVisible()
  await expect(page.getByText("Следующая попытка рынка")).toBeVisible()
  expect(state.errors).toEqual([])
})

test("недостаточно аналогов не показывает ложную медиану и объясняет выборки", async ({ page }) => {
  await openHunter(page)
  await page.locator(".card-main").nth(1).click()
  await expect(page.locator(".market-warning")).toBeVisible()
  await expect(page.locator(".market-warning")).toContainText("Надёжная медиана пока недоступна")
  await expect(page.locator(".market-warning")).toContainText("Алматы · 1 объявление")
  await expect(page.locator(".market-warning")).toContainText("Казахстан · 8 объявлений")
  await expect(page.locator(".ruler")).toHaveCount(0)
  expect(await page.locator(".market-warning").innerText()).not.toContain("72 000")
})

test("устаревшая оценка скрыта и пересчитывается по кнопке", async ({ page }) => {
  const state = await openHunter(page)
  await page.locator(".card-main").nth(2).click()
  await expect(page.getByText("Оценка устарела", { exact: true })).toBeVisible()
  await expect(page.locator(".stale-analysis")).toBeVisible()
  await expect(page.locator(".verdict")).not.toContainText("Подходит по характеристикам")
  await page.getByRole("button", { name: "Пересчитать оценку" }).click()
  await expect(page.getByText("Обновлённая оценка.")).toBeVisible()
  await page.getByText("Подробный разбор", { exact: true }).click()
  await expect(page.getByText("Детализация оценки")).toBeVisible()
  await expect(page.getByText("Выгодность цены")).toBeVisible()
  expect(state.commands).toContain("listings/3/reanalyze")
  expect(state.errors).toEqual([])
})

test("обычный пользователь и завершение сессии во время просмотра", async ({ page }) => {
  await openHunter(page)
  await page.getByLabel("Настройки поиска", { exact: true }).click()
  await expect(page.locator(".settings-sheet")).toBeVisible()
  await expect(page.getByText("Администрирование")).toHaveCount(0)
  await back(page)
  await expect(page.locator(".settings-sheet")).toHaveCount(0)
  await page.route("**/api/listings/*/prices", route => route.fulfill({ status: 401, json: {} }))
  await page.locator(".card-main").first().click()
  await expect(page.getByText("Сеанс завершён")).toBeVisible()
  await expect(page.locator(".card-main")).toHaveCount(0)
})

test("фильтры медианы, скидки и сортировка по скидке передаются в API", async ({ page }) => {
  const state = await openHunter(page)
  await page.getByLabel("Фильтры и сортировка").click()
  await page.getByText("Есть медиана", { exact: true }).click()
  await page.getByText("Ниже рынка на 10%+", { exact: true }).click()
  await page.getByText("По скидке к рынку", { exact: true }).click()
  await page.getByRole("button", { name: "Применить", exact: true }).click()
  await expect.poll(() => state.requests.some(url =>
    url.pathname.endsWith("/api/listings") &&
    url.searchParams.get("has_median") === "true" &&
    url.searchParams.get("discount_min") === "10" &&
    url.searchParams.get("sort") === "discount"
  )).toBe(true)
  await expect(page.locator(".card").first()).toBeVisible()
})

test("режим питомцев: умолчания, вкладки, карточки, детали, избранное и скрытие", async ({ page }) => {
  const state = await openHunter(page)
  await page.getByRole("button", { name: "Питомцы" }).click()
  await expect(page.getByRole("heading", { name: "Питомцы" })).toBeVisible()
  await expect(page.locator(".watch-bar")).toHaveCount(0)
  await expect(page.getByRole("button", { name: "Найти кошек" })).toBeInViewport({ ratio: 1 })
  await page.getByRole("button", { name: "Настроить поиск" }).click()
  await expect(page.getByRole("switch", { name: "Приучены к лотку" })).toBeChecked()
  for (const name of ["Включить пригороды Алматы","Только привитые","Только стерилизованные"]) {
    await expect(page.getByRole("switch", { name })).not.toBeChecked()
  }
  await expect(page.getByLabel("Опубликованы")).toHaveValue("7")
  await expect(page.getByLabel("Порода")).toHaveValue("")
  await expect(page.getByRole("button", { name: "Любой", pressed: true })).toHaveCount(2)

  await page.getByRole("button", { name: "Найти кошек" }).click()
  await expect(page.getByRole("tab", { name: /Подходят/ })).toContainText("2")
  await expect(page.getByRole("tab", { name: /Уточнить/ })).toContainText("1")
  await expect(page.locator(".pet-card")).toHaveCount(2)
  await expect(page.locator(".pet-card").first()).toContainText("Знает лоток")
  expect(state.commands).toContain("pets/search")

  await page.getByRole("tab", { name: /Уточнить/ }).click()
  await expect(page.locator(".pet-card")).toHaveCount(1)
  await expect(page.locator(".pet-card")).toContainText("Уточнить про лоток")

  await page.getByRole("tab", { name: /Подходят/ }).click()
  await page.locator(".pet-card-main").first().click()
  const detail = page.locator(".pet-detail-sheet")
  await expect(detail).toBeVisible()
  await expect(detail.getByText("О питомце", { exact: true })).toBeVisible()
  await expect(detail.getByText("Уход и здоровье", { exact: true })).toBeVisible()
  await expect(detail.getByText("Что уточнить", { exact: true })).toBeVisible()
  await expect(detail.getByText("Описание хозяина", { exact: true })).toBeVisible()
  await expect(detail).toContainText("Знает лоток")
  await detail.getByRole("button", { name: "В избранное", exact: true }).click()
  await expect(detail.getByRole("button", { name: "В избранном", exact: true })).toBeVisible()
  await detail.getByText("Открыть на OLX").click()
  await expect(page.locator("body")).toHaveAttribute("data-link", "https://www.olx.kz/d/obyavlenie/pet-101-IDpet101.html")

  await back(page)
  await expect(detail).toHaveCount(0)
  await page.locator(".pet-card .pet-hide").first().click()
  await expect(page.locator(".pet-card")).toHaveCount(1)
  expect(state.commands).toContain("pets/101/favorite")
  expect(state.commands).toContain("pets/101/hide")
  await page.getByRole("button", { name: "Отменить" }).click()
  await expect(page.locator(".pet-card")).toHaveCount(2)
  await page.getByRole("button", { name: "Избранное", exact: true }).click()
  await expect(page.locator(".pet-card")).toHaveCount(2)
  expect(state.errors).toEqual([])
})

test("режим питомцев: сообщение владельцу копируется в буфер", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { value: {
      writeText: async (text: string) => { document.body.dataset.copied = text },
    } })
  })
  const state = await openHunter(page, { theme: "dark" })
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark")
  await page.getByRole("button", { name: "Питомцы" }).click()
  await page.getByRole("button", { name: "Найти кошек" }).click()
  await page.locator(".pet-card-main").first().click()
  await page.getByRole("button", { name: "Скопировать сообщение владельцу" }).click()
  await expect(page.locator("body")).toHaveAttribute("data-copied", /Мурка ищет добрые руки/)
  await expect(page.locator("body")).toHaveAttribute("data-copied", /приучен ли питомец к когтеточке|сделаны ли прививки/)
  await expect(page.locator(".pet-detail-sheet")).toContainText("Скопировано")
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth > innerWidth)
  expect(overflow).toBe(false)
  expect(state.errors).toEqual([])
})

test("чат по товару связывает уточнения, проверяет ссылки и возвращает к той же карточке", async ({ page }) => {
  await page.setViewportSize({width:320,height:640})
  const state = await openHunter(page)
  const calls: Record<string,unknown>[] = []
  await page.route("**/api/chat", route => {
    calls.push(route.request().postDataJSON())
    return route.fulfill({json:{answer:"Для этой модели стоит проверить экран.",thread:"test-thread",web_status:"found",
      sources:[{title:"Документация",url:"https://en.wikipedia.org/?curid=44344",evidence:"ThinkPad"},
        {title:"Сторонняя ссылка",url:"https://example.com",evidence:"test"}]}})
  })
  await page.locator(".card-main").first().click()
  await page.locator(".chat-trigger").click()
  await page.getByText("Какие плюсы и минусы?").click()
  await expect(page.getByText("Для этой модели стоит проверить экран.")).toBeVisible()
  expect(calls[0].target).toEqual({kind:"goods",listing_id:state.items[0].id,run_id:state.items[0].run_id})
  await page.getByText("Источники (2)").click()
  await expect(page.getByText("Сторонняя ссылка")).toHaveCount(0)
  await expect(page.getByText("Документация")).toBeVisible()
  await page.getByRole("button",{name:"Интернет вкл."}).click()
  await page.getByLabel("Вопрос об объявлении").fill("А как проверить?")
  await page.getByLabel("Отправить вопрос").click()
  await expect(page.locator(".chat-reply")).toHaveCount(2)
  expect(calls[1].thread).toBe("test-thread")
  expect(calls[1].web).toBe(false)
  expect(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth)).toBe(false)
  await back(page)
  await expect(page.locator(".chat-sheet")).toHaveCount(0)
  await expect(page.locator(".detail-sheet")).toBeVisible()
  await page.locator(".chat-trigger").click()
  await expect(page.locator(".chat-reply")).toHaveCount(2)
  await page.getByRole("button",{name:"Новый чат"}).click()
  await expect(page.locator(".chat-turn")).toHaveCount(0)
  expect(state.errors).toEqual([])
})

test("чат питомца сохраняет вопрос при сбое и позволяет повторить", async ({ page }) => {
  const state = await openHunter(page, {theme:"dark"})
  let n=0
  await page.route("**/api/chat", route => {
    const q=route.request().postDataJSON()
    expect(q.target).toEqual({kind:"pet",card_id:101})
    expect(q.web).toBe(false)
    return ++n === 1 ? route.fulfill({status:502,json:{detail:"Сервис временно недоступен"}})
      : route.fulfill({json:{answer:"Владелец упоминает лоток.",thread:"t",web_status:"off",sources:[]}})
  })
  await page.getByRole("button",{name:"Питомцы"}).click()
  await page.getByRole("button",{name:"Найти кошек"}).click()
  await page.locator(".pet-card-main").first().click()
  await page.locator(".chat-trigger").click()
  await page.getByText("Что известно про лоток и прививки?").click()
  await page.getByRole("button",{name:"Повторить"}).click()
  await expect(page.getByText("Владелец упоминает лоток.")).toBeVisible()
  await back(page)
  await expect(page.locator(".pet-detail-sheet")).toBeVisible()
  expect(state.errors).toEqual([])
})

test("новичок открывает питомцев без настройки поиска товаров", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 640 })
  const state = await openHunter(page, { setup: false, active: false })
  const entry = page.getByRole("button", { name: "Ищу кошку в Алматы" })
  await expect(entry).toBeInViewport()
  await entry.click()
  await page.getByRole("button", { name: "Найти кошек" }).click()
  await expect(page.locator(".pet-card")).toHaveCount(2)
  await page.getByRole("button", { name: "Избранное", exact: true }).click()
  await expect(page.getByRole("heading", { name: "Избранное" })).toBeVisible()
  await page.locator("nav").getByRole("button", { name: "Товары" }).click()
  await expect(entry).toBeVisible()
  expect(state.commands).toEqual(["pets/search"])
  expect(state.errors).toEqual([])
})
