import { useId, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowsClockwise, CaretRight, ChartPieSlice, List, SquaresFour } from '@phosphor-icons/react'
import { toast } from 'sonner'
import { Button } from '@astryxdesign/core/Button'
import { Card } from '@astryxdesign/core/Card'
import { Icon } from '@astryxdesign/core/Icon'
import { InfoTip } from '@astryxdesign/core/InfoTip'
// Aliased: Phosphor's List icon names the list view.
import { List as RowList, ListItem } from '@astryxdesign/core/List'
import { SegmentedControl, SegmentedControlItem } from '@astryxdesign/core/SegmentedControl'
import { Text } from '@astryxdesign/core/Text'
import { CardHeader } from '@/components/shared/CardHeader'
import { useMoney } from '@/hooks/use-money'
import { OTHERS_SLICE_COLOR, sliceColor } from '@/lib/chart-palette'
import { cn, formatDecimal, formatPercent, translateInsightLabel } from '@/lib/utils'
import { useRefreshSecurityProfiles } from '@/features/analysis/hooks'
import { HoldingClassificationModal } from './HoldingClassificationModal'
import { UnclassifiedBreakdownDialog } from './UnclassifiedBreakdownDialog'
import {
  axisUnclassifiedValue,
  headlineAxis as resolveHeadlineAxis,
  isIncompleteCompositionOnly,
  type DiversificationAxis,
} from './unclassified'
import { SliceContributors } from './SliceContributors'
import { BreakdownDonut, BreakdownTreemap, type BreakdownView, type ChartItem } from './BreakdownChart'
import type {
  Diversification,
  DiversificationBreakdown,
  DiversificationSecurity,
  DiversificationSlice,
  UnclassifiedLine,
} from '@/types/api'
import { shownTicker } from '@/lib/line-code'

// Aggregates of whole holdings: cents would only lengthen every amount on the tab.
const WHOLE = { maximumFractionDigits: 0 }

/** Longest list shown before it is cut; the rest are in the unclassified panel. */
const MAX_UNCLASSIFIED_SHOWN = 8

/** Slices listed before the rest wait behind a button: past the fifth, each is a few percent. */
const MAX_SLICES_SHOWN = 5

/** Below this a slice is thinner than a hairline; it joins the remainder instead. */
const MIN_VISIBLE_PERCENT = 0.5

// The list first: it reads before it is understood, where a donut or a treemap has to be decoded.
// `bar` stays its stored value, the one a choice saved before 1.3.18 already holds.
const VIEWS: { value: BreakdownView; icon: typeof List; labelKey: string }[] = [
  { value: 'bar', icon: List, labelKey: 'analysis.diversification.views.bar' },
  { value: 'donut', icon: ChartPieSlice, labelKey: 'analysis.diversification.views.donut' },
  { value: 'treemap', icon: SquaresFour, labelKey: 'analysis.diversification.views.treemap' },
]

const VIEW_STORAGE_KEY = 'picsou.diversification.view'

function storedView(): BreakdownView {
  const saved = window.localStorage.getItem(VIEW_STORAGE_KEY)
  return saved === 'donut' || saved === 'treemap' ? saved : 'bar'
}

/** Whatever has no name of its own: the backend's `other` slice, or the hairlines folded here. */
function isRemainder(item: ChartItem): boolean {
  return item.key === null || item.key === 'other'
}

/** Merges hairline slices into an explicit `other` slice so its row and drill-down stay aligned. */
function mergeOtherSlice(
  base: DiversificationSlice,
  hairlines: DiversificationSlice[],
  mergedPercent: number,
): DiversificationSlice {
  const all = [base, ...hairlines]
  const valueEur = Math.round(all.reduce((acc, s) => acc + s.valueEur, 0) * 100) / 100
  const byTicker = new Map<string, number>()
  let foldedEur = 0
  let foldedCount = 0
  for (const slice of all) {
    let namedInSlice = 0
    for (const c of slice.contributors) {
      if (c.ticker == null) {
        foldedEur += c.valueEur
        foldedCount += Math.max(1, slice.contributorCount - (slice.contributors.length - 1))
      } else {
        namedInSlice += 1
        byTicker.set(c.ticker, (byTicker.get(c.ticker) ?? 0) + c.valueEur)
      }
    }
    if (namedInSlice === 0 && slice.contributors.length === 0 && slice.contributorCount > 0) {
      foldedCount += slice.contributorCount
    }
  }
  const contributors: DiversificationSlice['contributors'] = [...byTicker.entries()]
    .sort((a, b) => b[1] - a[1])
    .map(([ticker, val]) => ({
      ticker,
      valueEur: Math.round(val * 100) / 100,
      sharePercent: valueEur > 0 ? Math.round((val / valueEur) * 10000) / 100 : 0,
    }))
  if (foldedEur > 0) {
    contributors.push({
      ticker: null,
      valueEur: Math.round(foldedEur * 100) / 100,
      sharePercent: valueEur > 0 ? Math.round((foldedEur / valueEur) * 10000) / 100 : 0,
    })
  }
  return {
    label: base.label,
    percent: mergedPercent,
    valueEur,
    contributorCount: byTicker.size + foldedCount,
    contributors,
  }
}

