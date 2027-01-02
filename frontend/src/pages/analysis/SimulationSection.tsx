import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import type { TFunction } from 'i18next'
import { Badge } from '@astryxdesign/core/Badge'
import { Banner } from '@astryxdesign/core/Banner'
import { Button } from '@astryxdesign/core/Button'
import { Card } from '@astryxdesign/core/Card'
import { ProgressBar } from '@astryxdesign/core/ProgressBar'
import { SegmentedControl, SegmentedControlItem } from '@astryxdesign/core/SegmentedControl'
import { Selector, type SelectorOptionType } from '@astryxdesign/core/Selector'
import { Skeleton } from '@astryxdesign/core/Skeleton'
import { Text } from '@astryxdesign/core/Text'
import { CardHeader } from '@/components/shared/CardHeader'
import { ErrorState } from '@/components/shared/ErrorState'
import { useAllocationTargets, useProjection } from '@/features/analysis/hooks'
import { useDashboard } from '@/features/dashboard/hooks'
import { useGoals } from '@/features/goals/hooks'
import { useMoney } from '@/hooks/use-money'
import { signedAmountClass } from '@/lib/money'
import { formatPercent, localeFromLanguage, toDate, toLocalIsoDate } from '@/lib/utils'
import type { WealthPyramid } from '@/types/api'
import {
  EMPTY_DRAFT,
  MAX_MONTHS,
  PRESETS,
  PRESET_GROUPS,
  SHOCK_CLASSES,
  parseDraft,
  simulate,
  type Assumptions,
  type CustomDraft,
  type GoalImpact,
  type Scenario,
  type SimulationResult,
} from './simulation'
import { CustomScenarioForm } from './CustomScenarioForm'

const CUSTOM = 'custom'

/**
 * Presets whose name already says the whole shock ("Stocks down 20%"): what they do is not written
 * again under the selector. "2008 financial crisis" needs it, and so does inflation, whose name
 * does not say that cash is what loses.
 */
const NAMED_SHOCKS: ReadonlySet<string> = new Set(['equity20', 'equity35', 'equity50', 'cryptoCrash', 'incomeLoss'])

const WHOLE = { maximumFractionDigits: 0 }

type DetailView = 'class' | 'account'

function round2(value: number): number {
  return Math.round(value * 100) / 100
}

/**
 * A shock as the member would say it: "−20 %", and "−12,5 %" only when the decimal says something.
 * The inflation preset's −16,04 % reads "−16 %", the precision of a 6 % assumption.
 */
function shockPercent(value: number): string {
  const tenths = Math.round(value * 10) / 10
  return formatPercent(tenths, { fractionDigits: Number.isInteger(tenths) ? 0 : 1, signed: true })
}

/** What a scenario does, in words: "actions et ETF −50 %, immobilier −15 % et crypto −70 %". */
function describeShocks(scenario: Scenario, t: TFunction, locale: string): string | null {
  const parts = [
    ...SHOCK_CLASSES.filter((cls) => (scenario.shocks[cls] ?? 0) !== 0).map((cls) =>
      t(`analysis.simulation.shockPart.${cls}`, { percent: shockPercent(scenario.shocks[cls] ?? 0) }),
    ),
    ...(scenario.incomeLossMonths > 0
      ? [t('analysis.simulation.shockPart.incomeLoss', { count: scenario.incomeLossMonths })]
      : []),
  ]
  return parts.length === 0 ? null : new Intl.ListFormat(locale, { type: 'conjunction' }).format(parts)
}

function capitalized(text: string, locale: string): string {
  return text.charAt(0).toLocaleUpperCase(locale) + text.slice(1)
}

/** "15 mois", "2 ans", "2 ans et 3 mois": past a year, a count of months is hard to picture. */
function duration(months: number, t: TFunction): string {
  if (months < 12) return t('analysis.simulation.duration.months', { count: months })
  const years = t('analysis.simulation.duration.years', { count: Math.floor(months / 12) })
  const rest = months % 12
  return rest === 0
    ? years
    : t('analysis.simulation.duration.both', {
        years,
        months: t('analysis.simulation.duration.months', { count: rest }),
      })
}

interface ImpactRow {
  key: string
  label: string
  beforeEur: number
  afterEur: number
}

