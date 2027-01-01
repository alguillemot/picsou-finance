import { test, expect, type Page } from '@playwright/test'
import { login } from './helpers'

// The Budget's Operations tab, on the demo data. The unit tests cover what is sent; these cover
// what jsdom cannot: the popover and the bottom sheet the browser draws, and the notification.

async function openOperations(page: Page) {
  await login(page)
  await page.goto('/budget/transactions')
  // A table from a tablet up, a list of buttons on a phone: both name the merchant.
  await expect(page.getByRole('main').getByRole('button', { name: /Amazon/ }).first()).toBeVisible()
}

test.describe('Operations', () => {
  test.use({ viewport: { width: 1280, height: 900 } })

  test('files an operation from its row and puts it back with Undo', async ({ page }) => {
    await openOperations(page)
    const category = page.getByRole('main').getByRole('row').filter({ hasText: 'Amazon' })
      .getByRole('button', { name: /Catégorie pour Amazon/ })
    await expect(category).toContainText('À classer')

    await category.click()
    await page.getByRole('option', { name: 'Courses', exact: true }).click()
    await expect(category).toContainText('Courses')

    await page.getByRole('button', { name: 'Annuler' }).click()
    await expect(category).toContainText('À classer')
  })

  test('totals the ticked rows', async ({ page }) => {
    await openOperations(page)
    const rows = page.getByRole('main').getByRole('row')
    await rows.filter({ hasText: 'Amazon' }).getByRole('checkbox').check()
    await rows.filter({ hasText: 'Netflix' }).getByRole('checkbox').check()

    const bulk = page.getByRole('group', { name: 'Actions sur la sélection' })
    await expect(bulk).toContainText('2 sélectionnées')
    await expect(bulk).toContainText('-61,40')

    // The ticks and the amounts line up with the text of the card, as everywhere else.
    const card = (await page.getByText(/^\d+ sélectionnées?$/).boundingBox())!
    const tick = (await rows.filter({ hasText: 'Amazon' }).getByRole('checkbox').boundingBox())!
    expect(Math.abs(tick.x - card.x)).toBeLessThanOrEqual(1)
  })
})

test.describe('Operations on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('lists the rows, opens the filters and a choice as sheets, and a row as its details', async ({ page }) => {
    await openOperations(page)
    const main = page.getByRole('main')

    // On a phone the account and category filters wait behind one button, in a sheet of their own.
    await main.getByRole('button', { name: 'Filtres', exact: true }).click()
    const filters = page.getByRole('dialog', { name: 'Filtres' })
    await filters.getByRole('button', { name: /Toutes les catégories/ }).click()
    const option = page.getByRole('option', { name: 'Courses', exact: true })
    await expect(option).toBeVisible()
    // A sheet rises from the bottom of the screen rather than hanging under the field.
    const box = await option.boundingBox()
    expect(box!.y).toBeGreaterThan(844 / 2)
    await page.keyboard.press('Escape')
    await filters.getByRole('button', { name: 'Voir les opérations' }).click()
    await expect(filters).toBeHidden()

    await main.getByRole('button', { name: /Amazon/ }).first().click()
    await expect(page.getByRole('dialog')).toContainText('Amazon')
  })

  test('cuts a long sub-category name inside its row, after its parent\'s', async ({ page }) => {
    await openOperations(page)
    await page.getByRole('main').getByRole('button', { name: 'Filtres', exact: true }).click()
    await page.getByRole('dialog', { name: 'Filtres' }).getByRole('button', { name: /Toutes les catégories/ }).click()

    const row = page.getByRole('option', { name: /^Pharmacie/ })
    const name = (await row.getByText('Pharmacie', { exact: true }).elementHandle())!
    const parent = (await row.getByText('Santé', { exact: true }).elementHandle())!
    // Written straight on the page: no demo category has a name that long.
    await name.evaluate((el) => { el.textContent = 'A very long sub-category name '.repeat(3) })

    const box = (await page.getByRole('option', { name: /^A very long/ }).boundingBox())!
    const cut = (await name.boundingBox())!
    expect(cut.x + cut.width).toBeLessThanOrEqual(box.x + box.width)
    expect(await parent.evaluate((el) => el.getBoundingClientRect().width)).toBe(0)
  })
})

