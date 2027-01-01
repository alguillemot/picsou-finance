import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import type { SelectorOptionType } from '@astryxdesign/core/Selector'
import type { Transaction } from '@/types/api'
import { CategoryPicker } from './CategoryPicker'

/**
 * An operation's category, changed in place: a cell of the Operations table, and the column of an
 * account's own ledger. Memoized on stable props, so a redraw of the list around it (a row ticked,
 * a letter typed in the search) redraws none of them.
 */
export const CategoryCell = memo(function CategoryCell({ tx, name, label, options, onFile }: {
  tx: Transaction
  /** The Budget category's name, null for a row still to categorize. */
  name: string | null
  label: string
  options: SelectorOptionType[]
  onFile: (tx: Transaction, id: string) => void
}) {
  const { t } = useTranslation()
  return (
    <CategoryPicker
      appearance="cell"
      label={label}
      value={tx.categoryId != null ? String(tx.categoryId) : undefined}
      shown={name ?? t('budget.transactions.toReview')}
      isEmpty={name == null}
      options={options}
      onChange={(id) => onFile(tx, id)}
    />
  )
})
