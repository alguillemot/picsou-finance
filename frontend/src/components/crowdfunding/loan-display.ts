import { providerLogoUrl } from '@/lib/provider-logos'
import { signedAmountClass } from '@/lib/money'
import { formatPercent } from '@/lib/utils'
import type { CrowdfundingInstalment, CrowdfundingLoan } from '@/types/api'

/** The contractual rate, two decimals because platforms quote 9,75 %; a dash when unknown. */
export function loanRate(loan: Pick<CrowdfundingLoan, 'ratePercent'>): string {
  return loan.ratePercent != null ? formatPercent(loan.ratePercent, { fractionDigits: 2 }) : '—'
}

/** The platforms that write loans, by the code the API gives, to the provider name their mark is under. */
const PLATFORM_NAMES: Record<string, string> = { PREMIERE_BRIQUE: 'La Première Brique', BRICKS: 'Bricks' }

/** The kind of a loan or contract, by the code the API gives. */
export const PRODUCT_LABEL_KEY: Record<string, string> = {
  OPERATION: 'crowdfunding.product.OPERATION',
  RENTAL: 'crowdfunding.product.RENTAL',
  BOND: 'crowdfunding.product.BOND',
  ROYALTY: 'crowdfunding.product.ROYALTY',
}

/**
 * Bricks sells contracts, not loans: a royalty has no rate, no schedule and no end, and its value
 * moves. They keep the loans' screens with words and figures of their own.
 */
export function isContract(loan: Pick<CrowdfundingLoan, 'provider'>): boolean {
  return loan.provider === 'BRICKS'
}

/** A contract with what its account line is worth today; a loan is worth the capital it owes. */
export type ValuedLoan = CrowdfundingLoan & { valueEur?: number; revaluationEur?: number }

/** What an account line says of its contract: its value, and that value less its own cost. */
export interface ContractLine {
  valueEur?: number | null
  pnlEur?: number | null
}

/**
 * What a loan shows as its value: the capital it owes, or a contract's line. Null while the line is
 * not read, or once it is gone (a contract Bricks values at 0): its cost must not pass for a value.
 */
export function shownValue(loan: ValuedLoan): number | null {
  return isContract(loan) && !loan.repaid ? loan.valueEur ?? null : loan.valueEur ?? loan.remainingEur
}

/**
 * A contract still held, at its line's value: what Bricks revalued it by joins what it paid in its
 * gain. The line's own gain says it, never the sheet's cost, read apart and maybe older. Not on a
 * stale sheet, nor on a defaulted contract: its gain is what it paid, and no loss is worked out.
 */
export function withLineValue(loan: CrowdfundingLoan, line: ContractLine | null | undefined): ValuedLoan {
  if (!isContract(loan) || loan.repaid || line?.valueEur == null) return loan
  const valueEur = line.valueEur
  if (loan.stale || line.pnlEur == null || loanState(loan) === 'DEFAULT') return { ...loan, valueEur }
  const gainEur = Math.round((loan.gainEur + line.pnlEur) * 100) / 100
  return {
    ...loan, valueEur, gainEur, revaluationEur: line.pnlEur,
    ...(loan.investedEur > 0 ? { gainPercent: gainEur / loan.investedEur * 100 } : {}),
  }
}

/**
 * The platform's name, for a mark's accessible name: its code when it is not one we name. A loan
 * entered by hand takes `platform`, the name its manual account was given.
 */
export function platformName(loan: Pick<CrowdfundingLoan, 'provider'>, platform?: string | null): string {
  if (loan.provider === 'MANUAL' && platform?.trim()) return platform.trim()
  return PLATFORM_NAMES[loan.provider] ?? loan.provider
}

/** The loan's platform mark, or null when none ships with the app (its initials stand in). */
export function loanLogoUrl(loan: Pick<CrowdfundingLoan, 'provider'>): string | null {
  return providerLogoUrl(PLATFORM_NAMES[loan.provider])
}

/**
 * A past, unpaid, zero instalment: interest the platform capitalises (an in-fine loan), not a
 * missed payment, on a late loan as on any other. It is neither overdue nor still to come.
 */
