import '@testing-library/jest-dom/vitest'
import { cloneElement, type ReactElement } from 'react'
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { fireEvent, render, screen, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { ProjectionSection } from './ProjectionSection'
import type { Projection, ProjectionScenario } from '@/types/api'

/** A figure of the two cards beside the chart, by the id it carries. */
const fact = (id: string) => document.querySelector(`[data-fact="${id}"]`)

/** An explanation kept behind an info icon: in the page, but in the tip's hidden text. */
const behindInfoIcon = (text: string | RegExp) => screen.getByText(text).closest('[hidden]')

function renderProjection() {
  return render(
    <MemoryRouter>
      <ProjectionSection />
    </MemoryRouter>,
  )
}

const useProjection = vi.fn()
vi.mock('@/features/analysis/hooks', () => ({
  useProjection: (years: number) => useProjection(years),
  // Stubbed identity: the chart is mocked out below, so only the hook's presence matters here.
  useProjectionDateLabel: () => (date: string) => ({ date, age: null }),
}))

const goalsData = vi.fn<() => unknown[]>(() => [])
vi.mock('@/features/goals/hooks', () => ({
  useGoals: () => ({ data: goalsData() }),
}))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts && typeof opts === 'object' ? `${key}:${Object.values(opts).join(',')}` : key,
    i18n: { resolvedLanguage: 'fr', language: 'fr' },
  }),
}))

// Recharts measures its container, which jsdom reports as 0x0: given no size it draws nothing, and
// most of these assertions are not about the chart's body. The one that is hands it a size.
let chartSize: { width?: number; height?: number } = {}
vi.mock('@/components/ui/chart', () => ({
  ChartContainer: ({ children }: { children: ReactElement<{ width?: number; height?: number }> }) => (
    <div data-slot="chart">{cloneElement(children, chartSize)}</div>
  ),
  ChartTooltip: () => null,
  ChartTooltipContent: () => null,
}))

/** Two yearly points per scenario, each ending at its own value; contributions are shared. */
function scenario(
  key: ProjectionScenario['key'],
  annualPercent: number,
  final: number,
  contributed = 168400,
): ProjectionScenario {
  return {
    key,
    annualPercent,
    riskyDelta: 0,
    points: [
      { date: '2026-12-31', valueEur: 96400, contributedEur: 96400 },
      { date: '2046-12-31', valueEur: final, contributedEur: contributed },
    ],
  }
}

function projection(overrides: Partial<Projection> = {}): Projection {
  return {
    baseValueEur: 96400,
    monthlyInflowEur: 300,
    years: 20,
    allocation: [],
    // Blended rates, not headline assumptions: what a scenario works out to depends on where the
    // money sits, so the payload carries the number and the client never restates it.
    scenarios: [
      scenario('PESSIMISTIC', 4.4, 342078.4),
      scenario('CAUTIOUS', 5.6, 417211),
      scenario('REFERENCE', 6.4, 475633.28),
      scenario('OPTIMISTIC', 8.2, 640933.1),
    ],
    ...overrides,
  }
}

