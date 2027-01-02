import '@testing-library/jest-dom/vitest'
import { beforeEach, describe, it, expect, vi } from 'vitest'
import { fireEvent, render, screen, within } from '@testing-library/react'
import { DiversificationSection } from './DiversificationSection'
import { headlineAxis } from './unclassified'
import { applyDemoClassifications, mockDiversification } from '@/demo/data/analysis'
import type { Diversification } from '@/types/api'

// No QueryClient here: the section and the editor it embeds both reach for TanStack Query, and
// this suite is about what the card renders, not about fetching. Same approach as
// AnalysisPage.test.tsx.
vi.mock('@/features/analysis/hooks', () => ({
  useRefreshSecurityProfiles: () => ({ mutate: vi.fn(), isPending: false }),
  useHoldingClassification: () => ({ data: undefined, isPending: true }),
  useClassifyHolding: () => ({ mutate: vi.fn(), isPending: false }),
}))

// Translate the two label namespaces the way the app does, and fall back to the raw value —
// that fallback is the contract for a sector or country key the locales do not map.
const LABELS: Record<string, string> = {
  'holdings.insight.sectorNames.technology': 'Technology',
  'holdings.insight.sectorNames.other': 'Others',
  'holdings.insight.countryNames.US': 'United States',
  'holdings.insight.countryNames.other': 'Others',
  'holdings.insight.others': 'Others',
}
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: unknown) => {
      if (LABELS[key]) return LABELS[key]
      if (typeof opts === 'string') return opts
      if (opts && typeof opts === 'object') return `${key}:${Object.values(opts).join(',')}`
      return key
    },
    i18n: { resolvedLanguage: 'fr', language: 'fr' },
  }),
}))

function data(overrides: Partial<Diversification> = {}): Diversification {
  return {
    totalValueEur: 10000,
    classifiedValueEur: 10000,
    unclassifiedValueEur: 0,
    coveragePercent: 100,
    unclassified: [],
    securities: [{ ticker: 'IWDA', name: 'iShares Core MSCI World', accountId: 2, valueEur: 10000 }],
    sectors: {
      score: 80, effectiveCount: 4.8, targetCount: 6, basis: 'EXPOSURE', classifiedValueEur: 10000, coveragePercent: 100,
      slices: [
        { label: 'technology', percent: 60, valueEur: 6000, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 6000, sharePercent: 100 }] },
        { label: 'unmapped_sector', percent: 40, valueEur: 4000, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 4000, sharePercent: 100 }] },
      ],
    },
    countries: {
      score: 70, effectiveCount: 2.1, targetCount: 3, basis: 'EXPOSURE', classifiedValueEur: 10000, coveragePercent: 100,
      slices: [{ label: 'US', percent: 100, valueEur: 10000, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 10000, sharePercent: 100 }] }],
    },
    ...overrides,
  }
}

const fact = (id: string) => document.querySelector(`[data-fact="${id}"]`)