export function isCapitalizedInterest(
  line: Pick<CrowdfundingInstalment, 'paid' | 'overdue' | 'dueOn' | 'amountEur' | 'capitalEur' | 'interestEur' | 'bonusEur' | 'penaltyEur'>,
  today: string,
): boolean {
  return !line.paid && !line.overdue && line.dueOn != null && line.dueOn < today && isZeroInstalment(line)
}

/** Our state of a loan: the API's, or for a platform that gives none, from its repaid and late flags. */
export type LoanState = 'COLLECTING' | 'ONGOING' | 'LATE' | 'DEFAULT' | 'FINISHED'

export function loanState(
  loan: Pick<CrowdfundingLoan, 'state' | 'repaid' | 'late'> & Partial<Pick<CrowdfundingLoan, 'provider' | 'status'>>,
): LoanState {
  // Bricks tells a late contract from a defaulted one; the API counts both as late.
  if (loan.late && !loan.repaid && loan.provider === 'BRICKS' && loan.status === 'repayment-default') return 'DEFAULT'
  return loan.state ?? (loan.repaid ? 'FINISHED' : loan.late ? 'LATE' : 'ONGOING')
}

/**
 * The colour of a gain. A defaulted contract's stays neutral: Bricks still values it, nobody
 * guarantees that value, and no loss is known either.
 */
export function gainClass(state: LoanState, gain: number): string {
  return state === 'DEFAULT' ? '' : signedAmountClass(gain)
}

export const LOAN_STATE_KEY: Record<LoanState, string> = {
  COLLECTING: 'crowdfunding.state.COLLECTING',
  ONGOING: 'crowdfunding.state.ONGOING',
  LATE: 'crowdfunding.state.LATE',
  DEFAULT: 'crowdfunding.state.DEFAULT',
  FINISHED: 'crowdfunding.state.FINISHED',
}

/**
 * The platforms whose running loans always have an account line: one without is not a position. Not
 * Bricks, which can value a contract at 0 while it runs: it stays listed, its value a dash.
 */
const PLATFORMS_WITH_LINES = new Set(['PREMIERE_BRIQUE'])

/**
 * Whether a running loan is a position: on a platform with lines, only when the account holds the
 * line its `ticker` names (the lines are what the account is worth; a loan whose details lag
 * behind still has its line). Before the lines are read, and on a platform not listed above,
 * every running loan is, as one that owes no capital (no line to hold, its interest still due).
 */
export function isPosition(
  loan: Pick<CrowdfundingLoan, 'provider' | 'repaid' | 'ticker'>,
  lineTickers: ReadonlySet<string> | undefined,
): boolean {
  if (loan.repaid) return false
  if (!lineTickers || !PLATFORMS_WITH_LINES.has(loan.provider)) return true
  // No capital owed, so no line to hold, yet running (interest still due, late): still a position.
  if (loan.ticker == null) return true
  return loan.ticker != null && lineTickers.has(loan.ticker.trim().toUpperCase())
}

type Amounts = Pick<CrowdfundingInstalment, 'amountEur' | 'capitalEur' | 'interestEur' | 'bonusEur' | 'penaltyEur'>

/**
 * The instalment's amount when known: the one the platform gives, else its capital and interest
 * when both are. Null when a part is missing: an unknown part is never counted as 0.
 */
export function knownAmount(line: Pick<CrowdfundingInstalment, 'amountEur' | 'capitalEur' | 'interestEur'>): number | null {
  if (line.amountEur != null) return line.amountEur
  return line.capitalEur != null && line.interestEur != null ? line.capitalEur + line.interestEur : null
}

/**
 * Zero as the API counts it: some amount is given, and every one given is 0. A line with no
 * amount at all is not known to be zero: it stays due.
 */
export function isZeroInstalment(line: Amounts): boolean {
  const given = [line.amountEur, line.capitalEur, line.interestEur, line.bonusEur, line.penaltyEur].filter(value => value != null)
  return given.length > 0 && given.every(value => value === 0)
}