describe('ProjectionSection', () => {
  beforeEach(() => {
    useProjection.mockReturnValue({ data: projection() })
    goalsData.mockReturnValue([])
  })

  it('opens on the reference amount at the horizon, to the thousand, and the range around it', () => {
    renderProjection()

    expect(screen.getByRole('heading', { name: 'analysis.projection.resultTitle:20' })).toBeInTheDocument()
    // "About 475 633 euros" would claim a precision the assumed rate cannot have.
    expect(fact('result')).toHaveTextContent(/^476\s000\s\u20ac$/)
    // From the lowest scenario to the highest.
    expect(fact('range')).toHaveTextContent(/^analysis\.projection\.rangeLine:342\s000\s\u20ac,641\s000\s\u20ac$/)
  })

  it('gives what is paid in each month and in total, to the euro', () => {
    renderProjection()

    expect(fact('monthly')).toHaveTextContent(/^300\s\u20acanalysis\.projection\.perMonth$/)
    // Known amounts, not projected ones: they keep every euro.
    expect(fact('contributed')).toHaveTextContent(/^analysis\.projection\.contributedTotal:168\s400\s\u20ac,20$/)
    // The total counts what is already invested: without it in view, 300 a month over twenty years
    // would seem to make 168 400 rather than 72 000. What it leaves out is one tap away.
    expect(fact('base')).toHaveTextContent(/^analysis\.projection\.alreadyInvested:96\s400\s\u20ac$/)
    expect(behindInfoIcon('analysis.projection.baseHelp')).not.toBeNull()
  })

  it('leaves out the starting point when nothing is invested yet', () => {
    useProjection.mockReturnValue({ data: projection({ baseValueEur: 0 }) })
    renderProjection()

    expect(fact('base')).toBeNull()
    expect(fact('contributed')).not.toBeNull()
  })

  it('writes neither a starting point nor a total for a few cents', () => {
    useProjection.mockReturnValue({
      data: projection({ baseValueEur: 0.3, monthlyInflowEur: 0, scenarios: [scenario('REFERENCE', 6.4, 1, 0.6)] }),
    })
    renderProjection()

    expect(fact('base')).toBeNull()
    expect(fact('contributed')).toBeNull()
  })

  it('names the horizon of the amounts on screen, not the one still loading', () => {
    // The previous answer stays up meanwhile: under "in 30 years" its amounts would be false.
    renderProjection()
    fireEvent.click(screen.getByRole('radio', { name: 'analysis.projection.years:30' }))

    expect(useProjection).toHaveBeenLastCalledWith(30)
    expect(screen.getByRole('heading', { name: 'analysis.projection.resultTitle:20' })).toBeInTheDocument()
    expect(fact('contributed')).toHaveTextContent(/,20$/)
  })

  it('keeps the rates and the method behind the info icon, each said once', () => {
    renderProjection()

    const help = /^analysis\.projection\.scopeHelp analysis\.projection\.rateHelp:6\.4% analysis\.projection\.rangeHelp:4\.4%,8\.2% analysis\.projection\.howBody$/
    expect(behindInfoIcon(help)).not.toBeNull()
    expect(screen.queryByText(/^analysis\.projection\.scenarios\./)).not.toBeInTheDocument()
  })

  it('names one reference curve and one range, not four lines to tell apart', () => {
    renderProjection()

    const legend = screen.getByText('analysis.projection.series.reference').closest('ul')!
    expect(within(legend).getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      'analysis.projection.series.reference',
      'analysis.projection.series.range',
      'analysis.projection.series.gains',
      'analysis.projection.contributed',
    ])
    // No per-scenario switches any more: the range replaced the need to hide three curves to
    // compare two.
    expect(screen.queryByRole('button', { pressed: true })).not.toBeInTheDocument()
  })

  it('fills the chart from the axis to the curve, the gains standing on the payments', () => {
    chartSize = { width: 800, height: 320 }
    const { container } = renderProjection()
    chartSize = {}

    const band = (color: string) => container.querySelector(`.recharts-area-area[fill="var(--projection-${color})"]`)!
    /** The corners of an area drawn over two dates, as Recharts writes them. */
    const corners = (color: string) => band(color).getAttribute('d')!.match(/-?[\d.]+,-?[\d.]+/g)!
    const curve = container.querySelector('.recharts-line-curve[stroke="var(--chart-1)"]')!.getAttribute('d')!
    const [, paidEnd] = corners('paid')
    const [, gainEnd] = corners('gain')

    // Opaque, or the card would show through the middle of the chart again.
    expect(band('paid')).toHaveAttribute('fill-opacity', '1')
    expect(band('gain')).toHaveAttribute('fill-opacity', '1')
    // No gap under the curve, and none between the two bands.
    expect(curve.endsWith(gainEnd)).toBe(true)
    expect(corners('gain').slice(2)).toContain(paidEnd)
  })

  it('asks for a plan rather than drawing a flat line at zero', () => {
    useProjection.mockReturnValue({
      data: projection({ baseValueEur: 0, monthlyInflowEur: 0, detectedMonthlyInflowEur: null }),
    })
    renderProjection()

    expect(screen.getByText(/analysis\.projection\.nothingToProject/)).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'analysis.projection.createRecurringLink' })).toHaveAttribute(
      'href',
      '/goals?create=recurring',
    )
    expect(fact('result')).toBeNull()
  })

  it('still projects a portfolio with no recurring plan, and says so', () => {
    useProjection.mockReturnValue({
      data: projection({ monthlyInflowEur: 0, scenarios: [scenario('REFERENCE', 6.4, 300000, 96400)] }),
    })
    renderProjection()

    expect(screen.queryByText(/analysis\.projection\.nothingToProject/)).not.toBeInTheDocument()
    expect(fact('result')).not.toBeNull()
    expect(fact('monthly')).toHaveTextContent(/^0\s\u20ac/)
    // The total would only repeat the starting point: the way to start a plan takes its line.
    expect(fact('base')).toHaveTextContent(/96\s400\s\u20ac$/)
    expect(fact('contributed')).toBeNull()
    expect(screen.getByRole('link', { name: 'analysis.projection.createRecurringLink' })).toHaveAttribute(
      'href',
      '/goals?create=recurring',
    )
  })

  it('offers the three horizons and defaults to twenty years', () => {
    renderProjection()

    expect(screen.getByRole('radio', { name: 'analysis.projection.years:20' })).toBeChecked()
    expect(screen.getByRole('radio', { name: 'analysis.projection.years:10' })).toBeInTheDocument()
    expect(screen.getByRole('radio', { name: 'analysis.projection.years:30' })).toBeInTheDocument()
    expect(useProjection).toHaveBeenCalledWith(20)

    fireEvent.click(screen.getByRole('radio', { name: 'analysis.projection.years:30' }))
    expect(useProjection).toHaveBeenLastCalledWith(30)
  })

  it('switches to the mix and shows where each tier lands against its target', () => {
    useProjection.mockReturnValue({
      data: projection({
        allocation: [
          {
            date: '2026-12-31',
            tiers: [
              { tier: 'REAL_ESTATE', valueEur: 189351, percent: 79.2, targetPercent: 75 },
              { tier: 'EQUITY', valueEur: 42159, percent: 17.6, targetPercent: 18 },
              { tier: 'CRYPTO', valueEur: 7667, percent: 3.2, targetPercent: 5 },
              { tier: 'ALTERNATIVE', valueEur: 0, percent: 0, targetPercent: 2 },
              { tier: 'SAFETY_NET', valueEur: 16101, percent: 0, targetPercent: null },
            ],
          },
          {
            date: '2036-12-31',
            tiers: [
              { tier: 'REAL_ESTATE', valueEur: 189351, percent: 57.0, targetPercent: 75 },
              { tier: 'EQUITY', valueEur: 140000, percent: 37.0, targetPercent: 18 },
              { tier: 'CRYPTO', valueEur: 18000, percent: 5.0, targetPercent: 5 },
              { tier: 'ALTERNATIVE', valueEur: 0, percent: 0, targetPercent: null },
              { tier: 'SAFETY_NET', valueEur: 16101, percent: 1.0, targetPercent: null },
            ],
          },
        ],
      }),
    })
    renderProjection()

    fireEvent.click(screen.getByRole('radio', { name: 'analysis.projection.views.allocation' }))

    // The answer the wealth curve could not give: property drifts away from its target while
    // alternatives, which no plan funds, stay at zero however long the horizon.
    expect(screen.getByText('79.2%')).toBeInTheDocument()
    expect(screen.getByText('57.0%')).toBeInTheDocument()
    // A projected amount is rounded like every other one on the tab.
    expect(screen.getByText(/^189\s000\s\u20ac$/)).toBeInTheDocument()
    // The cushion is measured in euros against an absolute target, so it has no share to compare;
    // a tier without a target says so in words rather than with a dash.
    expect(screen.getByText('analysis.projection.targetInEuros')).toBeInTheDocument()
    expect(screen.getByText('analysis.projection.noTarget')).toBeInTheDocument()
  })

  it('renders the mix when the API omits a null target, as it actually does', () => {
    // The regression. The backend declares targetPercent nullable for the cushion, but the API
    // omits null fields: a null is not sent as null -- it is not sent at all. Every fixture here
    // wrote `targetPercent: null`, describing the DTO rather than the response, so `=== null`
    // passed in tests and threw in the browser.
    useProjection.mockReturnValue({
      data: projection({
        allocation: [
          {
            date: '2026-12-31',
            tiers: [
              { tier: 'EQUITY', valueEur: 42159, percent: 72.4, targetPercent: 18 },
              // No targetPercent key at all, exactly as the API sends it.
              { tier: 'SAFETY_NET', valueEur: 16101, percent: 27.6 },
            ],
          },
          {
            date: '2036-12-31',
            tiers: [
              { tier: 'EQUITY', valueEur: 140000, percent: 89.7, targetPercent: 18 },
              { tier: 'SAFETY_NET', valueEur: 16101, percent: 10.3 },
            ],
          },
        ] as never,
      }),
    })
    renderProjection()

    fireEvent.click(screen.getByRole('radio', { name: 'analysis.projection.views.allocation' }))

    expect(screen.getByText('89.7%')).toBeInTheDocument()
    expect(screen.getByText('analysis.projection.targetInEuros')).toBeInTheDocument()
  })

  it('applies a custom annual rate as it is typed, refuses one it cannot read, and drops it when emptied', () => {
    renderProjection()

    const input = screen.getByRole('textbox', { name: /analysis\.projection\.customRateLabel/ })

    fireEvent.change(input, { target: { value: '12,5' } })
    expect(screen.getByText('analysis.projection.series.custom')).toBeInTheDocument()
    expect(screen.getByText(/^analysis\.projection\.customRateResult:20,/)).toBeInTheDocument()

    fireEvent.change(input, { target: { value: '150' } })
    expect(screen.getByText('analysis.projection.customRateInvalid')).toBeInTheDocument()
    expect(screen.queryByText('analysis.projection.series.custom')).not.toBeInTheDocument()

    fireEvent.change(input, { target: { value: '' } })
    expect(screen.queryByText('analysis.projection.series.custom')).not.toBeInTheDocument()
    expect(screen.queryByText('analysis.projection.customRateInvalid')).not.toBeInTheDocument()
  })

  it('offers no plan and no suggestion once recurring goals feed the projection', () => {
    useProjection.mockReturnValue({
      data: projection({
        monthlyInflowEur: 300,
        detectedMonthlyInflowEur: 200,
        detectedInflowActiveMonths: 3,
        detectedInflowAccountId: 2,
      }),
    })
    renderProjection()

    expect(screen.queryByRole('link', { name: 'analysis.projection.createRecurringLink' })).not.toBeInTheDocument()
    expect(screen.queryByText(/analysis\.projection\.detected/)).not.toBeInTheDocument()
  })

  it('suggests the detected amount with a prefilled plan, and no second empty one, at 0 EUR a month', () => {
    useProjection.mockReturnValue({
      data: projection({
        monthlyInflowEur: 0,
        detectedMonthlyInflowEur: 200,
        detectedInflowActiveMonths: 2,
        detectedInflowAccountId: 2,
      }),
    })
    renderProjection()

    expect(screen.getByText(/^analysis\.projection\.detected:200\s\u20ac$/)).toBeInTheDocument()
    const links = screen.getAllByRole('link', { name: 'analysis.projection.createRecurringLink' })
    expect(links).toHaveLength(1)
    expect(links[0]).toHaveAttribute('href', '/goals?create=recurring&amount=200&accountId=2')
  })

  it('also suggests the detected amount when existing recurring goals are significantly lower', () => {
    useProjection.mockReturnValue({
      data: projection({
        monthlyInflowEur: 100,
        detectedMonthlyInflowEur: 300,
        detectedInflowActiveMonths: 4,
        detectedInflowAccountId: 5,
      }),
    })
    renderProjection()

    expect(screen.getByRole('link', { name: 'analysis.projection.createRecurringLink' })).toHaveAttribute(
      'href',
      '/goals?create=recurring&amount=300&accountId=5',
    )
  })

  it('displays the member-weighted detected amount while prefilling the unweighted account amount', () => {
    useProjection.mockReturnValue({
      data: projection({
        monthlyInflowEur: 0,
        detectedMonthlyInflowEur: 200,
        detectedInflowPrefillAmountEur: 400,
        detectedInflowActiveMonths: 3,
        detectedInflowAccountId: 2,
      }),
    })
    renderProjection()

    expect(screen.getByText(/^analysis\.projection\.detected:200\s\u20ac$/)).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'analysis.projection.createRecurringLink' })).toHaveAttribute(
      'href',
      '/goals?create=recurring&amount=400&accountId=2',
    )
  })

  it('gives the total of a plan that has not started yet, and says when it does', () => {
    // Nothing this month, but the backend already counts the plan from its start date.
    useProjection.mockReturnValue({ data: projection({ monthlyInflowEur: 0 }) })
    goalsData.mockReturnValue([
      { id: 7, name: 'PEA', type: 'RECURRING_INVESTMENT', startDate: '2999-01-01', endDate: null },
    ])
    renderProjection()

    expect(fact('monthly')).toHaveTextContent(/^0\s\u20ac/)
    expect(fact('contributed')).toHaveTextContent(/contributedTotal:168\s400\s\u20ac,20$/)
    expect(screen.getByText(/analysis\.projection\.planUpcoming:PEA/)).toBeInTheDocument()
  })

  it('keeps the total beside monthly payments that are not part of it', () => {
    // A property fund: the backend counts the plan in the month, but not in what is projected.
    useProjection.mockReturnValue({
      data: projection({ monthlyInflowEur: 200, scenarios: [scenario('REFERENCE', 6.35, 330000, 96400)] }),
    })
    renderProjection()

    expect(fact('monthly')).toHaveTextContent(/^200\s\u20ac/)
    // The same amount as the starting point: the payments add nothing to it.
    expect(fact('contributed')).toHaveTextContent(/contributedTotal:96\s400\s\u20ac,20$/)
  })

  // A plan whose end date has passed pays nothing, so the projection shows 0 \u20ac a month. Before,
  // it then offered to create a plan, and the member made a second one for the same money.
  it('points at an ended plan instead of offering to create another one', () => {
    useProjection.mockReturnValue({
      data: projection({ monthlyInflowEur: 0, detectedMonthlyInflowEur: null }),
    })
    goalsData.mockReturnValue([
      {
        id: 7,
        name: 'PEA',
        type: 'RECURRING_INVESTMENT',
        startDate: '2019-11-29',
        endDate: '2019-11-30',
      },
    ])

    renderProjection()

    expect(screen.getByText(/analysis\.projection\.planEnded:PEA/)).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'analysis.projection.editPlanLink' })).toHaveAttribute(
      'href',
      '/goals?edit=7',
    )
    expect(screen.queryByRole('link', { name: 'analysis.projection.createRecurringLink' })).not.toBeInTheDocument()
  })
})
