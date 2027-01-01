import { act, render } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useStuck } from './use-stuck'

let notify: (entry: { isIntersecting: boolean; top: number }) => void
let root: Element | Document | null | undefined

beforeEach(() => {
  vi.stubGlobal('IntersectionObserver', class {
    constructor(callback: (entries: unknown[]) => void, options: IntersectionObserverInit) {
      root = options.root
      notify = ({ isIntersecting, top }) =>
        callback([{ isIntersecting, boundingClientRect: { top }, rootBounds: { top: 50 } }])
    }
    observe() {}
    disconnect() {}
  })
})
afterEach(() => vi.unstubAllGlobals())

function Line({ active }: { active?: boolean }) {
  const [marker, stuck] = useStuck(active)
  return <div data-testid="scroller" style={{ overflowY: 'auto' }}><div ref={marker} />{stuck ? 'stuck' : 'resting'}</div>
}

describe('useStuck', () => {
  it('says the line left its place once the marker passes above the scroll area', () => {
    const { container, getByTestId } = render(<Line />)
    expect(root).toBe(getByTestId('scroller'))
    act(() => notify({ isIntersecting: false, top: 40 }))
    expect(container.textContent).toBe('stuck')
    act(() => notify({ isIntersecting: true, top: 60 }))
    expect(container.textContent).toBe('resting')
  })

  it('does not take a marker still below the screen for a stuck line', () => {
    const { container } = render(<Line />)
    act(() => notify({ isIntersecting: false, top: 900 }))
    expect(container.textContent).toBe('resting')
  })

  it('never says so while inactive', () => {
    const { container, rerender } = render(<Line active />)
    act(() => notify({ isIntersecting: false, top: 40 }))
    rerender(<Line active={false} />)
    expect(container.textContent).toBe('resting')
  })
})