/**
 * One class or account after the shock, as a tier of the Balance tab: its amount over a bar, today's
 * level marked on the same bar and the change under it. Only what moves carries a mark and a change;
 * the change alone takes a colour, through the same helper as every other gain or loss.
 *
 * The bar works in shares of the scale, not in euros: Astryx copies its values into `aria-valuenow`
 * and `aria-valuemax`, where privacy mode could not mask them.
 */
function ImpactItem({ row, scaleEur }: { row: ImpactRow; scaleEur: number }) {
  const { t } = useTranslation()
  const money = useMoney()
  const whole = (v: number) => money.amount(v, undefined, WHOLE)
  // A row that starts at zero (the expenses paid without income) is a change and nothing else: its
  // own value takes the colour, and a line under it would only repeat it.
  const isOnlyChange = row.beforeEur === 0
  // In whole euros, as shown: a change of a few cents would print as "−0 €".
  const change = isOnlyChange ? 0 : Math.round(row.afterEur - row.beforeEur)
  const share = (v: number) => (v / scaleEur) * 100
  // A debt has no bar: a length from zero can only draw what is owned.
  const hasBar = row.afterEur >= 0
  const hasMark = change !== 0 && hasBar && row.beforeEur > 0
  const today = t('analysis.simulation.todayMark', { value: whole(row.beforeEur) })

  return (
    <li className="flex flex-col gap-2 border-b border-border py-3.5 first:pt-0 last:border-b-0 last:pb-0">
      <div className="flex items-baseline justify-between gap-3">
        <Text weight="medium" className="min-w-0 [overflow-wrap:anywhere]">{row.label}</Text>
        <Text weight="semibold" hasTabularNumbers className="shrink-0">
          <span className={isOnlyChange ? signedAmountClass(row.afterEur) : undefined}>{whole(row.afterEur)}</span>
        </Text>
      </div>
      {hasBar && (
        <ProgressBar
          label={t('analysis.simulation.rowBar', { label: row.label })}
          isLabelHidden
          value={share(row.afterEur)}
          // Read out instead of the share, which is of an internal scale.
          formatValueLabel={() => whole(row.afterEur)}
          marks={hasMark ? [{ value: share(row.beforeEur), label: today }] : undefined}
        />
      )}
      {/* A home worth less than its loan after the shock: no bar left to mark, so it is written. */}
      {change !== 0 && !hasMark && (
        <Text type="supporting" color="secondary" hasTabularNumbers>{today}</Text>
      )}
      {change !== 0 && (
        <Text type="supporting" hasTabularNumbers>
          <span className={signedAmountClass(change)}>
            {change > 0 ? '+' : ''}
            {whole(change)}
          </span>
        </Text>
      )}
    </li>
  )
}

function ImpactList({ rows }: { rows: ImpactRow[] }) {
  // One scale for every bar, so they compare. A little over the largest amount: a mark at the very
  // end of the track would stick out of its rounded edge.
  const scaleEur = 1.02 * Math.max(1, ...rows.flatMap((row) => [row.beforeEur, row.afterEur]))
  return (
    <ul className="flex flex-col">
      {rows
        // A class the member does not hold is nothing before and nothing after.
        .filter((row) => Math.round(row.beforeEur) !== 0 || Math.round(row.afterEur) !== 0)
        .map((row) => (
          <ImpactItem key={row.key} row={row} scaleEur={scaleEur} />
        ))}
    </ul>
  )
}

/** One sentence per goal: when it was due, when it would be, and what that means for a reached one. */
function goalSentence(goal: GoalImpact, t: TFunction, month: (ym: string) => string): string {
  const years = MAX_MONTHS / 12
  if (goal.reached) {
    if (goal.afterMonth == null) return t('analysis.simulation.goalStatus.reachedLost', { years })
    return goal.slipMonths === 0
      ? t('analysis.simulation.goalStatus.reachedKept')
      : t('analysis.simulation.goalStatus.reachedAgain', { after: month(goal.afterMonth) })
  }
  if (goal.beforeMonth == null) return t('analysis.simulation.goalStatus.noDate')
  if (goal.afterMonth == null) {
    return t('analysis.simulation.goalStatus.lost', { before: month(goal.beforeMonth), years })
  }
  return goal.slipMonths === 0
    ? t('analysis.simulation.goalStatus.same', { month: month(goal.beforeMonth) })
    : t('analysis.simulation.goalStatus.slipped', { before: month(goal.beforeMonth), after: month(goal.afterMonth) })
}