/** The amount a breakdown could not place, as a button that opens the lines behind it. */
function UnclassifiedButton({
  amountEur,
  ariaLabel,
  onClick,
}: {
  amountEur: number
  ariaLabel: string
  onClick: () => void
}) {
  const { t } = useTranslation()
  const money = useMoney()
  return (
    <Button
      variant="secondary"
      size="sm"
      label={ariaLabel}
      endContent={<Icon icon={CaretRight} />}
      onClick={onClick}
    >
      {t('analysis.diversification.unclassifiedAmount', { amount: money.amount(amountEur, undefined, WHOLE) })}
    </Button>
  )
}

/**
 * One row of the list view: the slice's name and share over a bar in the app's green, drawn with
 * spans so the whole row can be the button that opens the holdings behind it. Its track and fill
 * are Astryx's ProgressBar colours, so the Balance tab's bars and these read as one.
 */
function SliceRow({ item }: { item: ChartItem }) {
  const width = Math.min(100, Math.max(0, item.percent))
  return (
    <>
      <span className="flex items-baseline justify-between gap-3">
        <Text className="min-w-0 [overflow-wrap:anywhere]">{item.label}</Text>
        <Text color="secondary" hasTabularNumbers className="shrink-0">{formatPercent(item.percent)}</Text>
      </span>
      <span aria-hidden className="block h-2 overflow-hidden rounded-full bg-[var(--color-border-emphasized)]">
        <span
          className={cn(
            'block h-full min-w-1 rounded-full',
            // Grey for the remainder, which names nothing.
            isRemainder(item) ? 'bg-muted-foreground' : 'bg-[var(--color-accent)]',
          )}
          style={{ width: `${width}%` }}
        />
      </span>
    </>
  )
}

/**
 * One axis: a title, one figure, then the slices behind it, drawn as the member chose. What the
 * score rests on is behind the info icon; the amount it could not place is under the figure, since
 * a score over part of the holdings must not read as one over all of them.
 */
