/** The widest line of tiles, whatever the card's width: past five, a line of figures is a table. */
const MOST_PER_LINE = 5

export interface FactLayout {
  /** Columns of the grid when a line holds at most this many tiles: `columns[3]`. */
  columns: Record<number, number>
  /** Per tile, in order, how many of those columns it takes. */
  spans: Record<number, number>[]
}

const gcd = (a: number, b: number): number => (b === 0 ? a : gcd(b, a % b))
const lcm = (a: number, b: number): number => (a * b) / gcd(a, b)

/**
 * Lays tiles out in full lines, for every number of tiles a line can hold: a hole at the end of the
 * last line would read as a missing figure.
 *
 * `sizes` is what each tile counts for, 1 or 2 for a wide one. The lines share the tiles out as
 * evenly as their order allows (five tiles where four fit make three and two, never four and one),
 * and the tiles of a line are all of one width. The grid has as many columns as it takes for each
 * line to divide it.
 */
export function layoutFacts(sizes: readonly number[]): FactLayout {
  const total = sizes.reduce((sum, size) => sum + size, 0)
  const layout: FactLayout = { columns: {}, spans: sizes.map(() => ({})) }
  for (let fit = 2; fit <= MOST_PER_LINE; fit++) {
    let unplaced = total
    let linesLeft = Math.ceil(total / fit)
    let room = 0
    const lines: number[] = []
    const lineOf = sizes.map((size) => {
      if (size > room) {
        // Its share of what is left: filling the first lines would leave a lone tile for the last.
        room = Math.min(fit, Math.max(2, Math.ceil(unplaced / Math.max(1, linesLeft--))))
        lines.push(0)
      }
      lines[lines.length - 1] += size
      room -= size
      unplaced -= size
      return lines.length - 1
    })
    const columns = lines.reduce(lcm, 1)
    layout.columns[fit] = columns
    sizes.forEach((size, i) => { layout.spans[i][fit] = (size * columns) / lines[lineOf[i]] })
  }
  return layout
}
