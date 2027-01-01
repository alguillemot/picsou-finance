import { act, fireEvent, render } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useKeepPlace } from './use-keep-place'

// jsdom lays nothing out: the cards sit where `layout` says, less what the page has scrolled.
let relayout: () => void
let disconnected: boolean
let scroller: HTMLElement
let layout: Record<string, number>

beforeEach(() => {
  disconnected = false
  vi.stubGlobal('ResizeObserver', class {
    constructor(callback: () => void) { relayout = callback }
    observe() {}
    disconnect() { disconnected = true }
  })
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    if (this.id === 'bar') return { top: 0, bottom: 50 } as DOMRect
    if (this === scroller) return { top: 0, bottom: 700 } as DOMRect
    const top = (layout[this.id] ?? 0) - scroller.scrollTop
    return { top, bottom: top + 200 } as DOMRect
  })
})
afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

function Page({ past, empty }: { past?: boolean; empty?: boolean }) {
  const keepPlace = useKeepPlace()
  return (
    <div data-testid="scroller" style={{ overflowY: 'auto' }}>
      <div>
        <div id="bar"><button onClick={(e) => keepPlace(e.currentTarget.parentElement!)}>change</button></div>
        <div id="recap" className="astryx-card" />
        {!past && <div id="dues" className="astryx-card" />}
        {!empty && <div id="spending" className="astryx-card"><h2>Spending</h2></div>}
      </div>
    </div>
  )
}

function openAt(scrollTop: number) {
  const view = render(<Page />)
  scroller = view.getByTestId('scroller')
  layout = { recap: 100, dues: 400, spending: 1000 }
  vi.spyOn(scroller, 'clientHeight', 'get').mockReturnValue(500)
  scroller.scrollTop = scrollTop
  return { ...view, change: () => fireEvent.click(view.getByRole('button')) }
}

describe('useKeepPlace', () => {
  it('puts the card being read back where it was when the content above it leaves', () => {
    const { change, rerender } = openAt(900)
    change()
    rerender(<Page past />)
    layout = { recap: 100, spending: 400 }
    act(() => relayout())
    expect(scroller.scrollTop).toBe(300)
  })

  it('holds the next card when the one being read leaves', () => {
    const { change, rerender } = openAt(400)
    change()
    rerender(<Page past />)
    layout = { recap: 100, spending: 700 }
    act(() => relayout())
    expect(scroller.scrollTop).toBe(100)
  })

  it('holds the card that fills the screen, not the one whose end still shows above it', () => {
    const { change } = openAt(540)
    change()
    // The dues, 10 px of which showed under the bar, lost 200 px.
    layout = { recap: 100, dues: 400, spending: 800 }
    act(() => relayout())
    expect(scroller.scrollTop).toBe(340)
  })

  it('finds the place again after a month too short to hold it', () => {
    const { change } = openAt(900)
    change()
    vi.spyOn(scroller, 'scrollHeight', 'get').mockReturnValue(500)
    scroller.scrollTop = 0
    fireEvent.scroll(scroller)
    change()
    act(() => relayout())
    expect(scroller.scrollTop).toBe(900)
  })

  it('finds a card again when an empty month took it away', () => {
    const { change, rerender } = openAt(900)
    change()
    rerender(<Page past empty />)
    change()
    rerender(<Page past />)
    layout = { recap: 100, spending: 400 }
    act(() => relayout())
    expect(scroller.scrollTop).toBe(300)
  })

  it('lets go when the member uses a card, not when they use the bar', () => {
    const { container, getByRole, change } = openAt(900)
    change()
    fireEvent.pointerDown(getByRole('button'))
    expect(disconnected).toBe(false)
    fireEvent.pointerDown(container.querySelector('#recap')!)
    expect(disconnected).toBe(true)
  })

  it('lets go when the screen changes size, as on a phone turned', () => {
    const { change } = openAt(900)
    change()
    vi.spyOn(scroller, 'clientHeight', 'get').mockReturnValue(360)
    layout = { recap: 100, dues: 400, spending: 1400 }
    act(() => relayout())
    expect(scroller.scrollTop).toBe(900)
    expect(disconnected).toBe(true)
  })

  it('leaves the page alone while its first card is whole, even a little scrolled', () => {
    const { change } = openAt(20)
    change()
    expect(scroller.style.overflowAnchor).toBe('')
  })

  it('does not take a shorter page pulled back to its end for the member scrolling', () => {
    const { change, rerender } = openAt(900)
    change()
    rerender(<Page past />)
    layout = { recap: 100, spending: 400 }
    vi.spyOn(scroller, 'scrollHeight', 'get').mockReturnValue(1100)
    scroller.scrollTop = 600
    fireEvent.scroll(scroller)
    expect(disconnected).toBe(false)
    act(() => relayout())
    expect(scroller.scrollTop).toBe(300)
  })

  it('lets go once the member scrolls, and gives the browser its own anchoring back', () => {
    const { change } = openAt(900)
    change()
    expect(scroller.style.overflowAnchor).toBe('none')
    fireEvent.scroll(scroller)
    expect(disconnected).toBe(false)
    vi.spyOn(scroller, 'scrollHeight', 'get').mockReturnValue(2000)
    scroller.scrollTop = 700
    fireEvent.scroll(scroller)
    expect(disconnected).toBe(true)
    expect(scroller.style.overflowAnchor).toBe('')
  })

  it('leaves a page at its top alone', () => {
    const { change } = openAt(0)
    change()
    expect(scroller.style.overflowAnchor).toBe('')
  })
})