function BreakdownAxis({
  breakdown,
  axis,
  title,
  securities,
  view,
  unclassifiedValueEur,
  onOpenUnclassified,
}: {
  breakdown: DiversificationBreakdown
  axis: DiversificationAxis
  title: string
  securities: DiversificationSecurity[]
  view: BreakdownView
  unclassifiedValueEur: number
  onOpenUnclassified: () => void
}) {
  const { t, i18n } = useTranslation()
  const [selected, setSelected] = useState<string | null>(null)
  const [showsAll, setShowsAll] = useState(false)
  const headingId = useId()
  const language = i18n?.resolvedLanguage ?? i18n?.language
  const labelNs = axis === 'sectors' ? 'holdings.insight.sectorNames' : 'holdings.insight.countryNames'

  const visible = breakdown.slices.filter((s) => s.percent >= MIN_VISIBLE_PERCENT)
  const hairlines = breakdown.slices.filter((s) => s.percent < MIN_VISIBLE_PERCENT)
  const remainder = hairlines.reduce((acc, s) => acc + s.percent, 0)

  // Ranked by the backend, largest first but for the remainder, always last: the ramp runs from the
  // deepest green on the largest slice down.
  const items: ChartItem[] = visible.map((slice, i) => ({
    key: slice.label,
    label: translateInsightLabel(t, labelNs, slice.label, language),
    percent: slice.percent,
    color: slice.label === 'other' ? OTHERS_SLICE_COLOR : sliceColor(i),
    index: i,
  }))
  let mergedOtherPercent: number | null = null
  if (remainder >= MIN_VISIBLE_PERCENT) {
    const existingOther = items.find((item) => item.key === 'other')
    if (existingOther) {
      mergedOtherPercent = Math.round((existingOther.percent + remainder) * 100) / 100
      existingOther.percent = mergedOtherPercent
    } else {
      items.push({
        key: null,
        label: t('holdings.insight.others'),
        percent: Math.round(remainder * 100) / 100,
        color: OTHERS_SLICE_COLOR,
        index: items.length,
      })
    }
  }
  // Never a button that hides a single row: it would take the place of the row itself.
  const isLong = items.length > MAX_SLICES_SHOWN + 1
  // The remainder comes last whatever its size. When it is one of the five largest it keeps its
  // place at the end of the short list, or the button would hide the slice that weighs most.
  const last = items[items.length - 1]
  const keepsRemainder = isLong && isRemainder(last) && last.percent > items[MAX_SLICES_SHOWN - 1].percent
  const largest = keepsRemainder
    ? [...items.slice(0, MAX_SLICES_SHOWN - 1), last]
    : items.slice(0, MAX_SLICES_SHOWN)
  const shown = isLong && !showsAll ? largest : items

  const rawOpenSlice = selected === null ? null : breakdown.slices.find((s) => s.label === selected)
  const openSlice =
    rawOpenSlice != null && rawOpenSlice.label === 'other' && mergedOtherPercent !== null
      ? mergeOtherSlice(rawOpenSlice, hairlines, mergedOtherPercent)
      : rawOpenSlice
  const openItem = items.find((item) => item.key === selected)
  const toggle = (key: string | null) => setSelected(selected === key ? null : key)

  const list = (
    <ul className="flex flex-col">
      {shown.map((item, i) => {
        const isOpen = item.key !== null && selected === item.key
        return (
          <li key={`${item.label}-${i}`} className="flex flex-col">
            {item.key === null ? (
              // The folded remainder has nothing behind it to open.
              <div className="flex flex-col gap-1.5 py-2">
                <SliceRow item={item} />
              </div>
            ) : (
              <button
                type="button"
                aria-expanded={isOpen}
                onClick={() => toggle(item.key)}
                className={cn(
                  '-mx-2 flex flex-col gap-1.5 rounded-md px-2 py-2 text-left transition-colors hover:bg-muted/60',
                  isOpen && 'bg-muted/60',
                )}
              >
                <SliceRow item={item} />
              </button>
            )}
            {isOpen && openSlice != null && (
              <div className="pt-1 pb-2">
                <SliceContributors slice={openSlice} securities={securities} />
              </div>
            )}
          </li>
        )
      })}
    </ul>
  )

  // Every slice is in the legend, unlike the list: a colour nothing names could not be read. One
  // slice a line, its share at the end: strung along one line, the shares ran into the next name.
  const legend = (
    <ul className={cn('flex min-w-0 flex-col', view === 'treemap' && '@lg:grid @lg:grid-cols-2 @lg:gap-x-6')}>
      {items.map((item, i) => (
        <li key={`${item.label}-${i}`}>
          <button
            type="button"
            disabled={item.key === null}
            onClick={() => toggle(item.key)}
            aria-pressed={selected === item.key}
            className={cn(
              '-mx-2 flex min-h-7 w-[calc(100%+1rem)] items-center gap-2 rounded-md px-2 text-left transition-colors pointer-coarse:min-h-11',
              item.key !== null && 'hover:bg-muted/60',
              item.key !== null && selected === item.key && 'bg-muted/60',
            )}
          >
            <span className="size-2.5 shrink-0 rounded-[2px]" style={{ backgroundColor: item.color }} aria-hidden="true" />
            <Text className="min-w-0 flex-1 [overflow-wrap:anywhere]">{item.label}</Text>
            <Text color="secondary" hasTabularNumbers className="shrink-0">{formatPercent(item.percent)}</Text>
          </button>
        </li>
      ))}
    </ul>
  )
  const chart = (
    <div className="@container flex flex-col gap-3">
      {view === 'donut' ? (
        // Beside its legend once the axis is wide enough for both, over it below. Set at the top, so
        // the two rings stay level whatever the length of each legend.
        <div className="grid grid-cols-1 items-start gap-x-6 gap-y-3 @sm:grid-cols-[minmax(11.5rem,2fr)_minmax(0,3fr)]">
          <BreakdownDonut items={items} selected={selected} onSelect={setSelected} />
          {legend}
        </div>
      ) : (
        <>
          <BreakdownTreemap items={items} selected={selected} onSelect={setSelected} />
          {legend}
        </>
      )}
      {openSlice != null && openItem != null && (
        <SliceContributors slice={openSlice} securities={securities} heading={{ label: openItem.label, color: openItem.color }} />
      )}
    </div>
  )

  return (
    <section aria-labelledby={headingId} className="flex min-w-0 flex-col gap-3">
      <div className="flex items-center gap-1.5">
        <Text as="h3" id={headingId} weight="semibold">{title}</Text>
        <InfoTip
          label={t('analysis.diversification.scoreHelp', { dimension: title })}
          content={t(axis === 'sectors' ? 'analysis.diversification.effectiveSectors' : 'analysis.diversification.effectiveCountries', {
            value: formatDecimal(breakdown.effectiveCount, 1),
            target: breakdown.targetCount,
          })}
        />
      </div>
      {/* No slice, no score: a zero here would grade holdings nobody has placed yet. */}
      {items.length > 0 && (
        <div className="flex items-baseline gap-1.5" data-fact={`score-${axis}`}>
          <Text type="display-3" weight="semibold" hasTabularNumbers>{breakdown.score}</Text>
          <Text color="secondary">{t('analysis.score.outOf')}</Text>
        </div>
      )}
      {unclassifiedValueEur > 0 && (
        <div>
          <UnclassifiedButton
            amountEur={unclassifiedValueEur}
            ariaLabel={t('analysis.diversification.unclassifiedAxisAria', { dimension: title })}
            onClick={onOpenUnclassified}
          />
        </div>
      )}

      {items.length === 0 ? (
        <Text color="secondary">{t('analysis.diversification.noData')}</Text>
      ) : view === 'bar' ? list : chart}
      {isLong && view === 'bar' && (
        <div>
          <Button
            variant="secondary"
            size="sm"
            label={
              showsAll
                ? t('analysis.diversification.showLess')
                : t('analysis.diversification.showMore', { count: items.length - MAX_SLICES_SHOWN })
            }
            onClick={() => setShowsAll(!showsAll)}
          />
        </div>
      )}
    </section>
  )
}

