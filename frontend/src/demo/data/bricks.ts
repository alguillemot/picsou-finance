import type { CrowdfundingInstalment, CrowdfundingLoan, CrowdfundingLoanDetail, HoldingResponse } from '@/types/api'
import { crowdfundingLine, inMonth, repaymentMonths, round2, sum } from './crowdfunding'
import { daysBeforeToday, hoursAgo } from './dates'

// A Bricks account, invented from end to end: names and amounts are made up and round, and match no
// real project. As the connector writes them: payments only once made, no date to come, and a
// contract partly resold on the marketplace keeps its line but has no sheet.

export const DEMO_BRICKS_ACCOUNT_ID = 22
export const DEMO_BRICKS_WALLET_ID = 23

const SYNCED_AT = hoursAgo(4)
const PAY_DAY = 10

interface DemoContractSpec {
  id: number
  name: string
  product: 'BOND' | 'ROYALTY'
  /** Bricks' own word. */
  status: string
  ratePercent?: number
  investedEur: number
  /** The month of the investment, counted from the current one, as the months below. */
  investedIn: number
  /** What it pays each month. */
  monthlyEur: number
  /** The last month it paid; until today when absent. */
  paidUntil?: number
  /** Capital that came back, and when. */
  returned?: { month: number; eur: number }
  /** Sold or refunded: no line left. */
  finished?: boolean
  /** What Bricks values the contract at today; its cost when absent. */
  valueEur?: number
}

const SPECS: DemoContractSpec[] = [
  { id: 301, name: 'Résidence des Cerisiers', product: 'ROYALTY', status: 'repayment-ongoing', investedEur: 1000, investedIn: -14, monthlyEur: 5, valueEur: 1060 },
  { id: 302, name: 'Les Jardins de Vauban', product: 'BOND', status: 'repayment-ongoing', ratePercent: 9, investedEur: 2000, investedIn: -8, monthlyEur: 15 },
  { id: 303, name: 'Villa Cassiopée', product: 'BOND', status: 'repayment-delay', ratePercent: 9.6, investedEur: 1000, investedIn: -15, monthlyEur: 8, paidUntil: -3 },
  { id: 304, name: 'Domaine du Levant', product: 'BOND', status: 'repayment-default', ratePercent: 12, investedEur: 500, investedIn: -20, monthlyEur: 5, paidUntil: -9 },
  // A lot of the project was resold: part of the capital came back, the rest goes on paying.
  { id: 305, name: 'Immeuble Saint-Roch', product: 'ROYALTY', status: 'repayment-ongoing', investedEur: 1500, investedIn: -18, monthlyEur: 6, returned: { month: -4, eur: 500 }, valueEur: 980 },
  // Sold on the marketplace, for more than it cost.
  { id: 306, name: 'Le Passage des Halles', product: 'ROYALTY', status: 'repayment-ongoing', investedEur: 800, investedIn: -16, monthlyEur: 4, paidUntil: -5, returned: { month: -5, eur: 840 }, finished: true },
  { id: 307, name: 'Cour des Lavandières', product: 'BOND', status: 'repayment-finished', ratePercent: 8.4, investedEur: 1000, investedIn: -19, monthlyEur: 7, paidUntil: -7, returned: { month: -7, eur: 1000 }, finished: true },
]

/** Partly resold on the marketplace: Bricks does not say what is left of its cost, so no sheet. */
const PARTLY_RESOLD = { ticker: 'BRICKS-DEMO308', name: "Les Quais de l'Aubrac", valueEur: 300, investedIn: -12 }

const isPast = (iso: string) => daysBeforeToday(iso) >= 0
const tickerOf = (spec: DemoContractSpec) => `BRICKS-DEMO${spec.id}`

function payment(paidOn: string, capitalEur: number, interestEur: number): CrowdfundingInstalment {
  return { status: 'PAID', paid: true, overdue: false, paidOn, amountEur: capitalEur + interestEur, capitalEur, interestEur, extended: false }
}

