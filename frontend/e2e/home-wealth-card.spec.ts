import { test, expect, type Page } from '@playwright/test'
import { setupLocale } from './helpers'

// The net worth card ends level with the to-do and month cards beside it. The room that column
// leaves over goes to the curve, never to a blank band under the balance sheet. The balance sheet
// reads as tiles: an amount under its label, level with its neighbour's, each on a ground of its own
// (bare figures side by side read as one run of numbers).

async function balanceSheet(page: Page, { tallerTodo = false } = {}) {
  await setupLocale(page)
  await page.goto('/')
  const main = page.getByRole('main')
  const owned = main.getByText('Vous possédez', { exact: true })
  await expect(owned).toBeVisible()
  // Once the curve is drawn, the card has its final height.
  await expect(main.locator('.recharts-responsive-container svg').first()).toBeVisible()
  if (tallerTodo) {
    // The demo's to-do list is short enough for the card to be the taller one. A household with
    // more to do makes the column beside it taller, which is when the blank band showed.
    await main.getByRole('heading', { name: 'À traiter' }).evaluate((heading) => {
      ;(heading.closest('.astryx-card') as HTMLElement).style.minHeight = '640px'
    })
  }
  return owned.evaluate((label) => {
    const table = label.closest('dl')!
    const card = table.closest('.astryx-card')!
    const c = card.getBoundingClientRect()
    const g = table.getBoundingClientRect()
    return {
      cardGround: getComputedStyle(card).backgroundColor,
      width: g.width,
      blankBelow: c.bottom - g.bottom,
      rightGap: c.right - g.right,
      tiles: [...table.children].map((tile) => {
        const box = tile.getBoundingClientRect()
        const label = tile.querySelector('dt')!.getBoundingClientRect()
        const value = tile.querySelector('dd')!.getBoundingClientRect()
        return {
          left: box.left - c.left,
          right: box.right - c.left,
          top: box.top - g.top,
          ground: getComputedStyle(tile).backgroundColor,
          labelLeft: label.left - c.left,
          labelBottom: label.bottom - g.top,
          valueLeft: value.left - c.left,
          valueTop: value.top - g.top,
          valueHeight: value.height,
        }
      }),
    }
  })
}

test('a taller column beside the net worth card grows its curve, not a blank band', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  const sheet = await balanceSheet(page, { tallerTodo: true })
  // The card's 20 px padding, and nothing more.
  expect(sheet.blankBelow).toBeLessThanOrEqual(21)
})

for (const width of [1440, 375]) {
  test(`the balance sheet sets each amount under its label, in tiles that fill the card, at ${width} px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 })
    const { tiles, cardGround, width: tableWidth } = await balanceSheet(page)
    // Owned, owed and the monthly repayments: the demo has a loan.
    expect(tiles).toHaveLength(3)
    for (const tile of tiles) {
      expect(tile.ground).not.toBe(cardGround)
      expect(tile.valueTop).toBeGreaterThanOrEqual(tile.labelBottom)
      expect(Math.abs(tile.valueLeft - tile.labelLeft)).toBeLessThan(1)
      // "1 337 € par mois" on one line, even on a phone.
      expect(tile.valueHeight).toBeLessThan(32)
    }
    // Two amounts on one line: level, and apart.
    const [first, second, third] = tiles
    expect(second.top).toBe(first.top)
    expect(Math.abs(second.valueTop - first.valueTop)).toBeLessThan(1)
    expect(second.left).toBeGreaterThan(first.right)
    // The tiles start on the card's 20 px edge and leave no hole: three on one line, or two and one.
    expect(Math.round(first.left)).toBe(20)
    if (width === 375) {
      expect(third.top).toBeGreaterThan(first.top)
      expect(third.right - third.left).toBeCloseTo(tableWidth, 0)
    } else {
      expect(third.top).toBe(first.top)
      expect(third.right - first.left).toBeCloseTo(tableWidth, 0)
    }
  })
}
