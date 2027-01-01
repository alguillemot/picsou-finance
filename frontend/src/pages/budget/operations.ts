import type { TFunction } from 'i18next'
import type { SelectorOptionData, SelectorOptionType } from '@astryxdesign/core/Selector'
import { transactionDescription } from '@/lib/transactions'
import { getCachedDateTimeFormat } from '@/lib/utils'
import type { Category, CategoryKind, Transaction } from '@/types/api'

/**
 * Pure helpers of the Operations and To classify tabs: what a row is called, which categories it
 * can take, and what the rows shown add up to.
 */

/**
 * How long "Undo" stays on screen. The four seconds of a plain notice are gone before a member who
 * picked the wrong line has found the button; Sonner also holds it while the pointer is over it.
 */
export const UNDO_TOAST_MS = 10_000

/**
 * An operation's day as both tabs write it, "14 déc.": the month as a word reads faster down a list
 * than 14/12/2026. The year joins it only when the reader could not tell it otherwise.
 */
export function shortDay(iso: string, locale: string, withYear: boolean): string {
  return getCachedDateTimeFormat(locale, withYear ? 'op-day-y' : 'op-day', {
    day: 'numeric',
    month: 'short',
    ...(withYear ? { year: 'numeric' } : {}),
  }).format(new Date(`${iso}T00:00:00`))
}

/** The name a row shows: the clean merchant name when the offline knowledge base found one. */
export function operationLabel(tx: Transaction, t: TFunction): string {
  // No account provider here: the budget search never returns a budget-neutral row, so no CORUM
  // Life contract operation, the only rows whose own label beats the merchant's.
  return tx.merchantLabel || transactionDescription(tx, t, null)
}

/**
 * Whether a row matches what was typed: the label it shows, the bank's raw wording and the
 * merchant name, so a row is found by what the member reads as well as by what the bank wrote.
 */
export function matchesSearch(tx: Transaction, needle: string, t: TFunction, locale: string): boolean {
  if (!needle) return true
  const has = (text: string | null | undefined) => !!text && text.toLocaleLowerCase(locale).includes(needle)
  return has(operationLabel(tx, t)) || has(tx.description) || has(tx.merchantLabel)
}

/**
 * The row's Budget category id, null when it has none. Only `categoryId` says so: `category` is the
 * bank's own text, so a row whose bank text reads like a category name is still to categorize, and
 * filing it or undoing a change treats it as such.
 */
export function categoryIdOf(tx: Transaction): number | null {
  return tx.categoryId ?? null
}

/**
 * Whether an account's ledger shows a category on this row. The Budget leaves a neutral row out, so
 * one without a category is not "to classify"; a category it does have is never hidden.
 */
export function hasBudgetCategoryCell(tx: Transaction): boolean {
  return !tx.budgetNeutral || categoryIdOf(tx) != null
}

/**
 * The name of the row's Budget category, or null when it has none. The server sends it as
 * `categoryName` with `categoryId`; `category` is the bank's own text from the import and never
 * names the Budget category, even when it reads like one.
 */
export function categoryNameOf(tx: Transaction, categories: readonly Category[] | undefined): string | null {
  if (tx.categoryId == null) return null
  return tx.categoryName ?? categories?.find((c) => c.id === tx.categoryId)?.name ?? null
}

/** The kinds in the order the Budget lists them: spending first, as it is what most rows are. */
export const KIND_ORDER: readonly CategoryKind[] = ['EXPENSE', 'INCOME', 'TRANSFER']
/** The heading of each kind's group, in category choices and in the Budget settings. */
export const KIND_TITLE: Record<CategoryKind, string> = {
  EXPENSE: 'budget.categorize.expenseGroup',
  INCOME: 'budget.categorize.incomeGroup',
  TRANSFER: 'budget.categorize.transferGroup',
}

/** A category in a `CategorySelector`; `isNested` indents it under the parent listed above it. */
export type CategoryOption = SelectorOptionData & { isNested?: boolean }

/**
 * The categories a row can be filed under, for a `CategorySelector`: one section per kind, spending
 * first as it is what most rows are, each parent followed by its sub-categories, which name their
 * parent so two "Autres" can be told apart. Archived categories are left out; a sub-category whose
 * parent is one still names it, but has nothing to be indented under.
 */
export function categoryOptions(categories: readonly Category[] | undefined, t: TFunction): SelectorOptionType[] {
  const active = (categories ?? []).filter((c) => !c.archived)
  const bySort = (a: Category, b: Category) => a.sortOrder - b.sortOrder || a.name.localeCompare(b.name)
  const names = new Map((categories ?? []).map((c) => [c.id, c.name]))
  const sections: SelectorOptionType[] = []
  for (const kind of KIND_ORDER) {
    const ofKind = active.filter((c) => c.kind === kind)
    const ids = new Set(ofKind.map((c) => c.id))
    const roots = ofKind.filter((c) => c.parentId == null || !ids.has(c.parentId)).sort(bySort)
    const options = roots.flatMap((root): CategoryOption[] => [
      {
        value: String(root.id),
        label: root.name,
        ...(root.parentId != null && names.has(root.parentId) ? { description: names.get(root.parentId) } : {}),
      },
      ...ofKind
        .filter((c) => c.parentId === root.id)
        .sort(bySort)
        .map((child) => ({ value: String(child.id), label: child.name, description: root.name, isNested: true })),
    ])
    if (options.length > 0) sections.push({ type: 'section', title: t(KIND_TITLE[kind]), options })
  }
  return sections
}

/**
 * An archived category that what is being edited still points at, to offer beside `categoryOptions`,
 * which leaves it out. Null for an active one. It names its parent, as the others do.
 */
export function archivedOption(
  categories: readonly Category[] | undefined,
  id: number | null | undefined,
): CategoryOption | null {
  const category = categories?.find((c) => c.id === id && c.archived)
  if (!category) return null
  const parent = categories?.find((c) => c.id === category.parentId)
  return { value: String(category.id), label: category.name, ...(parent ? { description: parent.name } : {}) }
}

export interface CurrencyTotals {
  currency: string
  /** Money in, positive. */
  income: number
  /** Money out, negative. */
  expense: number
  net: number
}

/**
 * What the rows add up to, one line per currency: an account kept in dollars cannot be summed
 * with euros, and the amounts are in each row's own currency. The most used currency comes first.
 */
export function currencyTotals(rows: readonly Transaction[]): CurrencyTotals[] {
  const byCurrency = new Map<string, CurrencyTotals & { rows: number }>()
  for (const tx of rows) {
    const currency = tx.nativeCurrency || 'EUR'
    const totals = byCurrency.get(currency) ?? { currency, income: 0, expense: 0, net: 0, rows: 0 }
    if (tx.amount >= 0) totals.income += tx.amount
    else totals.expense += tx.amount
    totals.net += tx.amount
    totals.rows += 1
    byCurrency.set(currency, totals)
  }
  // Rounded to the cent: a sum of floats drifts (0.1 + 0.2), and a total is read to the cent.
  const cents = (n: number) => Math.round(n * 100) / 100
  return [...byCurrency.values()]
    .sort((a, b) => b.rows - a.rows)
    .map(({ currency, income, expense, net }) => ({
      currency,
      income: cents(income),
      expense: cents(expense),
      net: cents(net),
    }))
}