function payments(spec: DemoContractSpec): CrowdfundingInstalment[] {
  const lines: CrowdfundingInstalment[] = []
  for (let month = spec.investedIn + 1; month <= (spec.paidUntil ?? 0); month++) {
    lines.push(payment(inMonth(month, PAY_DAY), 0, spec.monthlyEur))
  }
  if (spec.returned) lines.push(payment(inMonth(spec.returned.month, PAY_DAY + 5), spec.returned.eur, 0))
  return lines.filter(line => isPast(line.paidOn!)).sort((a, b) => a.paidOn!.localeCompare(b.paidOn!))
}

const CONTRACTS = SPECS.map(spec => ({ spec, instalments: payments(spec) }))

function summary({ spec, instalments }: (typeof CONTRACTS)[number]): CrowdfundingLoan {
  const capitalRepaidEur = sum(instalments.map(line => line.capitalEur!))
  const interestEur = sum(instalments.map(line => line.interestEur!))
  const repaid = spec.finished === true
  const late = !repaid && ['repayment-delay', 'repayment-default'].includes(spec.status)
  return {
    id: spec.id,
    provider: 'BRICKS',
    product: spec.product,
    name: spec.name,
    status: spec.status,
    ticker: tickerOf(spec),
    ...(spec.ratePercent != null ? { ratePercent: spec.ratePercent } : {}),
    collectedOn: inMonth(spec.investedIn, 1),
    investedEur: spec.investedEur,
    capitalRepaidEur,
    remainingEur: repaid ? 0 : round2(spec.investedEur - capitalRepaidEur),
    interestEur,
    bonusEur: 0,
    penaltyEur: 0,
    gainEur: interestEur,
    gainPercent: round2((interestEur * 100) / spec.investedEur),
    ...(repaid ? { realizedEur: round2(capitalRepaidEur + interestEur - spec.investedEur) } : {}),
    repaid,
    late,
    state: repaid ? 'FINISHED' : late ? 'LATE' : 'ONGOING',
    ...(late ? { overdueCount: 0 } : {}),
    lastSyncedAt: SYNCED_AT,
  }
}

export function demoBricksContracts(): CrowdfundingLoan[] {
  return CONTRACTS.map(summary)
}

export function demoBricksContract(id: number): CrowdfundingLoanDetail | null {
  const contract = CONTRACTS.find(candidate => candidate.spec.id === id)
  return contract ? { ...summary(contract), instalments: contract.instalments } : null
}

export function demoBricksRepayments() {
  return repaymentMonths(CONTRACTS.flatMap(contract => contract.instalments))
}

/** One line per contract still held, at Bricks' value over what is left of its cost. */
export function demoBricksLines(): HoldingResponse[] {
  return [
    ...CONTRACTS.filter(({ spec }) => !spec.finished).map((contract) => {
      const cost = summary(contract).remainingEur
      return crowdfundingLine(tickerOf(contract.spec), contract.spec.name, contract.spec.valueEur ?? cost, cost)
    }),
    crowdfundingLine(PARTLY_RESOLD.ticker, PARTLY_RESOLD.name, PARTLY_RESOLD.valueEur),
  ]
}

export function demoBricksBalance(): number {
  return sum(demoBricksLines().map(line => line.currentValueEur ?? 0))
}

/** What the contracts held on `date` had cost, less the capital back by then. */
export function demoBricksCostAt(date: string): number {
  const costs = CONTRACTS.map(({ spec }) => {
    if (date < inMonth(spec.investedIn, 1)) return 0
    if (!spec.returned || date < inMonth(spec.returned.month, PAY_DAY + 5)) return spec.investedEur
    return spec.finished ? 0 : spec.investedEur - spec.returned.eur
  })
  return sum([...costs, date >= inMonth(PARTLY_RESOLD.investedIn, 1) ? PARTLY_RESOLD.valueEur : 0])
}

export const DEMO_BRICKS_CONTRACT_IDS = SPECS.map(spec => spec.id)
