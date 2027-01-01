import { memo, useId } from 'react'
import { useTranslation } from 'react-i18next'
import type { SelectorOptionType } from '@astryxdesign/core/Selector'
import type { Category, Transaction } from '@/types/api'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import { cn } from '@/lib/utils'
import { isCorumLifeOperation, transactionDescription } from '@/lib/transactions'
import { CategoryCell } from '@/pages/budget/CategoryCell'
import { categoryIdOf, categoryNameOf, hasBudgetCategoryCell } from '@/pages/budget/operations'

/** What the category column needs; one stable object for the whole list, so the rows stay memoized. */
export interface CategoryColumn {
  categories: readonly Category[]
  options: SelectorOptionType[]
  onFile: (tx: Transaction, categoryId: string) => void
  /** Less room for the column, on a tablet or a laptop beside the sidebar. */
  isCompact: boolean
}

interface TransactionRowProps {
  transaction: Transaction
  logoUrlFor?: (brandId: number | null | undefined) => string | null
  onClick?: (tx: Transaction) => void
  /** Alternating background index — pass the row index from the parent list. */
  index?: number
  /** The provider of the account every row belongs to, when the list shows one account only. */
  accountProvider?: string | null
  /** On an account's own page, every row is that account: its name under each one is noise. */
  hideAccount?: boolean
  /** Shows the Budget category between the name and the amount, changed in place. */
  categoryColumn?: CategoryColumn
}

/**
 * One ledger row. A CORUM Life operation shows its own label even when a merchant label exists;
 * a budget-neutral row carries a badge to say it stays out of the budget: "in contract" for a
 * CORUM Life operation, "not in budget" for any other.
 *
 * With `categoryColumn` the row holds a second control, and a button cannot hold another: the name
 * becomes the button that opens the operation, stretched under the whole row, and the category sits
 * above it. The rest of the row describes that button, as a screen reader read it with the row.
 * A budget-neutral row without a category keeps the column empty: the Budget never reads
 * it, so it is not one to classify.
 */
export const TransactionRow = memo(function TransactionRow({ transaction: tx, logoUrlFor, onClick, index = 0, accountProvider, hideAccount = false, categoryColumn }: TransactionRowProps) {
  const { t } = useTranslation()
  const id = useId()
  const corum = isCorumLifeOperation(tx, accountProvider)
  const label = corum
    ? transactionDescription(tx, t, accountProvider)
    : tx.merchantLabel || transactionDescription(tx, t, accountProvider)
  const badge = corum ? 'inContract' : 'notInBudget'
  const showsCategory = categoryColumn != null && hasBudgetCategoryCell(tx)
  // The source's own wording of a category gives way to the Budget's, never beside it.
  const sourceCategory = showsCategory && categoryIdOf(tx) != null ? null : tx.category
  const opensByName = categoryColumn != null && onClick != null
  const rowButton = onClick && !opensByName ? onClick : undefined
  // A bank may send no wording at all, and a button needs a name.
  const name = opensByName && label.trim() === '' ? t('admin.aiActivity.noLabel') : label
  const details = [hideAccount ? null : tx.accountName, sourceCategory].filter(Boolean).join(', ')
  const description = [tx.budgetNeutral && 'badge', tx.isManual && 'manual', details && 'details', 'amount']
    .filter(Boolean).map((part) => `${id}-${part}`).join(' ')
  return (
    <div
      role={rowButton ? 'button' : undefined}
      tabIndex={rowButton ? 0 : undefined}
      onClick={() => rowButton?.(tx)}
      onKeyDown={(e) => {
        if (rowButton && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault()
          rowButton(tx)
        }
      }}
      className={cn(
        'flex items-center justify-between rounded-xl px-4 py-3 transition-colors',
        onClick ? 'cursor-pointer hover:bg-muted/60' : 'hover:bg-muted/60',
        index % 2 === 0 ? 'bg-muted/20' : 'bg-transparent',
        opensByName && 'relative',
      )}
    >
      <div className="min-w-0 flex-1 flex items-center gap-3">
        <MerchantAvatar
          label={label}
          logoUrl={logoUrlFor?.(tx.merchantBrandId)}
          size="sm"
        />
        <div className="min-w-0">
          {/* Beside the column a badge goes under a name it leaves no room for. */}
          <div className={cn('flex items-center gap-2', categoryColumn && 'flex-wrap gap-y-1')}>
            {/* Two lines before it is cut: on a phone, one cut "Prélèvement American Express"
                to "Prélèvement Ame…", and a merchant must be read whole to be recognised. */}
            {opensByName ? (
              <button
                type="button"
                onClick={() => onClick(tx)}
                aria-describedby={description}
                // It covers the avatar, whose own hint gives the whole of a name cut short.
                title={name}
                className="min-w-0 cursor-pointer rounded-sm text-start text-sm font-medium after:absolute after:inset-0"
              >
                {/* Not on the button: a browser may not clamp a button's own content. */}
                <span className="line-clamp-2 break-words">{name}</span>
              </button>
            ) : (
              <p className="line-clamp-2 break-words text-sm font-medium">
                {label}
              </p>
            )}
            {tx.budgetNeutral && (
              <span
                id={`${id}-badge`}
                title={t(`accounts.${badge}Hint`)}
                // Above the stretched button, or its hint would never show: a click on it is the row's.
                onClick={opensByName ? () => onClick(tx) : undefined}
                className={cn('rounded-md bg-muted px-2 py-0.5 text-xs text-muted-foreground shrink-0', opensByName && 'relative')}
              >
                {t(`accounts.${badge}`)}
              </span>
            )}
            {tx.isManual && (
              <span id={`${id}-manual`} className="rounded-md bg-muted px-2 py-0.5 text-xs text-muted-foreground shrink-0">
                {t('accounts.manual')}
              </span>
            )}
          </div>
          {details && (
            <p id={`${id}-details`} className="text-xs text-muted-foreground py-0.5">
              {details}
            </p>
          )}
        </div>
      </div>
      {categoryColumn && (
        // As tall as the row, so a finger just beside the category does not open the operation.
        <div className={cn('ml-4 shrink-0', categoryColumn.isCompact ? 'w-44' : 'w-52', showsCategory && 'relative -my-3 grid cursor-default items-center self-stretch')}>
          {showsCategory && (
            <CategoryCell
              tx={tx}
              name={categoryNameOf(tx, categoryColumn.categories)}
              label={t('budget.operations.categoryOf', { label: name })}
              options={categoryColumn.options}
              onFile={categoryColumn.onFile}
            />
          )}
        </div>
      )}
      <CurrencyDisplay
        id={`${id}-amount`}
        value={tx.amount}
        currency={tx.nativeCurrency}
        showSign
        colorBySign="inflow"
        className={cn(
          'ml-4 shrink-0 text-base font-semibold tabular-nums text-foreground',
          // The same room for every amount, so the categories line up; only one past 128px (a
          // seven-figure one) takes more, rather than be cut.
          categoryColumn && 'min-w-32 text-end',
        )}
      />
    </div>
  )
})
