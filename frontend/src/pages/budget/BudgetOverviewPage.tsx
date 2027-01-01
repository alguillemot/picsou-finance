import { useEffect, useRef } from 'react'
import { useCashflowFlow } from '@/features/budget/hooks'
import { trackFeature } from '@/lib/telemetry'
import { SPENDING_SECTION_ID } from './budget-nav'
import { useBudgetPeriod } from './BudgetPeriodContext'
import { OverviewTab } from './OverviewTab'
import { SpendingSection } from './SpendingSection'
import { StickyPeriodBar } from './StickyPeriodBar'

/**
 * `/budget` index, the "This month" tab: the month's recap, then where the money went. The cash
 * flow had a tab of its own; it answers the same question about the same month. The period navigator
 * moves every card, so it stays on screen while the page scrolls.
 */
export function BudgetOverviewPage() {
  const { anchor } = useBudgetPeriod()
  const { data: cycle } = useCashflowFlow('CYCLE', anchor)
  const tracked = useRef(false)
  useEffect(() => {
    if (tracked.current) return
    tracked.current = true
    trackFeature('budget_viewed')
  }, [])

  return (
    <div className="flex flex-col gap-4">
      <StickyPeriodBar period="CYCLE" from={cycle?.from} to={cycle?.to} />
      <div className="flex flex-col gap-8">
        <OverviewTab />
        <div id={SPENDING_SECTION_ID} className="scroll-mt-16">
          <SpendingSection />
        </div>
      </div>
    </div>
  )
}
