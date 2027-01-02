import '@testing-library/jest-dom/vitest'
import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { FactRow, FactTable } from './FactTable'

describe('FactTable', () => {
  it('sets each value under its own name, on a ground of its own', () => {
    const { container } = render(
      <FactTable label="December">
        <FactRow id="in" label="In" value="1 000" />
        <FactRow id="out" label="Out" value="600" detail="60 % of what came in" />
      </FactTable>,
    )

    expect(container.querySelector('dl')).toHaveAttribute('aria-label', 'December')
    expect(screen.getAllByRole('term').map((term) => term.textContent)).toEqual(['In', 'Out'])
    expect(screen.getAllByRole('definition').map((value) => value.textContent)).toEqual(['1 000', '60060 % of what came in'])
    for (const tile of container.querySelectorAll('[data-fact]')) {
      expect([...tile.children].map((child) => child.tagName)).toEqual(['DT', 'DD'])
      // Two figures share a line only on two grounds.
      expect(tile).toHaveClass('bg-muted')
    }
  })

  it('lays out the figures it shows, and only those', () => {
    const { container } = render(
      <FactTable>
        <FactRow id="rate" label="Rate" value="3 %" />
        {null}
        {false}
        {['a', 'b'].map((id) => <FactRow key={id} id={id} label={id} value="1" />)}
        <FactRow id="note" wide label="Note" value="A sentence of the member's own" />
      </FactTable>,
    )
    const span = (id: string, fit: number) =>
      container.querySelector<HTMLElement>(`[data-fact="${id}"]`)!.style.getPropertyValue(`--span-${fit}`)

    // Five to a line: three figures and the note, which counts for two.
    expect(container.querySelector('dl')!.style.getPropertyValue('--columns-5')).toBe('5')
    expect(['rate', 'a', 'b', 'note'].map((id) => span(id, 5))).toEqual(['1', '1', '1', '2'])
    // Two to a line: the third figure and the note take one each.
    expect(['rate', 'a', 'b', 'note'].map((id) => span(id, 2))).toEqual(['1', '1', '2', '2'])
  })
})