// The operations still to classify: one choice files a row, the notice undoes it or makes a rule.
test.describe('Operations to classify', () => {
  test.use({ viewport: { width: 1280, height: 900 } })

  test('files a row with one choice and brings it back with Undo', async ({ page }) => {
    await login(page)
    await page.goto('/budget/transactions?show=toReview')
    const main = page.getByRole('main')
    const sncf = main.locator('li', { hasText: 'SNCF' })

    await sncf.getByRole('button', { name: /Catégorie pour SNCF/ }).click()
    await page.getByRole('option', { name: 'Transport', exact: true }).click()
    await expect(sncf).toHaveCount(0)

    const notice = page.locator('[data-sonner-toast]').filter({ hasText: 'SNCF classée dans Transport' })
    await expect(notice.getByRole('button', { name: 'Créer une règle' })).toBeVisible()
    await notice.getByRole('button', { name: 'Annuler' }).click()
    await expect(sncf).toHaveCount(1)
  })

  test('learns a rule from the notice and files the other operations kept in its preview', async ({ page }) => {
    await login(page)
    await page.goto('/budget/transactions?show=toReview')
    const main = page.getByRole('main')
    const sncf = main.locator('li', { hasText: 'SNCF' })
    await sncf.getByRole('button', { name: /Catégorie pour SNCF/ }).click()
    await page.getByRole('option', { name: 'Transport', exact: true }).click()
    await page.locator('[data-sonner-toast]').getByRole('button', { name: 'Créer une règle' }).click()

    const dialog = page.getByRole('dialog', { name: 'Créer une règle' })
    await expect(dialog.getByRole('button', { name: 'SNCF', pressed: true })).toBeVisible()
    await expect(dialog.getByText(/autres opérations correspondent/)).toBeVisible()
    const rows = dialog.getByRole('checkbox')
    await expect(rows.first()).toBeChecked()
    // The list scrolls inside the dialog: its actions stay in view whatever its length.
    await expect(dialog.getByRole('button', { name: 'Créer la règle' })).toBeInViewport()

    await rows.first().uncheck()
    await dialog.getByRole('button', { name: 'Créer la règle' }).click()
    await expect(dialog).toBeHidden()
    await expect(page.locator('[data-sonner-toast]').filter({ hasText: 'Règle créée' })).toBeVisible()
  })
})

// The same control on an account's own page, in rows whose name opens the operation.
test.describe("Categories on an account's page", () => {
  const ledger = async (page: Page) => {
    await login(page)
    await page.goto('/accounts/4')
    await expect(page.getByRole('main').getByRole('button', { name: /Amazon/ }).first()).toBeVisible()
    return page.getByRole('main')
  }

  test.describe('on a wide screen', () => {
    test.use({ viewport: { width: 1280, height: 900 } })

    test('lines the categories up, and files one without opening the operation', async ({ page }) => {
      const main = await ledger(page)
      const pickers = main.getByRole('button', { name: /^Catégorie pour/ })
      const lefts = await pickers.evaluateAll((all) => all.map((el) => Math.round(el.getBoundingClientRect().left)))
      expect(lefts.length).toBeGreaterThan(1)
      expect(new Set(lefts).size).toBe(1)

      const category = main.getByRole('button', { name: /^Catégorie pour Amazon/ }).first()
      await expect(category).toContainText('À classer')
      await category.click()
      await page.getByRole('option', { name: 'Courses', exact: true }).click()
      await expect(category).toContainText('Courses')
      await expect(page.getByRole('dialog', { name: 'Amazon' })).toHaveCount(0)
      await page.getByRole('button', { name: 'Annuler' }).click()
      await expect(category).toContainText('À classer')

      // The keyboard goes from the name to its category; each answers Enter and Space for itself.
      const name = main.getByRole('button', { name: 'Amazon', exact: true }).first()
      const details = page.getByRole('dialog', { name: 'Amazon' })
      for (const key of ['Enter', 'Space']) {
        await page.reload()
        await name.focus()
        await page.keyboard.press(key)
        await expect(details).toBeVisible()
        await page.keyboard.press('Escape')
        await expect(details).toBeHidden()

        await name.focus()
        await page.keyboard.press('Tab')
        await expect(category).toBeFocused()
        await page.keyboard.press(key)
        await expect(page.getByRole('option', { name: 'Courses', exact: true })).toBeVisible()
        await expect(details).toBeHidden()
        await page.keyboard.press('Escape')
      }

      // The whole row still opens the operation: its amount is far from the name.
      const amazon = (await name.boundingBox())!
      const column = (await category.boundingBox())!
      await page.mouse.click(column.x + column.width + 40, amazon.y + amazon.height / 2)
      await expect(details).toBeVisible()
    })
  })

  test.describe('on a tablet', () => {
    test.use({ viewport: { width: 680, height: 900 } })

    test('puts a badge under a name it leaves no room for', async ({ page }) => {
      const main = await ledger(page)
      await expect(main.getByRole('button', { name: /^Catégorie pour/ }).first()).toBeVisible()
      const name = main.getByRole('button', { name: 'Agence Immo', exact: true }).first()
      const before = (await name.boundingBox())!
      // Written straight on the page: no demo row of this account is left out of the Budget.
      await name.evaluate((el) => {
        const badge = document.createElement('span')
        badge.className = 'shrink-0 px-2 text-xs'
        badge.textContent = 'Fuera del presupuesto, a mano'
        el.after(badge)
      })
      const after = (await name.boundingBox())!
      expect(after.width).toBeGreaterThanOrEqual(before.width)
      expect(after.height).toBe(before.height)
    })
  })

  test.describe('on a phone', () => {
    test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

    test('shows no category column', async ({ page }) => {
      const main = await ledger(page)
      await expect(main.getByRole('button', { name: /^Catégorie pour/ })).toHaveCount(0)
    })
  })
})
