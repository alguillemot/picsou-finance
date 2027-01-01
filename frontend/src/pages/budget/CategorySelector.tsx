import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Selector, SelectorOption, type SelectorOptionData, type SelectorProps } from '@astryxdesign/core/Selector'
import { cn } from '@/lib/utils'
import type { CategoryOption } from './operations'

/**
 * The Selector of every category choice: searchable, a bottom sheet on a phone, and each
 * sub-category indented under its parent.
 *
 * The parent's name stays beside the sub-category. The Selector filters its options itself and does
 * not say what is typed, so a search can leave "Rent" without "Home" above it; and the indent alone
 * tells a screen reader nothing.
 */
export function CategorySelector(props: SelectorProps) {
  const { t } = useTranslation()
  return (
    <Selector
      hasSearch
      searchPlaceholder={t('common.search')}
      emptySearchText={t('common.noResults')}
      presentation="adaptive"
      renderOption={renderCategory}
      {...props}
    />
  )
}

/** Outside the component: a new function would redraw every row. */
function renderCategory(option: SelectorOptionData) {
  const name = option.label ?? option.value
  return (
    <div className={cn('flex min-w-0 flex-1', (option as CategoryOption).isNested && 'ps-4')}>
      {option.description && !option.disabled
        ? <SelectorOption label={<NameAndParent name={name} parent={option.description} />} />
        // A greyed option's description is a sentence, the reason it cannot be picked: it keeps its line.
        : <SelectorOption label={name} description={option.description} />}
    </div>
  )
}

/**
 * Both on one line; where room is short the parent's name is cut first, then the category's own.
 * Not the option's `inline` layout: there the label never shrinks, and a long name leaves the row.
 */
function NameAndParent({ name, parent }: { name: string; parent: ReactNode }) {
  return (
    <span className="flex min-w-0 items-center gap-1 overflow-hidden">
      <span className="max-w-full shrink-0 truncate">{name}</span>
      <span className="min-w-0 truncate text-[length:var(--text-supporting-size)] text-[var(--color-text-secondary)]">{parent}</span>
    </span>
  )
}
