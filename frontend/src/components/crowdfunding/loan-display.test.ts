import { describe, expect, it } from 'vitest'
import {
  isCapitalizedInterest, isPosition, isZeroInstalment, knownAmount, loanLogoUrl, loanState, platformName, shownValue, withLineValue,
} from './loan-display'
import type { CrowdfundingLoan } from '@/types/api'

describe('loan display', () => {
  it("shows La Première Brique's mark on its loans, and nothing bundled for another platform", () => {
    expect(loanLogoUrl({ provider: 'PREMIERE_BRIQUE' })).toBe('/providers/la-premiere-brique.svg')
    expect(loanLogoUrl({ provider: 'BRICKS' })).toBeNull()
  })

  it('counts as capitalised interest only a past unpaid line whose every amount is 0', () => {
    const past = { paid: false, overdue: false, dueOn: '2020-06-01' }
    expect(isCapitalizedInterest({ ...past, amountEur: 0, interestEur: 0 }, '2026-12-14')).toBe(true)
    expect(isCapitalizedInterest({ ...past, capitalEur: 100 }, '2026-12-14')).toBe(false)
    expect(isCapitalizedInterest({ ...past, amountEur: 0, dueOn: '2027-01-01' }, '2026-12-14')).toBe(false)
  })

  it("reads our state from the API's, or from the flags for a platform that gives none", () => {
    expect(loanState({ state: 'LATE', repaid: false, late: true })).toBe('LATE')
    expect(loanState({ repaid: true, late: false })).toBe('FINISHED')
    expect(loanState({ repaid: false, late: true })).toBe('LATE')
    expect(loanState({ repaid: false, late: false })).toBe('ONGOING')
  })
  it('makes a running loan a position by its line, except on a platform without lines', () => {
    const lines = new Set(['LPB-OPERATION-AA'])
    expect(isPosition({ provider: 'PREMIERE_BRIQUE', repaid: false, ticker: 'lpb-operation-aa' }, lines)).toBe(true)
    expect(isPosition({ provider: 'PREMIERE_BRIQUE', repaid: false, ticker: 'LPB-OPERATION-BB' }, lines)).toBe(false)
    // Its capital all back but its interest still due: no line, still running, never hidden.
    expect(isPosition({ provider: 'PREMIERE_BRIQUE', repaid: false, ticker: undefined }, lines)).toBe(true)
    expect(isPosition({ provider: 'PREMIERE_BRIQUE', repaid: false }, undefined)).toBe(true)
    // Bricks can value a running contract at 0, without a line: it must not vanish.
    expect(isPosition({ provider: 'BRICKS', repaid: false, ticker: 'BRICKS-0A' }, lines)).toBe(true)
    expect(isPosition({ provider: 'OTHER', repaid: false, ticker: 'OTHER-0A' }, lines)).toBe(true)
    expect(isPosition({ provider: 'PREMIERE_BRIQUE', repaid: true, ticker: 'LPB-OPERATION-AA' }, lines)).toBe(false)
  })
  it('counts an instalment as zero only when some amount is given and all are 0, as the API does', () => {
    expect(knownAmount({ amountEur: 108 })).toBe(108)
    expect(knownAmount({ capitalEur: 100, interestEur: 8 })).toBe(108)
    // A missing part is unknown, never 0.
    expect(knownAmount({ capitalEur: 100 })).toBeNull()
    expect(knownAmount({})).toBeNull()
    expect(isZeroInstalment({ amountEur: 0, interestEur: 0 })).toBe(true)
    expect(isZeroInstalment({ capitalEur: 100 })).toBe(false)
    // No amount at all: not known to be zero, still due.
    expect(isZeroInstalment({})).toBe(false)
    expect(isCapitalizedInterest({ paid: false, overdue: false, dueOn: '2020-06-01' }, '2026-12-14')).toBe(false)
  })
})

describe('Bricks contracts', () => {
  const contract: CrowdfundingLoan = {
    id: 1, provider: 'BRICKS', product: 'ROYALTY', name: 'Projet Alpha', status: 'repayment-ongoing',
    investedEur: 1000, capitalRepaidEur: 200, remainingEur: 800, interestEur: 50, bonusEur: 0, penaltyEur: 0,
    gainEur: 50, gainPercent: 5, repaid: false, late: false, lastSyncedAt: '2018-01-01T10:00:00Z',
  }

  it('tells a defaulted contract from a late one, by its own word', () => {
    expect(loanState({ ...contract, late: true, state: 'LATE', status: 'repayment-default' })).toBe('DEFAULT')
    expect(loanState({ ...contract, late: true, state: 'LATE', status: 'repayment-delay' })).toBe('LATE')
    expect(loanState({ ...contract, repaid: true, state: 'FINISHED', status: 'repayment-default' })).toBe('FINISHED')
  })

  it('adds what Bricks revalued the contract by to what it paid', () => {
    expect(withLineValue(contract, { valueEur: 900, pnlEur: 100 })).toMatchObject({ valueEur: 900, gainEur: 150, gainPercent: 15 })
    expect(withLineValue(contract, { valueEur: 700, pnlEur: -100 })).toMatchObject({ valueEur: 700, gainEur: -50, gainPercent: -5 })
  })

  it('reads the revaluation on the line, whatever an older sheet still owes', () => {
    // 400 came back since the sheet was read: the line's cost says so, the sheet does not yet.
    expect(withLineValue(contract, { valueEur: 400, pnlEur: 0 })).toMatchObject({ valueEur: 400, gainEur: 50 })
    // All its cost is back: what it is still worth is gain.
    expect(withLineValue({ ...contract, remainingEur: 0 }, { valueEur: 300, pnlEur: 300 })).toMatchObject({ gainEur: 350, gainPercent: 35 })
  })

  it('works out no loss on a defaulted contract', () => {
    const defaulted = { ...contract, late: true, status: 'repayment-default' }
    expect(withLineValue(defaulted, { valueEur: 100, pnlEur: -700 })).toMatchObject({ valueEur: 100, gainEur: 50, gainPercent: 5 })
  })

  it("never shows a contract's cost as its value", () => {
    expect(shownValue(contract)).toBeNull()
    expect(shownValue(withLineValue(contract, { valueEur: 900, pnlEur: 100 }))).toBe(900)
    expect(shownValue({ ...contract, provider: 'PREMIERE_BRIQUE' })).toBe(800)
  })

  it('compares nothing with a stale cost, a finished contract, an unknown value or a loan', () => {
    expect(withLineValue({ ...contract, stale: true }, { valueEur: 400, pnlEur: -400 })).toMatchObject({ valueEur: 400, gainEur: 50 })
    expect(withLineValue({ ...contract, repaid: true }, { valueEur: 400, pnlEur: -400 })).toMatchObject({ gainEur: 50 })
    expect(withLineValue(contract, null)).toBe(contract)
    expect(withLineValue({ ...contract, provider: 'PREMIERE_BRIQUE' }, { valueEur: 900, pnlEur: 100 })).toMatchObject({ gainEur: 50 })
  })
})

describe('platformName', () => {
  it('names a loan entered by hand after its account, and an imported one after its platform', () => {
    expect(platformName({ provider: 'MANUAL' }, 'Plateforme Synthétique')).toBe('Plateforme Synthétique')
    expect(platformName({ provider: 'MANUAL' }, '  ')).toBe('MANUAL')
    expect(platformName({ provider: 'PREMIERE_BRIQUE' }, 'Plateforme Synthétique')).toBe('La Première Brique')
  })
})
