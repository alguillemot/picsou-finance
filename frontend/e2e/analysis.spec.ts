import { test, expect } from '@playwright/test'
import { login } from './helpers'

test.describe('Analysis', () => {
  test.beforeEach(async ({ page }) => {
    await login(page)
  })

  test('should navigate to Analyse from the sidebar', async ({ page }) => {
    await page.getByRole('link', { name: 'Analyse' }).click()
    await page.waitForURL('**/analysis')
    await expect(page.getByRole('heading', { name: 'Analyse' })).toBeVisible()
  })

  test('should explain the score and show every tier', async ({ page }) => {
    await page.goto('/analysis')
    const balance = page.getByRole('tabpanel', { name: 'Équilibre' })
    // One card a figure; how the score is computed is behind the icon beside its title.
    await expect(balance.locator('[data-fact="score"]')).toContainText(/\d+\s*sur 100/)
    await expect(balance.getByRole('heading', { name: 'Matelas de sécurité' })).toBeVisible()
    await balance.getByRole('button', { name: "Note d'équilibre" }).hover()
    await expect(page.getByRole('tooltip')).toContainText(/compte pour 40\s%/)
    // The cushion is measured in euros beside the allocation bars, not as one of them.
    await expect(balance.getByText("Répartition par classe d'actifs")).toBeVisible()
    for (const tier of ['Immobilier', 'Actions et ETF', 'Crypto', 'Actifs alternatifs']) {
      await expect(balance.getByText(tier, { exact: true })).toBeVisible()
    }
  })

  test('should open the targets dialog and offer the estimate', async ({ page }) => {
    await page.goto('/analysis')
    await page.getByRole('button', { name: 'Mes cibles' }).click()
    await expect(page.getByText("Mes cibles d'allocation")).toBeVisible()
    await expect(page.getByLabel('Dépenses mensuelles obligatoires')).toBeVisible()
    // Only one suggestion is offered: the transaction-derived estimate wins over recurring series.
    await expect(page.getByText(/Estimé à/)).toBeVisible()
    await expect(page.getByText(/D'après vos récurrents/)).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Utiliser' })).toHaveCount(1)
  })

  test('should refuse targets that do not add up to 100%', async ({ page }) => {
    await page.goto('/analysis')
    await page.getByRole('button', { name: 'Mes cibles' }).click()
    // In the dialog: the allocation chart behind it names its slices too.
    const dialog = page.getByRole('dialog')
    await dialog.getByLabel('Crypto (%)').fill('40')
    // Never greyed out: the total says what is over, and a press leaves the dialog open.
    await expect(dialog.getByText(/de trop/)).toBeVisible()
    await dialog.getByRole('button', { name: 'Enregistrer' }).click()
    await expect(dialog).toBeVisible()
  })

  test('should show the sector and geographic breakdowns', async ({ page }) => {
    await page.goto('/analysis')
    await page.getByRole('tab', { name: 'Diversification' }).click()
    // Each breakdown is a section named by its heading; the same words also name the tabs of the
    // unclassified positions, so a bare text lookup would match those too.
    const sectors = page.getByRole('region', { name: 'Secteurs' })
    const zones = page.getByRole('region', { name: 'Zones géographiques' })
    await expect(sectors).toBeVisible()
    await expect(zones).toBeVisible()
    // Keys resolved through the labels the holding modal already ships.
    await expect(sectors.getByText('Technologie', { exact: true })).toBeVisible()
    await expect(zones.getByText('États-Unis', { exact: true })).toBeVisible()
  })

  test('should draw the breakdowns as tiles and keep that choice', async ({ page }) => {
    await page.goto('/analysis')
    await page.getByRole('tab', { name: 'Diversification' }).click()
    await page.getByRole('radio', { name: 'Compartiments' }).click()
    const zones = page.getByRole('region', { name: 'Zones géographiques' })
    // A tile by its name, the legend's button carrying the same one under it.
    const tile = zones.getByRole('button', { name: /^États-Unis/ }).first()
    await tile.click()
    await expect(tile).toHaveAttribute('aria-pressed', 'true')
    await expect(zones.getByText('iShares Core MSCI World')).toBeVisible()

    await page.reload()
    await page.getByRole('tab', { name: 'Diversification' }).click()
    await expect(page.getByRole('radio', { name: 'Compartiments' })).toBeChecked()
  })

  test('should state what the breakdown could not classify', async ({ page }) => {
    await page.goto('/analysis')
    await page.getByRole('tab', { name: 'Diversification' }).click()
    // Stated rather than renormalised away: a score over part of the portfolio must not read as one
    // over all of it. Each axis gives its own amount.
    const axisBadge = page.getByRole('button', {
      name: 'Voir le détail du montant non classé pour Zones géographiques',
      exact: true,
    })
    await expect(axisBadge).toContainText(/\d+\s€ non classés/)
    await axisBadge.click()
    const dialog = page.getByRole('dialog')
    await expect(dialog.getByText('Positions non classées')).toBeVisible()
    await expect(dialog.getByText('Actions Monde (FCPE)')).toBeVisible()
    await expect(dialog.getByText('Pas de profil (non encore recherché)')).toBeVisible()
    await expect(dialog.getByRole('button', { name: /Classer/ }).first()).toBeVisible()
    await dialog.getByRole('tab', { name: /Secteurs/ }).click()
    await expect(dialog.getByText('Amundi Private Assets ETF')).toBeVisible()
    await expect(dialog.getByText('Composition incomplète')).toBeVisible()
    await expect(
      dialog.getByText("Composition publiée partielle : le reste n'est pas connu"),
    ).toBeVisible()
    // Only FCPE-DEMO (NO_PROFILE) gets a Classify button; INCOMPLETE_COMPOSITION never does.
    await expect(dialog.getByRole('button', { name: /Classer/ })).toHaveCount(1)
  })

  test('should keep the chart switch still while a custom rate is typed', async ({ page }) => {
    // A large phone: the legend fits on one line until the custom rate adds a name to it.
    await page.setViewportSize({ width: 430, height: 932 })
    await page.goto('/analysis')
    await page.getByRole('tab', { name: 'Projection' }).click()
    const legend = page.getByRole('listitem').filter({ hasText: 'Votre rendement' })
    const chart = page.getByRole('radiogroup', { name: 'Affichage' })
    await expect(chart).toBeVisible()
    // From the top of its card, so the page scrolling to the field does not count.
    const offset = () =>
      chart.evaluate((el) => {
        const top = el.closest('.astryx-card')?.getBoundingClientRect().top
        if (top == null) throw new Error('the switch is not in a card')
        return Math.round(el.getBoundingClientRect().top - top)
      })
    const before = await offset()
    await page.getByRole('textbox', { name: 'Tester un autre rendement' }).fill('5')
    await expect(legend).toBeVisible()
    expect(await offset()).toBe(before)
  })
})