describe('DiversificationSection', () => {
  // The chosen view outlives the tab, and so would outlive a test.
  beforeEach(() => window.localStorage.clear())

  it('translates known keys and renders an unmapped one verbatim', () => {
    render(<DiversificationSection data={data()} />)

    expect(screen.getByText('Technology')).toBeInTheDocument()
    expect(screen.getByText('United States')).toBeInTheDocument()
    // A key the locales do not carry must still render as something, never as a blank slice.
    expect(screen.getByText('unmapped_sector')).toBeInTheDocument()
  })

  it('shows both scores with what their effective counts mean', () => {
    render(<DiversificationSection data={data()} />)

    expect(fact('score-sectors')).toHaveTextContent(/^80analysis\.score\.outOf$/)
    expect(fact('score-countries')).toHaveTextContent(/^70analysis\.score\.outOf$/)
    expect(screen.getByText('analysis.diversification.effectiveSectors:4.8,6')).toBeInTheDocument()
    expect(screen.getByText('analysis.diversification.effectiveCountries:2.1,3')).toBeInTheDocument()
  })

  it('gives no score to an axis with nothing placed on it', () => {
    render(<DiversificationSection data={data({ countries: { ...data().countries, score: 0, slices: [] } })} />)

    // "0 out of 100" would grade holdings nobody has placed yet.
    expect(fact('score-countries')).toBeNull()
    expect(screen.getByText('analysis.diversification.noData')).toBeInTheDocument()
    expect(fact('score-sectors')).not.toBeNull()
  })

  it('has no card of lines to classify when every line is classified', () => {
    render(<DiversificationSection data={data()} />)

    expect(screen.queryByText('analysis.classification.listTitle')).not.toBeInTheDocument()
  })

  /** `count` sectors of equal weight, named sector1, sector2… */
  const sectorsOf = (count: number) => ({
    ...data().sectors,
    slices: Array.from({ length: count }, (_, i) => ({
      label: `sector${i + 1}`, percent: 100 / count, valueEur: 10000 / count, contributorCount: 1,
      contributors: [{ ticker: 'IWDA', valueEur: 10000 / count, sharePercent: 100 }],
    })),
  })

  it('lists the five largest slices, the others on demand', () => {
    render(<DiversificationSection data={data({ sectors: sectorsOf(8) })} />)
    const sectors = screen.getByRole('region', { name: 'analysis.diversification.sectors' })

    expect(within(sectors).getByText('sector5')).toBeInTheDocument()
    expect(within(sectors).queryByText('sector6')).not.toBeInTheDocument()

    fireEvent.click(within(sectors).getByRole('button', { name: 'analysis.diversification.showMore:3' }))
    expect(within(sectors).getByText('sector8')).toBeInTheDocument()

    fireEvent.click(within(sectors).getByRole('button', { name: 'analysis.diversification.showLess' }))
    expect(within(sectors).queryByText('sector6')).not.toBeInTheDocument()
  })

  const chooseView = (view: 'bar' | 'donut' | 'treemap') =>
    fireEvent.click(screen.getByRole('radio', { name: `analysis.diversification.views.${view}` }))
  const tile = (name: string) => document.querySelector<HTMLElement>(`button[aria-label="${name}"]`)

  it('draws both axes as a list, a ring or tiles, and comes back on the last choice', () => {
    const { unmount } = render(<DiversificationSection data={data()} />)
    expect(screen.getByRole('radio', { name: 'analysis.diversification.views.bar' })).toBeChecked()
    expect(tile('Technology 60.0%')).toBeNull()

    chooseView('treemap')
    expect(tile('Technology 60.0%')).not.toBeNull()
    expect(tile('United States 100.0%')).not.toBeNull()
    unmount()

    const second = render(<DiversificationSection data={data()} />)
    expect(screen.getByRole('radio', { name: 'analysis.diversification.views.treemap' })).toBeChecked()
    expect(tile('Technology 60.0%')).not.toBeNull()
    chooseView('donut')
    expect(tile('Technology 60.0%')).toBeNull()
    second.unmount()

    render(<DiversificationSection data={data()} />)
    expect(screen.getByRole('radio', { name: 'analysis.diversification.views.donut' })).toBeChecked()
  })

  it('falls back to the list on a stored view it does not know', () => {
    window.localStorage.setItem('picsou.diversification.view', 'radar')
    render(<DiversificationSection data={data()} />)

    expect(screen.getByRole('radio', { name: 'analysis.diversification.views.bar' })).toBeChecked()
  })

  it('names every slice under a chart, where a colour alone would name none', () => {
    render(<DiversificationSection data={data({ sectors: sectorsOf(8) })} />)
    chooseView('donut')
    const sectors = screen.getByRole('region', { name: 'analysis.diversification.sectors' })

    expect(within(sectors).getAllByRole('listitem').map((li) => li.textContent)).toEqual(
      Array.from({ length: 8 }, (_, i) => `sector${i + 1}12.5%`),
    )
    expect(screen.queryByRole('button', { name: /showMore/ })).not.toBeInTheDocument()
  })

  it('keeps one selection for the tiles, their legend and the ring', () => {
    render(<DiversificationSection data={data()} />)
    chooseView('treemap')
    fireEvent.click(tile('Technology 60.0%')!)

    const sectors = screen.getByRole('region', { name: 'analysis.diversification.sectors' })
    const entry = () => within(within(sectors).getAllByRole('listitem')[0]).getByRole('button')
    expect(tile('Technology 60.0%')).toHaveAttribute('aria-pressed', 'true')
    expect(entry()).toHaveAttribute('aria-pressed', 'true')
    expect(within(sectors).getByText('iShares Core MSCI World')).toBeInTheDocument()

    // The slice stays open from one drawing to the next, and the legend closes it.
    chooseView('donut')
    expect(within(sectors).getByText('iShares Core MSCI World')).toBeInTheDocument()
    fireEvent.click(entry())
    expect(within(sectors).queryByText('iShares Core MSCI World')).not.toBeInTheDocument()
  })

  it('shows a sixth slice rather than a button in its place', () => {
    render(<DiversificationSection data={data({ sectors: sectorsOf(6) })} />)

    expect(screen.getByText('sector6')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /showMore/ })).not.toBeInTheDocument()
  })

  it('never hides the remainder behind the button when it is one of the five largest', () => {
    // The API ranks the remainder last whatever its size.
    const named = [15, 12, 10, 8, 6, 5, 4].map((percent, i) => ({
      label: `sector${i + 1}`, percent, valueEur: percent * 100, contributorCount: 1, contributors: [],
    }))
    const other = { label: 'other', percent: 40, valueEur: 4000, contributorCount: 1, contributors: [] }
    const { unmount } = render(
      <DiversificationSection data={data({ sectors: { ...data().sectors, slices: [...named, other] } })} />,
    )
    const sectors = screen.getByRole('region', { name: 'analysis.diversification.sectors' })

    const remainder = within(sectors).getByText('Others')
    expect(remainder.closest('button')!.querySelector('.bg-muted-foreground')).toHaveStyle({ width: '40%' })
    expect(within(sectors).getByText('sector4')).toBeInTheDocument()
    expect(within(sectors).queryByText('sector5')).not.toBeInTheDocument()
    fireEvent.click(within(sectors).getByRole('button', { name: 'analysis.diversification.showMore:3' }))
    expect(within(sectors).getAllByRole('listitem').map((li) => li.textContent?.slice(0, 7))).toEqual([
      'sector1', 'sector2', 'sector3', 'sector4', 'sector5', 'sector6', 'sector7', 'Others4',
    ])
    unmount()

    // Smaller than the five above it, it waits with the others.
    render(
      <DiversificationSection
        data={data({ sectors: { ...data().sectors, slices: [...named, { ...other, percent: 3 }] } })}
      />,
    )
    expect(screen.queryByText('Others')).not.toBeInTheDocument()
  })

  it('treats hairlines folded together as the remainder too', () => {
    // Without an `other` slice from the API: eight hairlines of 0.4 outweigh the fifth named one.
    const slice = (label: string, percent: number) => ({
      label, percent, valueEur: percent * 100, contributorCount: 1, contributors: [],
    })
    const slices = [
      ...[60, 20, 10, 3, 2, 1.8].map((percent, i) => slice(`sector${i + 1}`, percent)),
      ...Array.from({ length: 8 }, (_, i) => slice(`hairline${i + 1}`, 0.4)),
    ]
    render(<DiversificationSection data={data({ sectors: { ...data().sectors, slices } })} />)
    const sectors = screen.getByRole('region', { name: 'analysis.diversification.sectors' })

    const remainder = within(sectors).getByText('Others').closest('li')!
    expect(remainder.querySelector('.bg-muted-foreground')).not.toBeNull()
    expect(within(sectors).queryByText('sector5')).not.toBeInTheDocument()
  })

  it('gives the amount each axis could not place, and lists the lines behind it', () => {
    render(
      <DiversificationSection
        data={data({
          classifiedValueEur: 6000,
          unclassifiedValueEur: 4000,
          coveragePercent: 60,
          countries: { ...data().countries, classifiedValueEur: 6000 },
          unclassified: [
            {
              ticker: 'MC.PA',
              name: 'LVMH',
              accountId: 3,
              valueEur: 4000,
              sectorMissing: false,
              countryMissing: true,
              profileLooked: true,
            },
          ],
        })}
      />,
    )

    // A score computed over 60% of the portfolio must not read as one computed over all of it. The
    // sectors place everything, so they have no such amount.
    expect(
      screen.getByRole('button', { name: 'analysis.diversification.unclassifiedAxisAria:analysis.diversification.countries' }),
    ).toHaveTextContent(/unclassifiedAmount:\D*4\D?000/)
    expect(screen.getAllByRole('button', { name: /unclassifiedAxisAria/ })).toHaveLength(1)
    // Naming the line is the point: a bare total says the score is wrong without saying why.
    expect(screen.getByText('LVMH')).toBeInTheDocument()
    expect(screen.getByText('MC.PA')).toBeInTheDocument()
  })

  it('offers the lookup only when something has never been looked up', () => {
    const looked = {
      ticker: 'MC.PA', name: 'LVMH', accountId: 3, valueEur: 4000,
      sectorMissing: false, countryMissing: true, profileLooked: true,
    }
    const { rerender } = render(
      <DiversificationSection data={data({ unclassified: [looked] })} />,
    )
    // Already looked up and still unplaced: only a human can fix it, so promising a refresh
    // would promise a fix that cannot come.
    expect(screen.queryByText('analysis.classification.refresh')).not.toBeInTheDocument()

    rerender(
      <DiversificationSection
        data={data({ unclassified: [{ ...looked, profileLooked: false }] })}
      />,
    )
    expect(screen.getByText('analysis.classification.refresh')).toBeInTheDocument()
  })

  it('omits verbose mixed-basis footnotes to keep the breakdown uncluttered', () => {
    render(
      <DiversificationSection
        data={data({
          countries: { score: 70, effectiveCount: 2.1, targetCount: 3, basis: 'MIXED', classifiedValueEur: 10000, coveragePercent: 100, slices: [{ label: 'US', percent: 100, valueEur: 10000, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 10000, sharePercent: 100 }] }] },
        })}
      />,
    )
    expect(screen.queryByText('analysis.diversification.basisNote')).not.toBeInTheDocument()
  })

  // Two 0.4% slices are each below the hairline threshold but add up above it, so they become a
  // visible remainder rather than silently disappearing from a bar that claims to total 100%.
  it('folds hairline slices into an Others remainder', () => {
    render(
      <DiversificationSection
        data={data({
          sectors: {
            score: 50, effectiveCount: 2, targetCount: 6, basis: 'EXPOSURE', classifiedValueEur: 10000, coveragePercent: 100,
            slices: [
              { label: 'technology', percent: 99.2, valueEur: 99.200, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 99.200, sharePercent: 100 }] },
              { label: 'energy', percent: 0.4, valueEur: 0.400, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 0.400, sharePercent: 100 }] },
              { label: 'utilities', percent: 0.4, valueEur: 0.400, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 0.400, sharePercent: 100 }] },
            ],
          },
        })}
      />,
    )

    expect(screen.getByText('Others')).toBeInTheDocument()
    expect(screen.queryByText('energy')).not.toBeInTheDocument()
  })

  it('merges hairline slices into an explicit other slice with matching row and drill-down amount', () => {
    render(
      <DiversificationSection
        data={data({
          sectors: {
            score: 50, effectiveCount: 2, targetCount: 6, basis: 'EXPOSURE', classifiedValueEur: 10000, coveragePercent: 100,
            slices: [
              { label: 'technology', percent: 95, valueEur: 9500, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 9500, sharePercent: 100 }] },
              { label: 'energy', percent: 0.3, valueEur: 30, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 30, sharePercent: 100 }] },
              { label: 'utilities', percent: 0.3, valueEur: 30, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 30, sharePercent: 100 }] },
              { label: 'other', percent: 4.4, valueEur: 440, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 440, sharePercent: 100 }] },
            ],
          },
        })}
      />,
    )

    const othersButtons = screen.getAllByRole('button', { name: /Others/ })
    expect(othersButtons).toHaveLength(1)
    expect(othersButtons[0]).toHaveTextContent('5.0%')

    // Clicking Others opens the drill-down over the same merged slice: 500 €, the 5.0 % row's
    // amount, not the 440 € of the backend's `other` alone.
    fireEvent.click(othersButtons[0])
    expect(screen.getByText(/^500\D+analysis\.drilldown\.holdingCount:1$/)).toBeInTheDocument()
    expect(screen.getByText('iShares Core MSCI World')).toBeInTheDocument()
  })

  it('formats untranslated ISO country codes in the user language via Intl.DisplayNames', () => {
    render(
      <DiversificationSection
        data={data({
          countries: {
            score: 70, effectiveCount: 2.1, targetCount: 3, basis: 'EXPOSURE', classifiedValueEur: 10000, coveragePercent: 100,
            slices: [
              { label: 'US', percent: 90, valueEur: 9000, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 9000, sharePercent: 100 }] },
              { label: 'RO', percent: 10, valueEur: 1000, contributorCount: 1, contributors: [{ ticker: 'IWDA', valueEur: 1000, sharePercent: 100 }] },
            ],
          },
        })}
      />,
    )

    expect(screen.getByText('United States')).toBeInTheDocument()
    // Mocked i18n language is 'fr': RO is missing from LABELS and resolves via Intl.DisplayNames.
    expect(screen.getByText('Roumanie')).toBeInTheDocument()
    expect(screen.queryByText('RO')).not.toBeInTheDocument()
  })

  it('says so plainly when there is nothing to analyse', () => {
    render(<DiversificationSection data={data({ totalValueEur: 0 })} />)
    expect(screen.getByText('analysis.diversification.noHoldings')).toBeInTheDocument()
  })

  it('names the holdings behind a slice once it is selected', () => {
    render(
      <DiversificationSection
        data={data({
          securities: [
            { ticker: 'IWDA', name: 'iShares Core MSCI World', accountId: 2, valueEur: 6000 },
            { ticker: 'AAPL', name: 'Apple Inc.', accountId: 3, valueEur: 4000 },
          ],
          countries: {
            score: 70, effectiveCount: 2.1, targetCount: 3, basis: 'EXPOSURE',
            classifiedValueEur: 10000, coveragePercent: 100,
            slices: [{
              label: 'US', percent: 100, valueEur: 10000, contributorCount: 2,
              contributors: [
                { ticker: 'IWDA', valueEur: 6000, sharePercent: 60 },
                { ticker: 'AAPL', valueEur: 4000, sharePercent: 40 },
              ],
            }],
          },
        })}
      />,
    )

    // Closed by default: the panel is an answer to a question, not permanent furniture.
    expect(screen.queryByText('Apple Inc.')).not.toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: /United States/ }))

    // "US 100 %" is not an answer until you can see which lines produced it.
    expect(screen.getByText('iShares Core MSCI World')).toBeInTheDocument()
    expect(screen.getByText('Apple Inc.')).toBeInTheDocument()
  })

  it('closes the panel when the same slice is selected again', () => {
    render(<DiversificationSection data={data()} />)

    const row = () => screen.getByRole('button', { name: /Technology/ })

    fireEvent.click(row())
    expect(screen.getByText('iShares Core MSCI World')).toBeInTheDocument()

    fireEvent.click(row())
    expect(screen.queryByText('iShares Core MSCI World')).not.toBeInTheDocument()
  })

  it('opens the unclassified breakdown from the badge, hides Classify on incomplete composition, and lets the user classify other reasons', () => {
    render(
      <DiversificationSection
        data={data({
          totalValueEur: 10000,
          classifiedValueEur: 9700,
          unclassifiedValueEur: 300,
          coveragePercent: 97,
          unclassified: [],
          sectors: {
            score: 80,
            effectiveCount: 4.8,
            targetCount: 6,
            basis: 'EXPOSURE',
            classifiedValueEur: 4000,
            unclassifiedValueEur: 6000,
            coveragePercent: 40,
            slices: [
              {
                label: 'technology',
                percent: 100,
                valueEur: 4000,
                contributorCount: 1,
                contributors: [{ ticker: 'PARTIAL', valueEur: 4000, sharePercent: 100 }],
              },
            ],
            unclassified: [
              {
                ticker: 'PARTIAL',
                isin: 'LU2090062436',
                name: 'Partial Thematic ETF',
                accountId: 2,
                accountName: 'PEA BoursoBank',
                totalValueEur: 10000,
                unclassifiedValueEur: 6000,
                unclassifiedPercent: 60,
                reason: 'INCOMPLETE_COMPOSITION',
              },
            ],
          },
          countries: {
            score: 70,
            effectiveCount: 2.1,
            targetCount: 3,
            basis: 'EXPOSURE',
            classifiedValueEur: 9700,
            unclassifiedValueEur: 300,
            coveragePercent: 97,
            slices: [
              {
                label: 'US',
                percent: 100,
                valueEur: 9700,
                contributorCount: 1,
                contributors: [{ ticker: 'PARTIAL', valueEur: 9700, sharePercent: 100 }],
              },
            ],
            unclassified: [
              {
                ticker: 'PSOTHER',
                isin: 'FR0000121014',
                name: 'Synthetic Holding',
                accountId: 3,
                accountName: 'Compte Titres',
                totalValueEur: 300,
                unclassifiedValueEur: 300,
                unclassifiedPercent: 100,
                reason: 'NO_DATA',
              },
            ],
          },
        })}
      />,
    )

    // Each axis opens its own unplaced amount; the hero no longer repeats it: no button but the
    // axes' names an unplaced amount.
    expect(
      screen.queryByRole('button', { name: /^analysis\.diversification\.unclassified(?!AxisAria)/ }),
    ).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: /unclassifiedAxisAria.*countries/ }))

    expect(screen.getByText('analysis.diversification.unclassifiedDialogTitle')).toBeInTheDocument()
    expect(screen.getByText('Synthetic Holding')).toBeInTheDocument()
    expect(screen.getByText('FR0000121014')).toBeInTheDocument()
    expect(screen.getByText('Compte Titres')).toBeInTheDocument()
    expect(
      screen.getByText('analysis.diversification.unclassifiedReasons.NO_DATA'),
    ).toBeInTheDocument()

    // The arrows move between the axes (one Tab stop), and the chosen one opens on activation.
    const countriesTab = screen.getByRole('tab', { name: /analysis.diversification.countries/ })
    const sectorsTab = screen.getByRole('tab', { name: /analysis.diversification.sectors/ })
    countriesTab.focus()
    fireEvent.keyDown(countriesTab, { key: 'ArrowLeft' })
    expect(sectorsTab).toHaveFocus()
    fireEvent.click(sectorsTab)
    expect(screen.getByText('Partial Thematic ETF')).toBeInTheDocument()
    expect(screen.getByText('LU2090062436')).toBeInTheDocument()
    expect(screen.getByText('PEA BoursoBank')).toBeInTheDocument()
    expect(
      screen.getByText('analysis.diversification.unclassifiedReasons.INCOMPLETE_COMPOSITION'),
    ).toBeInTheDocument()
    // INCOMPLETE_COMPOSITION hides "Classify" (which would overwrite the whole ETF) and shows a hint.
    // At body size, not supporting: why a line cannot be placed is the part to read.
    const dialogHint = screen.getByText('analysis.diversification.incompleteCompositionHint')
    expect(dialogHint).toHaveAttribute('data-type', 'body')
    expect(
      screen.queryByRole('button', { name: 'analysis.classification.editAria:PARTIAL' }),
    ).not.toBeInTheDocument()

    // Switch back to countries and click "Classify" on the NO_DATA holding.
    fireEvent.click(countriesTab)
    fireEvent.click(
      screen.getByRole('button', { name: 'analysis.classification.editAria:PSOTHER' }),
    )
    expect(screen.getByText('analysis.classification.title')).toBeInTheDocument()
  })

  it('breaks equal classifiedValueEur ties by lower unclassifiedValueEur to match the backend', () => {
    expect(
      headlineAxis(
        data({
          totalValueEur: 200.01,
          classifiedValueEur: 100,
          unclassifiedValueEur: 99.99,
          coveragePercent: 50,
          unclassified: [],
          sectors: {
            score: 50,
            effectiveCount: 1,
            targetCount: 6,
            basis: 'MIXED',
            classifiedValueEur: 100,
            unclassifiedValueEur: 100,
            coveragePercent: 50,
            slices: [
              {
                label: 'technology',
                percent: 100,
                valueEur: 100,
                contributorCount: 1,
                contributors: [{ ticker: 'A', valueEur: 100, sharePercent: 100 }],
              },
            ],
            unclassified: [
              {
                ticker: 'SINGLE100',
                name: 'Sector Unclassified Holding',
                accountId: 2,
                totalValueEur: 100,
                unclassifiedValueEur: 100,
                unclassifiedPercent: 100,
                reason: 'NO_DATA',
              },
            ],
          },
          countries: {
            score: 50,
            effectiveCount: 1,
            targetCount: 3,
            basis: 'MIXED',
            classifiedValueEur: 100,
            unclassifiedValueEur: 99.99,
            coveragePercent: 50,
            slices: [
              {
                label: 'US',
                percent: 100,
                valueEur: 100,
                contributorCount: 1,
                contributors: [{ ticker: 'B', valueEur: 100, sharePercent: 100 }],
              },
            ],
            unclassified: [
              {
                ticker: 'THIRD1',
                name: 'Country Unclassified Holding',
                accountId: 2,
                totalValueEur: 33.33,
                unclassifiedValueEur: 33.33,
                unclassifiedPercent: 100,
                reason: 'NO_DATA',
              },
            ],
          },
        }),
      ),
      // Both axes have classifiedValueEur = 100, so the tie-breaker picks countries (99.99 < 100).
    ).toBe('countries')
  })

  it('reflects demo classifications on GET /analysis/diversification', () => {
    const overrides = new Map([
      ['FCPE-DEMO', { wealthTier: null, sectorKey: 'technology', countryKey: 'US' }],
    ])
    const updated = applyDemoClassifications(mockDiversification, overrides)

    expect(updated.sectors.unclassified?.some((item) => item.ticker === 'FCPE-DEMO')).toBe(false)
    expect(updated.countries.unclassified?.some((item) => item.ticker === 'FCPE-DEMO')).toBe(false)
    expect(updated.unclassified.some((line) => line.ticker === 'FCPE-DEMO')).toBe(false)
    expect(updated.sectors.unclassifiedValueEur).toBe(3900)
    expect(updated.countries.unclassifiedValueEur).toBe(2400)
    expect(updated.unclassifiedValueEur).toBe(2400)
    expect(updated.classifiedValueEur).toBe(140000)
  })

  it('opens directly on the chosen dimension from a per-axis unclassified badge', () => {
    render(
      <DiversificationSection
        data={data({
          totalValueEur: 10000,
          classifiedValueEur: 10000,
          unclassifiedValueEur: 0,
          coveragePercent: 100,
          unclassified: [],
          sectors: {
            score: 80,
            effectiveCount: 4.8,
            targetCount: 6,
            basis: 'EXPOSURE',
            classifiedValueEur: 4000,
            unclassifiedValueEur: 6000,
            coveragePercent: 40,
            slices: [
              {
                label: 'technology',
                percent: 100,
                valueEur: 4000,
                contributorCount: 1,
                contributors: [{ ticker: 'PARTIAL', valueEur: 4000, sharePercent: 100 }],
              },
            ],
            unclassified: [
              {
                ticker: 'PARTIAL',
                isin: 'LU2090062436',
                name: 'Partial Thematic ETF',
                accountId: 2,
                accountName: 'PEA BoursoBank',
                totalValueEur: 10000,
                unclassifiedValueEur: 6000,
                unclassifiedPercent: 60,
                reason: 'INCOMPLETE_COMPOSITION',
              },
            ],
          },
        })}
      />,
    )

    // Even when headline coverage is 100% (countries fully covered), the sectors axis badge opens its list.
    fireEvent.click(
      screen.getByRole('button', {
        name: 'analysis.diversification.unclassifiedAxisAria:analysis.diversification.sectors',
      }),
    )

    expect(screen.getByText('Partial Thematic ETF')).toBeInTheDocument()
    expect(screen.getByText('PEA BoursoBank')).toBeInTheDocument()
  })

  it('hides the pencil and explains partial composition in UnclassifiedList, while keeping it for missing profiles', () => {
    render(
      <DiversificationSection
        data={data({
          totalValueEur: 16000,
          classifiedValueEur: 10000,
          unclassifiedValueEur: 6000,
          coveragePercent: 62.5,
          unclassified: [
            {
              ticker: 'ETF-PARTIAL',
              isin: 'LU2090062436',
              name: 'Partial Thematic ETF',
              accountId: 2,
              accountName: 'PEA BoursoBank',
              valueEur: 6000,
              sectorMissing: true,
              countryMissing: false,
              profileLooked: true,
            },
            {
              ticker: 'FCPE-NOPROF',
              isin: null,
              name: 'Actions Monde (FCPE)',
              accountId: 3,
              accountName: 'Compte Titres',
              valueEur: 4000,
              sectorMissing: true,
              countryMissing: true,
              profileLooked: false,
            },
            {
              ticker: 'ETF-MIXED',
              isin: 'IE00B4L5Y983',
              name: 'Mixed Reason ETF',
              accountId: 2,
              accountName: 'PEA BoursoBank',
              valueEur: 2000,
              sectorMissing: true,
              countryMissing: true,
              profileLooked: true,
            },
          ],
          sectors: {
            score: 80,
            effectiveCount: 4.8,
            targetCount: 6,
            basis: 'EXPOSURE',
            classifiedValueEur: 6100,
            unclassifiedValueEur: 9900,
            coveragePercent: 38.1,
            slices: [
              {
                label: 'technology',
                percent: 100,
                valueEur: 6100,
                contributorCount: 1,
                contributors: [{ ticker: 'IWDA', valueEur: 6100, sharePercent: 100 }],
              },
            ],
            unclassified: [
              {
                ticker: 'FCPE-NOPROF',
                isin: null,
                name: 'Actions Monde (FCPE)',
                accountId: 3,
                accountName: 'Compte Titres',
                totalValueEur: 4000,
                unclassifiedValueEur: 4000,
                unclassifiedPercent: 100,
                reason: 'NO_PROFILE',
              },
              {
                ticker: 'ETF-PARTIAL',
                isin: 'LU2090062436',
                name: 'Partial Thematic ETF',
                accountId: 2,
                accountName: 'PEA BoursoBank',
                totalValueEur: 6000,
                unclassifiedValueEur: 3900,
                unclassifiedPercent: 65,
                reason: 'INCOMPLETE_COMPOSITION',
              },
              {
                ticker: 'ETF-MIXED',
                isin: 'IE00B4L5Y983',
                name: 'Mixed Reason ETF',
                accountId: 2,
                accountName: 'PEA BoursoBank',
                totalValueEur: 2000,
                unclassifiedValueEur: 1200,
                unclassifiedPercent: 60,
                reason: 'INCOMPLETE_COMPOSITION',
              },
            ],
          },
          countries: {
            score: 70,
            effectiveCount: 2.1,
            targetCount: 3,
            basis: 'EXPOSURE',
            classifiedValueEur: 10000,
            unclassifiedValueEur: 6000,
            coveragePercent: 62.5,
            slices: [
              {
                label: 'US',
                percent: 100,
                valueEur: 10000,
                contributorCount: 1,
                contributors: [{ ticker: 'IWDA', valueEur: 10000, sharePercent: 100 }],
              },
            ],
            unclassified: [
              {
                ticker: 'FCPE-NOPROF',
                isin: null,
                name: 'Actions Monde (FCPE)',
                accountId: 3,
                accountName: 'Compte Titres',
                totalValueEur: 4000,
                unclassifiedValueEur: 4000,
                unclassifiedPercent: 100,
                reason: 'NO_PROFILE',
              },
              {
                ticker: 'ETF-MIXED',
                isin: 'IE00B4L5Y983',
                name: 'Mixed Reason ETF',
                accountId: 2,
                accountName: 'PEA BoursoBank',
                totalValueEur: 2000,
                unclassifiedValueEur: 2000,
                unclassifiedPercent: 100,
                reason: 'NO_DATA',
              },
            ],
          },
        })}
      />,
    )

    // Partial-composition-only line: no Classify button, the reason at body size instead.
    // The row is the action: a line it cannot help is not a button at all.
    expect(screen.queryByRole('button', { name: /Partial Thematic ETF/ })).not.toBeInTheDocument()
    const hints = screen.getAllByText('analysis.diversification.incompleteCompositionHint')
    expect(hints).toHaveLength(1)
    expect(hints[0]).toHaveAttribute('data-type', 'body')

    // Missing-profile line: Classify is there and opens the classification dialog.
    const editBtn = screen.getByRole('button', { name: /Actions Monde \(FCPE\)/ })
    expect(editBtn).toBeInTheDocument()

    // Mixed-reason line (partial sectors, NO_DATA countries): Classify stays for the NO_DATA axis.
    expect(screen.getByRole('button', { name: /Mixed Reason ETF/ })).toBeInTheDocument()

    fireEvent.click(editBtn)
    expect(screen.getByText('analysis.classification.title')).toBeInTheDocument()
  })
})