function GoalsCard({ goals }: { goals: GoalImpact[] }) {
  const { t, i18n } = useTranslation()
  const locale = localeFromLanguage(i18n.resolvedLanguage ?? i18n.language)
  const month = (ym: string) =>
    new Intl.DateTimeFormat(locale, { month: 'long', year: 'numeric' }).format(toDate(`${ym}-01`))

  return (
    <Card padding={5}>
      <CardHeader title={t('analysis.simulation.goals')} />
      <ul className="flex flex-col">
        {goals.map((goal) => (
          <li
            key={goal.goalId}
            className="flex flex-col gap-1 border-b border-border py-3 first:pt-0 last:border-b-0 last:pb-0"
          >
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
              <Text weight="medium" className="min-w-0">{goal.name}</Text>
              {/* A goal pushed back is a delay to watch, not a failure: the warning badge, the theme's
                  grey under the One Voice rule, never red. */}
              {goal.slipMonths != null && goal.slipMonths > 0 && (
                <Badge variant="warning" label={t('analysis.simulation.slip', { count: goal.slipMonths })} />
              )}
            </div>
            <Text color="secondary">{goalSentence(goal, t, month)}</Text>
          </li>
        ))}
      </ul>
    </Card>
  )
}

/**
 * The answer, shaped like the Balance tab's cards: the net worth after the shock, how much of it is
 * left, and how long it takes to come back. Today's net worth and what the duration rests on (the
 * savings, the return, the months without income) are behind the info icon.
 */
function AfterCard({
  beforeEur,
  afterEur,
  result,
  scenario,
  assumptions,
}: {
  beforeEur: number
  afterEur: number
  result: SimulationResult
  scenario: Scenario
  assumptions: Assumptions
}) {
  const { t } = useTranslation()
  const money = useMoney()
  const whole = (v: number) => money.amount(v, undefined, WHOLE)
  const change = Math.round(afterEur - beforeEur)

  const rate = formatPercent(assumptions.annualReturnPercent)
  const monthly = whole(assumptions.monthlySavingsEur)
  const recovery =
    change >= 0
      ? null
      : result.recoveryMonths == null
        ? t('analysis.simulation.recovery.never', { years: MAX_MONTHS / 12 })
        : assumptions.monthlySavingsEur <= 0
          ? t('analysis.simulation.recovery.returnOnly', { rate, duration: duration(result.recoveryMonths, t) })
          : scenario.incomeLossMonths > 0
            ? t('analysis.simulation.recovery.paused', {
                count: scenario.incomeLossMonths,
                monthly,
                rate,
                duration: duration(result.recoveryMonths, t),
              })
            : t('analysis.simulation.recovery.savings', { monthly, rate, duration: duration(result.recoveryMonths, t) })
  const help =
    change === 0
      ? undefined
      : [t('analysis.simulation.todayHelp', { value: whole(beforeEur) }), recovery].filter(Boolean).join(' ')

  return (
    <Card padding={5}>
      <CardHeader title={t('analysis.simulation.afterTitle')} help={help} />
      <div className="flex flex-col gap-3">
        {/* The change goes under the figure, as on every other card: two amounts on one line read as one. */}
        <div className="flex flex-col gap-1" data-fact="after">
          <Text type="display-3" weight="semibold" hasTabularNumbers>{whole(afterEur)}</Text>
          {change !== 0 && (
            <Text hasTabularNumbers>
              <span className={signedAmountClass(change)}>
                {change > 0 ? '+' : ''}
                {whole(change)}
              </span>
            </Text>
          )}
        </div>
        {/* What is left of today's net worth: only a loss leaves a part of it, and a share of a net
            worth at or below zero says nothing. */}
        {change < 0 && beforeEur > 0 && (
          <ProgressBar
            label={t('analysis.simulation.keptBar')}
            isLabelHidden
            value={Math.max(0, (afterEur / beforeEur) * 100)}
          />
        )}
        {change === 0 && (
          <Text type="supporting" color="secondary">{t('analysis.simulation.unchanged')}</Text>
        )}
        {change < 0 && (
          <Text type="supporting" color="secondary" data-fact="recovery">
            {result.recoveryMonths == null
              ? t('analysis.simulation.recoveryNever', { years: MAX_MONTHS / 12 })
              : t('analysis.simulation.recoveryIn', { duration: duration(result.recoveryMonths, t) })}
          </Text>
        )}
      </div>
    </Card>
  )
}

