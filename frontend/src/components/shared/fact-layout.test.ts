import { describe, expect, it } from 'vitest'
import { layoutFacts } from './fact-layout'

/** The lines the grid draws when `fit` tiles fit: each tile's share of its line. */
function lines(sizes: number[], fit: number): number[][] {
  const { columns, spans } = layoutFacts(sizes)
  const drawn: number[][] = []
  let used = columns[fit]
  for (const span of spans) {
    if (used + span[fit] > columns[fit]) {
      // A tile only starts a new line once the one before it is full.
      expect(used).toBe(columns[fit])
      drawn.push([])
      used = 0
    }
    used += span[fit]
    drawn.at(-1)!.push(span[fit] / columns[fit])
  }
  expect(used).toBe(columns[fit])
  return drawn
}

const ones = (count: number) => Array.from({ length: count }, () => 1)

describe('layoutFacts', () => {
  it('fills every line, whatever the count, the width and the wide tiles', () => {
    for (let count = 1; count <= 13; count++) {
      for (const sizes of [ones(count), [...ones(count), 2], [2, ...ones(count)], [...ones(count), 2, 2]]) {
        for (const fit of [2, 3, 4, 5]) {
          for (const line of lines(sizes, fit)) expect(line.length).toBeLessThanOrEqual(fit)
        }
      }
    }
  })

  it('shares the tiles out rather than leaving one alone on the last line', () => {
    const counts = (count: number, fit: number) => lines(ones(count), fit).map((line) => line.length)
    expect(counts(5, 5)).toEqual([5])
    expect(counts(5, 4)).toEqual([3, 2])
    expect(counts(6, 4)).toEqual([3, 3])
    expect(counts(9, 4)).toEqual([3, 3, 3])
    expect(counts(6, 5)).toEqual([3, 3])
    expect(counts(7, 3)).toEqual([3, 2, 2])
    expect(counts(10, 4)).toEqual([4, 3, 3])
    // Two a line leaves no choice: the odd one takes the whole line.
    expect(counts(3, 2)).toEqual([2, 1])
  })

  it('gives the tiles of a line one width, and a figure alone all of it', () => {
    expect(lines(ones(5), 4)).toEqual([[1 / 3, 1 / 3, 1 / 3], [1 / 2, 1 / 2]])
    expect(lines(ones(1), 5)).toEqual([[1]])
    expect(lines(ones(2), 5)).toEqual([[1 / 2, 1 / 2]])
  })

  it('counts a wide tile for two', () => {
    expect(lines([1, 1, 2], 4)).toEqual([[1 / 4, 1 / 4, 1 / 2]])
    expect(lines([1, 1, 2], 2)).toEqual([[1 / 2, 1 / 2], [1]])
  })
})