/** The lines missing from a breakdown: what the member can act on, so a card of its own, only when needed. */
function UnclassifiedList({
  data,
  onEdit,
}: {
  data: Diversification
  onEdit: (line: UnclassifiedLine) => void
}) {
  const { t } = useTranslation()
  const money = useMoney()
  const refresh = useRefreshSecurityProfiles()

  const lines = data.unclassified
  const shown = lines.slice(0, MAX_UNCLASSIFIED_SHOWN)
  const hidden = lines.length - shown.length
  // Already looked up and still unplaced: only a person can fix it, so offering a lookup would
  // promise a fix that cannot come.
  const anyPending = lines.some((line) => !line.profileLooked)

  return (
    <Card padding={5}>
      <CardHeader
        title={t('analysis.classification.listTitle')}
        actions={
          anyPending ? (
            <Button
              variant="secondary"
              size="sm"
              icon={<Icon icon={ArrowsClockwise} />}
              label={t('analysis.classification.refresh')}
              isLoading={refresh.isPending}
              onClick={() =>
                refresh.mutate(undefined, {
                  onSuccess: (result) =>
                    toast.success(
                      result.alreadyRunning
                        ? t('analysis.classification.refreshAlready')
                        : t('analysis.classification.refreshQueued', { count: result.queuedTickers }),
                    ),
                })
              }
            />
          ) : undefined
        }
      />

      {/* The line itself opens the classification, as a to-do row does: a "Classify" button
          beside each amount set two things at the end of every line, and none on the lines it
          cannot help. Those lines keep an empty slot where the chevron goes, so every amount
          stands in one column. */}
      <RowList density="compact" edge="outset" hasDividers>
        {shown.map((line) => {
          const isIncomplete = isIncompleteCompositionOnly(data, line.ticker)
          const canEdit = line.accountId != null && !isIncomplete
          const state = line.profileLooked
            ? t('analysis.classification.missing', {
                fields: [
                  line.sectorMissing && t('analysis.classification.sector'),
                  line.countryMissing && t('analysis.classification.country'),
                ]
                  .filter(Boolean)
                  .join(', '),
              })
            : t('analysis.classification.notLookedUp')
          return (
            <ListItem
              key={line.ticker}
              onClick={canEdit ? () => onEdit(line) : undefined}
              label={
                <span className="flex flex-wrap items-baseline gap-x-2">
                  <Text weight="medium" className="[overflow-wrap:anywhere]">{line.name ?? line.ticker}</Text>
                  {line.name && shownTicker(line.ticker) && <Text type="supporting" color="secondary">{line.ticker}</Text>}
                </span>
              }
              description={
                // Why a line cannot be placed is the part to read: at body size, not supporting.
                <Text type={isIncomplete ? 'body' : 'supporting'} color="secondary">
                  {isIncomplete ? t('analysis.diversification.incompleteCompositionHint') : state}
                </Text>
              }
              endContent={
                <span className="flex items-center gap-2">
                  <Text weight="medium" hasTabularNumbers>{money.amount(line.valueEur, undefined, WHOLE)}</Text>
                  <span className="flex size-5 items-center justify-center">
                    {canEdit && <Icon icon="chevronRight" color="secondary" />}
                  </span>
                </span>
              }
            />
          )
        })}
      </RowList>

      {hidden > 0 && (
        <div className="mt-3">
          <Text type="supporting" color="secondary">
            {t('analysis.classification.andMore', { count: hidden })}
          </Text>
        </div>
      )}
    </Card>
  )
}