/**
 * Analysis → Scénarios: a shock applied to today's figures. The scenario and its answer in one
 * column, with the savings goals it pushes back; every class or account it touches beside them.
 * Nothing is written: every figure is computed in the browser from payloads the app already loads.
 */
export function SimulationSection({
  pyramid,
  onConfigureExpenses,
}: {
  pyramid: WealthPyramid
  onConfigureExpenses?: () => void
}) {
  const { t, i18n } = useTranslation()
  const locale = localeFromLanguage(i18n.resolvedLanguage ?? i18n.language)
  const [presetId, setPresetId] = useState(PRESETS[0].id)
  const [draft, setDraft] = useState<CustomDraft>(EMPTY_DRAFT)
  const [view, setView] = useState<DetailView>('class')
  const goals = useGoals()
  const projection = useProjection(20)
  const targets = useAllocationTargets()
  const dashboard = useDashboard()
  const queries = [goals, projection, targets, dashboard]
  const loading = queries.some((q) => q.isLoading)
  // A failed query must not pass for an empty answer: no goals, no return, no expenses.
  const failed = queries.filter((q) => q.isError)

  const defaults = useMemo<Assumptions>(() => ({
    annualReturnPercent:
      projection.data?.scenarios.find((s) => s.key === 'REFERENCE')?.annualPercent ?? 0,
    monthlySavingsEur: projection.data?.monthlyInflowEur ?? 0,
    monthlyExpensesEur: targets.data?.monthlyEssentialExpenses ?? 0,
  }), [projection.data, targets.data])

  // An invalid custom field shows no result rather than a figure computed from half the input.
  const active = useMemo(() => {
    if (presetId === CUSTOM) return parseDraft(draft, defaults)
    return { scenario: (PRESETS.find((p) => p.id === presetId) ?? PRESETS[0]).scenario, assumptions: defaults }
  }, [presetId, draft, defaults])

  const result = useMemo(
    () => active && simulate(pyramid, goals.data ?? [], active.scenario, active.assumptions, toLocalIsoDate()),
    [pyramid, goals.data, active],
  )

  // Without stated expenses a loss of income would read as "no impact": ask for them instead.
  // A custom expenses field the member filled in, zero included, states the figure: it is not missing.
  const expensesStated = presetId === CUSTOM && draft.monthlyExpenses.trim() !== ''
  const expensesMissing =
    active != null &&
    active.scenario.incomeLossMonths > 0 &&
    active.assumptions.monthlyExpensesEur <= 0 &&
    !expensesStated

  // The scenario starts from the net worth the dashboard shows, not from the pyramid's total: the
  // pyramid leaves out other loans, cards and money lent to relatives, so the tab used to open on
  // a figure the member had never seen. A market shock does not move those, so they are carried
  // over unchanged as a row of their own and both views still add up to the answer.
  const restEur = result && dashboard.data ? round2(dashboard.data.totalNetWorth - result.beforeEur) : 0
  const hasRest = Math.abs(restEur) >= 0.5

  const options: SelectorOptionType[] = [
    ...PRESET_GROUPS.map((group) => ({
      type: 'section' as const,
      title: t(`analysis.simulation.presetGroups.${group.id}`),
      options: group.presets.map((id) => {
        const preset = PRESETS.find((p) => p.id === id)
        const shocks = preset ? describeShocks(preset.scenario, t, locale) : null
        return {
          value: id,
          label: t(`analysis.simulation.presets.${id}`),
          description: shocks ? capitalized(shocks, locale) : undefined,
        }
      }),
    })),
    { type: 'divider' as const },
    { value: CUSTOM, label: t('analysis.simulation.presets.custom'), description: t('analysis.simulation.customDescription') },
  ]

  // Under the selector only when it adds to the name chosen above it. A custom scenario is the form
  // below, already in the member's own figures; empty, it says what to do.
  const applied =
    active == null || NAMED_SHOCKS.has(presetId)
      ? null
      : describeShocks(active.scenario, t, locale)
  const scenarioNote =
    presetId === CUSTOM
      ? active != null && applied == null && t('analysis.simulation.appliedNone')
      : applied && capitalized(applied, locale)

  const rowsByClass: ImpactRow[] = result
    ? [
        ...result.byClass.map((c) => ({
          key: c.cls,
          label: t(`analysis.simulation.classes.${c.cls}`),
          beforeEur: c.beforeEur,
          afterEur: c.afterEur,
        })),
        ...(hasRest ? [{ key: 'rest', label: t('analysis.simulation.rows.rest'), beforeEur: restEur, afterEur: restEur }] : []),
        ...(result.incomeLossEur > 0
          ? [{ key: 'incomeLoss', label: t('analysis.simulation.rows.incomeLoss'), beforeEur: 0, afterEur: -result.incomeLossEur }]
          : []),
      ]
    : []
  const accountRows = result?.byAccount.filter((row) => row.kind !== 'incomeLoss') ?? []
  const rowsByAccount: ImpactRow[] = result
    ? [
        ...accountRows.map((row) => ({
          key: `${row.kind}-${row.accountId ?? ''}`,
          label: row.kind === 'account' ? row.name ?? '' : t(`analysis.simulation.rows.${row.kind}`),
          beforeEur: row.beforeEur,
          afterEur: row.afterEur,
        })),
        ...(hasRest ? [{ key: 'rest', label: t('analysis.simulation.rows.rest'), beforeEur: restEur, afterEur: restEur }] : []),
        // Last in both views, so each one reads down to the total.
        ...(result.incomeLossEur > 0
          ? [{ key: 'incomeLoss', label: t('analysis.simulation.rows.incomeLoss'), beforeEur: 0, afterEur: -result.incomeLossEur }]
          : []),
      ]
    : []

  const showResult = !loading && failed.length === 0 && active != null && result != null && !expensesMissing

  return (
    <div className="grid items-start gap-4 lg:grid-cols-2">
      <div className="flex min-w-0 flex-col gap-4">
        <Card padding={5}>
          <div className="flex flex-col gap-4">
            <div className="flex flex-col gap-2">
              <Selector
                label={t('analysis.simulation.title')}
                options={options}
                value={presetId}
                onChange={(value) => value && setPresetId(value)}
                presentation="adaptive"
                width="100%"
              />
              {scenarioNote && <Text type="supporting" color="secondary" data-fact="shock">{scenarioNote}</Text>}
            </div>

            {presetId === CUSTOM && (
              <div className="border-t border-border pt-4">
                <CustomScenarioForm draft={draft} defaults={defaults} onChange={setDraft} />
              </div>
            )}
            {active == null && <Text color="secondary">{t('analysis.simulation.custom.invalid')}</Text>}
          </div>
        </Card>

        {loading && <Skeleton height={176} index={0} />}
        {failed.length > 0 && !loading && (
          <ErrorState title={t('analysis.error')} onRetry={() => failed.forEach((q) => void q.refetch())} />
        )}
        {!loading && failed.length === 0 && expensesMissing && (
          <Banner
            status="info"
            title={t('analysis.simulation.expensesMissing')}
            endContent={
              onConfigureExpenses ? (
                <Button
                  variant="secondary"
                  size="sm"
                  label={t('analysis.simulation.configureExpenses')}
                  onClick={onConfigureExpenses}
                />
              ) : undefined
            }
          />
        )}
        {showResult && (
          <AfterCard
            beforeEur={result.beforeEur + restEur}
            afterEur={result.afterEur + restEur}
            result={result}
            scenario={active.scenario}
            assumptions={active.assumptions}
          />
        )}
        {showResult && result.goals.length > 0 && <GoalsCard goals={result.goals} />}
      </div>

      {loading && <Skeleton height={336} index={1} />}
      {showResult && (
        <Card padding={5}>
          <CardHeader
            title={t('analysis.simulation.detailTitle')}
            actions={
              <SegmentedControl
                label={t('analysis.simulation.detailView')}
                value={view}
                onChange={(value) => setView(value as DetailView)}
                size="sm"
              >
                <SegmentedControlItem value="class" label={t('analysis.simulation.byClass')} />
                <SegmentedControlItem value="account" label={t('analysis.simulation.byAccount')} />
              </SegmentedControl>
            }
          />
          <ImpactList rows={view === 'class' ? rowsByClass : rowsByAccount} />
        </Card>
      )}
    </div>
  )
}
