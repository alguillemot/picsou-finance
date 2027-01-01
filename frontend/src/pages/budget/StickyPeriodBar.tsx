import { useEffect, useRef, type ReactNode } from 'react'
import { useKeepPlace } from '@/hooks/use-keep-place'
import { useStuck } from '@/hooks/use-stuck'
import { cn } from '@/lib/utils'
import type { CashflowPeriod } from '@/types/api'
import { useBudgetPeriod } from './BudgetPeriodContext'
import { PeriodNavigator } from './PeriodNavigator'

/**
 * The line that holds a page's period navigator and stays at the top of the content area while the
 * page scrolls, so two periods of one card can be compared without going back up. It must be a
 * direct child of the element that spans the whole page: a sticky box leaves with its parent.
 * `picsou-sticky-period` also keeps what takes the focus from stopping under the bar (`index.css`).
 */
export function StickyPeriodBar({ leading, period, from, to }: {
  /** What starts the line, before the navigator at its end. */
  leading?: ReactNode
  period: CashflowPeriod
  from?: string
  to?: string
}) {
  const { setAnchor } = useBudgetPeriod()
  const [marker, stuck] = useStuck()
  const bar = useRef<HTMLDivElement>(null)
  const keepPlace = useKeepPlace()

  // The page's controls keep that far from the top when they take the focus (`index.css`).
  useEffect(() => {
    const el = bar.current
    if (!el || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => {
      el.parentElement?.style.setProperty('--picsou-period-bar-height', `${el.offsetHeight}px`)
    })
    observer.observe(el)
    return () => observer.disconnect()
  }, [])

  return (
    <>
      {/* Where the bar rests: once this leaves the scroll area, the bar sticks. Out of the flow, so
          the page's gap does not count it. */}
      <div ref={marker} aria-hidden className="pointer-events-none absolute -mt-2 size-px" />
      <div
        ref={bar}
        className={cn(
          // It bleeds over the page's gutters and pads back, so a card's focus ring does not show
          // beside it; -my-2 gives back its own block padding.
          'picsou-sticky-period sticky top-0 z-10 -mx-4 -my-2 flex flex-wrap items-center justify-between gap-x-4 gap-y-2 px-4 py-2 md:-mx-6 md:px-6 lg:-mx-8 lg:px-8',
          // Only then a ground, which would hide Christmas mode's snow at rest, and a drawn rule: a
          // border would push the page down by its pixel.
          stuck && 'bg-[var(--color-background-surface)] shadow-[0_1px_0_var(--color-border)]',
        )}
      >
        {leading}
        <div className="ms-auto">
          <PeriodNavigator
            period={period}
            from={from}
            to={to}
            onAnchorChange={(anchor) => {
              if (bar.current) keepPlace(bar.current)
              setAnchor(anchor)
            }}
          />
        </div>
      </div>
    </>
  )
}
