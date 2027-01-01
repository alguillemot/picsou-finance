import { useCallback, useEffect, useRef } from 'react'
import { scrollParent } from '@/lib/scroll-parent'

const titleOf = (card: HTMLElement) => card.querySelector('h2, h3')?.textContent

/**
 * Keeps the card being read where it is while the page takes other content: call the returned
 * function with the bar that covers the top of the page, right before the change. The card that
 * shows most under the bar goes back to its height on screen each time the page is laid out again,
 * or the next one if the change removed it, until the member scrolls or uses the page. Changes in
 * a row keep the place of the first one, so a month too short to hold it does not lose it for the
 * next.
 *
 * The browser's own scroll anchoring is not relied on: not every browser has it, and it picks its
 * anchor among content that may be what leaves.
 */
export function useKeepPlace() {
  const release = useRef<(() => void) | undefined>(undefined)
  useEffect(() => () => release.current?.(), [])

  return useCallback((bar: HTMLElement) => {
    if (release.current) return
    const page = bar.parentElement
    const scroller = scrollParent(bar)
    if (!page || !scroller || typeof ResizeObserver === 'undefined') return

    const under = bar.getBoundingClientRect().bottom
    const end = scroller.getBoundingClientRect().bottom
    const all = () => [...page.querySelectorAll<HTMLElement>('.astryx-card')]
    const cards = all().map((card) => {
      const { top, bottom } = card.getBoundingClientRect()
      const shown = Math.min(bottom, end) - Math.max(top, under)
      return { card, title: titleOf(card), top, rank: shown > 0 ? shown : bottom > under ? 0 : -1 }
    })
    // The page still starts with its first card: nothing above it can leave or come.
    if (cards.length === 0 || cards[0].top >= under) return
    // The most visible first; then the ones still below, and those already passed as a last resort.
    cards.sort((a, b) => b.rank - a.rank)

    let own = scroller.scrollTop
    const { clientWidth, clientHeight } = scroller
    const observer = new ResizeObserver(() => {
      // A phone turned or a window resized: the recorded heights belong to another screen.
      if (scroller.clientWidth !== clientWidth || scroller.clientHeight !== clientHeight) {
        release.current?.()
        return
      }
      const kept = cards.find((held) => {
        // An empty month takes a card away and the next one draws it anew: same title, same card.
        if (!held.card.isConnected && held.title) {
          held.card = all().find((card) => titleOf(card) === held.title) ?? held.card
        }
        return held.card.isConnected
      })
      if (!kept) return
      scroller.scrollTop += kept.card.getBoundingClientRect().top - kept.top
      // Read back: the browser stops at the end of a page that got shorter.
      own = scroller.scrollTop
    })
    const onScroll = () => {
      const { scrollTop, scrollHeight } = scroller
      // A page that got shorter is pulled back to its end, and Safari says so before the observer
      // runs: a step up that lands on the very end is not the member's.
      const pulledBack = scrollTop < own && scrollHeight - scroller.clientHeight - scrollTop <= 1
      if (Math.abs(scrollTop - own) > 1 && !pulledBack) release.current?.()
    }
    // Using a card may change its size: the page then grows under the control, as it always does.
    const onUse = (event: Event) => {
      if (!bar.contains(event.target as Node)) release.current?.()
    }
    const anchoring = scroller.style.overflowAnchor
    // One of the two at a time, or the page would be corrected twice.
    scroller.style.overflowAnchor = 'none'
    scroller.addEventListener('scroll', onScroll, { passive: true })
    page.addEventListener('pointerdown', onUse)
    page.addEventListener('keydown', onUse)
    observer.observe(page)
    release.current = () => {
      observer.disconnect()
      scroller.removeEventListener('scroll', onScroll)
      page.removeEventListener('pointerdown', onUse)
      page.removeEventListener('keydown', onUse)
      scroller.style.overflowAnchor = anchoring
      release.current = undefined
    }
  }, [])
}