interface ClassificationTarget {
  accountId: number | null
  ticker: string
  name: string | null
}

/**
 * Analysis → Diversification: the two axes in one card, each with its score over its slices as a
 * list, a donut or a treemap, then the lines missing from either. The card that opened the tab is gone: its sentence repeated the first row of
 * an axis, and a single coverage figure said less than the amount each axis gives for itself.
 */
export function DiversificationSection({ data }: { data: Diversification }) {
  const { t } = useTranslation()
  const [editing, setEditing] = useState<ClassificationTarget | null>(null)
  const [dialogAxis, setDialogAxis] = useState<DiversificationAxis | null>(null)
  const [view, setView] = useState<BreakdownView>(storedView)

  function chooseView(next: BreakdownView) {
    setView(next)
    window.localStorage.setItem(VIEW_STORAGE_KEY, next)
  }

  const hasHoldings = data.totalValueEur > 0
  const hasBreakdowns =
    data.sectors.slices.some((s) => s.percent >= MIN_VISIBLE_PERCENT) ||
    data.countries.slices.some((s) => s.percent >= MIN_VISIBLE_PERCENT)
  const headlineAxis = resolveHeadlineAxis(data)

  if (!hasHoldings) {
    return (
      <Card padding={5}>
        <Text color="secondary">{t('analysis.diversification.noHoldings')}</Text>
      </Card>
    )
  }

  return (
    <div className="flex flex-col gap-4">
      {hasBreakdowns ? (
        <Card padding={5}>
          <CardHeader
            title={t('analysis.diversification.breakdownTitle')}
            actions={
              <SegmentedControl
                label={t('analysis.diversification.viewLabel')}
                value={view}
                onChange={(next) => chooseView(next as BreakdownView)}
                size="sm"
              >
                {VIEWS.map(({ value, icon, labelKey }) => (
                  <SegmentedControlItem
                    key={value}
                    value={value}
                    label={t(labelKey)}
                    icon={<Icon icon={icon} />}
                    isLabelHidden
                  />
                ))}
              </SegmentedControl>
            }
          />
          {/* Side by side once the card can give each axis about 380 px. */}
          <div className="@container">
            <div className="grid items-start gap-x-10 gap-y-8 @3xl:grid-cols-2">
              <BreakdownAxis
                breakdown={data.sectors}
                axis="sectors"
                title={t('analysis.diversification.sectors')}
                securities={data.securities}
                view={view}
                unclassifiedValueEur={axisUnclassifiedValue(data, 'sectors')}
                onOpenUnclassified={() => setDialogAxis('sectors')}
              />
              <BreakdownAxis
                breakdown={data.countries}
                axis="countries"
                title={t('analysis.diversification.countries')}
                securities={data.securities}
                view={view}
                unclassifiedValueEur={axisUnclassifiedValue(data, 'countries')}
                onOpenUnclassified={() => setDialogAxis('countries')}
              />
            </div>
          </div>
        </Card>
      ) : (
        <Card padding={5}>
          <Text color="secondary">{t('analysis.diversification.pendingProfiles')}</Text>
        </Card>
      )}

      {data.unclassified.length > 0 && (
        <UnclassifiedList
          data={data}
          onEdit={(line) =>
            setEditing({ accountId: line.accountId ?? null, ticker: line.ticker, name: line.name })
          }
        />
      )}

      {/* Siblings, not nested: two overlays in one subtree fight over the focus trap. While the
          classification dialog is open, the panel closes, and it comes back when the dialog does. */}
      <UnclassifiedBreakdownDialog
        open={dialogAxis !== null && editing === null}
        axis={dialogAxis ?? headlineAxis}
        data={data}
        onAxisChange={setDialogAxis}
        onClassify={(item) =>
          setEditing({ accountId: item.accountId ?? null, ticker: item.ticker, name: item.name })
        }
        onClose={() => setDialogAxis(null)}
      />

      <HoldingClassificationModal
        open={editing !== null}
        accountId={editing?.accountId ?? null}
        ticker={editing?.ticker ?? null}
        name={editing?.name}
        onClose={() => setEditing(null)}
      />
    </div>
  )
}
