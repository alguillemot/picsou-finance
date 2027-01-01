import { test, expect, type Locator, type Page } from '@playwright/test'
import { setupLocale } from './helpers'

// The period navigator stays at the top of the content area while a budget page scrolls, and a
// change of month leaves the page where it was. jsdom lays nothing out, so only a browser can tell.

const WIDTHS = [
  { name: 'phone', viewport: { width: 360, height: 800 } },
  { name: 'desktop', viewport: { width: 1280, height: 800 } },
]

const main = (page: Page) => page.getByRole('main')
const previous = (page: Page) => main(page).getByRole('button', { name: 'Période précédente' })
const next = (page: Page) => main(page).getByRole('button', { name: 'Période suivante' })

async function open(page: Page, path: string, ready: string) {
  // Mid-year, so the month before has operations: the demo's ledger starts in January.
  await page.clock.setFixedTime(new Date('2018-06-15T12:00:00'))
  await setupLocale(page)
  await page.goto(path)
  await expect(main(page).getByText(ready).first()).toBeVisible()
  await page.waitForLoadState('networkidle')
}

const top = async (locator: Locator) => (await locator.boundingBox())!.y

/** Scrolls the content area until `locator` sits `offset` pixels under its top. */
async function scrollTo(page: Page, locator: Locator, offset: number) {
  const y = await locator.evaluate((el, gap) => {
    let node = el.parentElement!
    while (!/auto|scroll/.test(getComputedStyle(node).overflowY)) node = node.parentElement!
    node.scrollTop += el.getBoundingClientRect().top - node.getBoundingClientRect().top - gap
    return node.scrollTop
  }, offset)
  expect(y).toBeGreaterThan(100)
}

for (const { name, viewport } of WIDTHS) {
  test.describe(`Budget period bar (${name})`, () => {
    test.use({ viewport })

    test('stays on screen down the month page and keeps the card being read in place', async ({ page }) => {
      await open(page, '/budget', 'Où part votre argent')
      const card = main(page).getByText('Où part votre argent')
      await scrollTo(page, card, 120)
      await expect(previous(page)).toBeInViewport({ ratio: 1 })
      const before = await top(card)

      // Into the past: the envelopes and the dues, above the card, leave the page.
      await previous(page).click()
      await expect(next(page)).toBeEnabled()
      await expect(main(page).getByRole('heading', { name: 'Échéances' })).toHaveCount(0)
      await expect.poll(async () => Math.abs((await top(card)) - before)).toBeLessThanOrEqual(2)

      // And back: they return above it.
      await next(page).click()
      await expect(next(page)).toBeDisabled()
      await expect.poll(async () => Math.abs((await top(card)) - before)).toBeLessThanOrEqual(2)
    })

    test('never hides what takes the focus', async ({ page }) => {
      await open(page, '/budget', 'Où part votre argent')
      const links = main(page).locator('a[href^="/budget/spending/"]')
      await scrollTo(page, links.nth(3), 80)
      await links.nth(3).focus()
      const bar = (await main(page).locator('.picsou-sticky-period').boundingBox())!
      for (let i = 0; i < 3; i++) {
        await page.keyboard.press('Shift+Tab')
        const focused = (await page.locator(':focus').boundingBox())!
        expect(focused.y).toBeGreaterThanOrEqual(bar.y + bar.height)
      }

      // Nor does the bar move the page when it takes the focus itself.
      const before = await top(links.nth(3))
      await previous(page).focus()
      expect(Math.abs((await top(links.nth(3))) - before)).toBeLessThanOrEqual(1)
    })

    test('stays on screen down a category page', async ({ page }) => {
      // A short window, so the page scrolls at every width.
      await page.setViewportSize({ width: viewport.width, height: 500 })
      await open(page, '/budget/spending/2', 'Courses')
      const row = main(page).getByText('Carrefour').last()
      await scrollTo(page, row, 200)
      await expect(previous(page)).toBeInViewport({ ratio: 1 })
      await previous(page).click()
      await expect(next(page)).toBeEnabled()
      await expect(previous(page)).toBeInViewport({ ratio: 1 })
    })
  })
}

test.describe('Budget period bar on the narrowest phone', () => {
  test.use({ viewport: { width: 320, height: 640 } })

  test('hides no focused row of a category behind its two lines', async ({ page }) => {
    await open(page, '/budget/spending/2', 'Courses')
    const rows = main(page).locator('.picsou-sticky-period ~ * :is(a, button, input, [tabindex="0"])')
    const last = rows.last()
    await last.focus()
    await scrollTo(page, last, 200)
    const bar = (await main(page).locator('.picsou-sticky-period').boundingBox())!
    for (let i = 0; i < 4; i++) {
      await page.keyboard.press('Shift+Tab')
      const focused = (await page.locator(':focus').boundingBox())!
      expect(focused.y).toBeGreaterThanOrEqual(bar.y + bar.height)
    }
  })
})
