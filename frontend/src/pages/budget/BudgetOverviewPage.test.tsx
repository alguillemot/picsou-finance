import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'

const trackFeature = vi.hoisted(() => vi.fn())
vi.mock('@/lib/telemetry', () => ({ trackFeature }))
const setAnchor = vi.hoisted(() => vi.fn())
const useCashflowFlow = vi.hoisted(() => vi.fn(() => ({ data: { from: '2018-01-01', to: '2018-01-31' } })))
vi.mock('./BudgetPeriodContext', () => ({ useBudgetPeriod: () => ({ anchor: '2018-01-01', setAnchor }) }))
vi.mock('@/features/budget/hooks', () => ({ useCashflowFlow }))
vi.mock('./PeriodNavigator', () => ({
  PeriodNavigator: ({ from, to, onAnchorChange }: { from: string; to: string; onAnchorChange: (day: string) => void }) => (
    <button onClick={() => onAnchorChange('2017-12-31')}>{`${from} to ${to}`}</button>
  ),
}))
vi.mock('./OverviewTab', () => ({ OverviewTab: () => <div>Budget overview</div> }))
vi.mock('./SpendingSection', () => ({ SpendingSection: () => <div>Month spending</div> }))

const { BudgetOverviewPage } = await import('./BudgetOverviewPage')

describe('BudgetOverviewPage telemetry', () => {
  it('tracks one payload-free view event per mount', () => {
    const view = render(<BudgetOverviewPage />)
    view.rerender(<BudgetOverviewPage />)

    expect(trackFeature).toHaveBeenCalledTimes(1)
    expect(trackFeature).toHaveBeenCalledWith('budget_viewed')
    expect(JSON.stringify(trackFeature.mock.calls)).toBe(JSON.stringify([['budget_viewed']]))
  })
})

describe('BudgetOverviewPage layout', () => {
  it('puts the month spending under the recap, where the net card scrolls to', () => {
    render(<BudgetOverviewPage />)

    const recap = screen.getByText('Budget overview')
    const spending = screen.getByText('Month spending')
    expect(recap.compareDocumentPosition(spending) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(spending.closest('#budget-spending')).not.toBeNull()
  })
})

describe('BudgetOverviewPage period', () => {
  beforeEach(() => setAnchor.mockClear())

  it('moves the shared anchor from a bar that spans the recap and the spending', () => {
    render(<BudgetOverviewPage />)

    const navigator = screen.getByRole('button', { name: '2018-01-01 to 2018-01-31' })
    expect(useCashflowFlow).toHaveBeenCalledWith('CYCLE', '2018-01-01')
    fireEvent.click(navigator)
    expect(setAnchor).toHaveBeenCalledWith('2017-12-31')

    // A sticky box leaves the screen with its parent: that parent has to hold the whole page.
    const page = navigator.closest('.picsou-sticky-period')!.parentElement!
    expect(page).toContainElement(screen.getByText('Budget overview'))
    expect(page).toContainElement(screen.getByText('Month spending'))
  })
})
