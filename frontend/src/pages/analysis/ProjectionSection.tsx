import { useId, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Area, CartesianGrid, ComposedChart, Line, XAxis, YAxis } from 'recharts'
import { Banner } from '@astryxdesign/core/Banner'
import { Card } from '@astryxdesign/core/Card'
import { Link } from '@astryxdesign/core/Link'
import { SegmentedControl, SegmentedControlItem } from '@astryxdesign/core/SegmentedControl'
import { Text } from '@astryxdesign/core/Text'
import { TextInput } from '@astryxdesign/core/TextInput'
import { CardHeader } from '@/components/shared/CardHeader'
import { ChartContainer, ChartTooltip, type ChartConfig } from '@/components/ui/chart'
import { AllocationTrajectory } from './AllocationTrajectory'
import { projectionMoneyAxis, projectionYearTicks } from './projection-axis'
import { ProjectionTooltipFrame, ProjectionTooltipLine } from './ProjectionTooltipFrame'
import { useProjection, useProjectionDateLabel } from '@/features/analysis/hooks'
import { useGoals } from '@/features/goals/hooks'
import { planStatus } from '@/pages/goals/plan-math'
import { useMoney } from '@/hooks/use-money'
import { formatDate, formatPercent, toLocalIsoDate } from '@/lib/utils'
import { AXIS_PROPS, ticksWidth } from '@/lib/chart-axis'
import type { Projection, ProjectionScenario } from '@/types/api'
import { parseCustomRate, projectCustomRate } from './custom-projection'
import { roundProjected } from './projection-rounding'
import {
  buildGoalEditUrl,
  buildRecurringGoalUrl,
  shouldSuggestDetectedInflow,
} from './projection-inflow'

const HORIZONS = [10, 20, 30] as const
const WHOLE = { maximumFractionDigits: 0 }

/**
 * One curve and one range rather than four lines: four greens a few points apart read as one
 * thick stroke, and the question a member brings ("how much, roughly?") has one answer and a
 * spread around it.
 *
 * Everything under the curve is filled: the payments as a deep green ground, the gains in a
 * lighter green from there up to the curve. Two areas drawn apart, with the card showing between
 * them, looked like a chart with a hole in it, and the gain was the part nothing named. The range
 * is a wash behind the bands, its two edges drawn over them: tinting the gains above its low edge
 * made a third band that no legend entry named. The member's own rate is drawn in ink, so it never
 * reads as a scenario.
 */
const GREEN = 'var(--chart-1)'
const CONTRIBUTED_COLOR = 'var(--projection-paid)'
const GAINS_COLOR = 'var(--projection-gain)'
const RANGE_GREEN = 'var(--chart-3)'
const CUSTOM_COLOR = 'var(--foreground)'
/** Room for the first year's label, centred on the plot's left edge. */
const LEFT_MARGIN = 16
/** The fine line along each edge of the range, so its outline holds where the wash is faint. */
const EDGE_OPACITY = 0.5

interface Row {
  date: string
  reference: number
  /** Lowest and highest scenario at that date: a range area takes the pair as its value. */
  range: [number, number]
  contributed: number
  /** What the reference adds to the payments; never below zero, a loss having no area to fill. */
  gains: number
  custom?: number
}

/** The scenario the amount and the curve follow; the payload always carries it. */
function referenceOf(scenarios: ProjectionScenario[]): ProjectionScenario | undefined {
  return scenarios.find((s) => s.key === 'REFERENCE') ?? scenarios[Math.floor(scenarios.length / 2)]
}

function rowsOf(projection: Projection, customRate: number | null): Row[] {
  const { scenarios } = projection
  const reference = referenceOf(scenarios)
  if (!reference) return []
  const custom = customRate == null ? null : projectCustomRate(reference.points, customRate)
  return reference.points.map((point, i) => {
    const values = scenarios.map((s) => s.points[i]?.valueEur ?? point.valueEur)
    return {
      date: point.date,
      reference: point.valueEur,
      range: [Math.min(...values), Math.max(...values)],
      contributed: point.contributedEur,
      gains: Math.max(0, point.valueEur - point.contributedEur),
      ...(custom ? { custom: custom[i]?.valueEur ?? 0 } : {}),
    }
  })
}

interface TooltipProps {
  active?: boolean
  payload?: Array<{ payload: Row }>
  label?: string | number
}

/**
 * The shadcn tooltip prints one row per series, and the range is one series holding two values.
 * This one names each line in words, the range as "from … to …".
 */
function ProjectionTooltip({ active, payload, label }: TooltipProps) {
  const { t } = useTranslation()
  const money = useMoney()
  const dateLabel = useProjectionDateLabel()
  const row = payload?.[0]?.payload
  if (!active || !row) return null
  const whole = (value: number) => money.amount(value, undefined, WHOLE)
  const approx = (value: number) => whole(roundProjected(value))
  return (
    <ProjectionTooltipFrame label={dateLabel(String(label))}>
      <ProjectionTooltipLine swatch={<LineSwatch color={GREEN} />} name={t('analysis.projection.series.reference')} value={approx(row.reference)} />
      <ProjectionTooltipLine
        swatch={<RangeSwatch />}
        name={t('analysis.projection.series.range')}
        value={t('analysis.projection.rangeValue', { low: approx(row.range[0]), high: approx(row.range[1]) })}
      />
      {row.custom != null && (
        <ProjectionTooltipLine swatch={<LineSwatch color={CUSTOM_COLOR} isDashed />} name={t('analysis.projection.series.custom')} value={approx(row.custom)} />
      )}
      <ProjectionTooltipLine swatch={<BandSwatch color={GAINS_COLOR} />} name={t('analysis.projection.series.gains')} value={approx(row.gains)} />
      <ProjectionTooltipLine swatch={<BandSwatch color={CONTRIBUTED_COLOR} />} name={t('analysis.projection.contributed')} value={whole(row.contributed)} />
    </ProjectionTooltipFrame>
  )
}

function LineSwatch({ color, isDashed = false }: { color: string; isDashed?: boolean }) {
  return (
    <svg width="16" height="8" aria-hidden="true" className="shrink-0">
      <line x1="0" y1="4" x2="16" y2="4" stroke={color} strokeWidth="2" strokeDasharray={isDashed ? '4 3' : undefined} />
    </svg>
  )
}

/** A filled band's mark. */
function BandSwatch({ color }: { color: string }) {
  return <span aria-hidden="true" className="size-2.5 shrink-0 rounded-[2px]" style={{ backgroundColor: color }} />
}

/** The range's mark: its wash with the edge it is drawn with, as on the chart. */
function RangeSwatch() {
  return (
    <svg width="12" height="12" aria-hidden="true" className="shrink-0">
      <rect
        x="0.5"
        y="0.5"
        width="11"
        height="11"
        rx="2.5"
        fill={RANGE_GREEN}
        className="[fill-opacity:var(--chart-area-opacity)]"
        stroke={RANGE_GREEN}
        strokeOpacity={EDGE_OPACITY}
      />
    </svg>
  )
}

export function ProjectionSection() {
  const { t } = useTranslation()
  const money = useMoney()
  // The horizon asked for. While it loads the previous answer stays up, so what is on screen is
  // named after `data.years`.
  const [years, setYears] = useState<number>(20)
  const [view, setView] = useState<'wealth' | 'allocation'>('wealth')
  const [customRateRaw, setCustomRateRaw] = useState('')
  const projection = useProjection(years)
  const goals = useGoals()
  // Lazy, like the goals page: the React Compiler forbids reading the clock while rendering.
  const [today] = useState(() => toLocalIsoDate())

  const whole = (value: number) => money.amount(value, undefined, WHOLE)
  const approx = (value: number) => whole(roundProjected(value))
  const rate = (value: number) =>
    formatPercent(value, { fractionDigits: Number.isInteger(value) ? 0 : 1 })

  // Typed and applied as it is typed: the curve answering each keystroke is the point of the field.
  const customRate = parseCustomRate(customRateRaw)
  const data = projection.data
  const rows = useMemo(() => (data ? rowsOf(data, customRate) : []), [data, customRate])
  const last = rows[rows.length - 1]
  const reference = data ? referenceOf(data.scenarios) : undefined
  const rates = (data?.scenarios ?? []).map((s) => s.annualPercent)

  const yAxis = useMemo(
    () => projectionMoneyAxis(Math.max(0, ...rows.flatMap((row) => [row.range[1], row.custom ?? 0]))),
    [rows],
  )
  // Its own gradient id: the range's wash takes the theme's opacity through a stop, which an
  // area's fill-opacity attribute cannot read from CSS.
  const washId = `projection-wash-${useId().replace(/:/g, '')}`

  // A plan that exists but pays nothing this month: name it, and point at it instead of
  // inviting a second plan for the same money. Only when no plan is running: beside a running
  // one, an old plan is a record, not the reason the projection is empty.
  const plans = (goals.data ?? [])
    .filter((g) => g.type === 'RECURRING_INVESTMENT')
    .map((goal) => ({ goal, status: planStatus(goal, today) }))
  const idlePlan = plans.some(({ status }) => status === 'active')
    ? undefined
    : plans.sort((a, b) => (a.status === b.status ? 0 : a.status === 'ended' ? -1 : 1))[0]
  const idlePlanNote = idlePlan ? (
    <Text>
      {idlePlan.status === 'ended' && idlePlan.goal.endDate
        ? t('analysis.projection.planEnded', {
            name: idlePlan.goal.name,
            date: formatDate(idlePlan.goal.endDate),
          })
        : t('analysis.projection.planUpcoming', {
            name: idlePlan.goal.name,
            date: formatDate(idlePlan.goal.startDate ?? ''),
          })}{' '}
      <Link href={buildGoalEditUrl(idlePlan.goal.id)}>{t('analysis.projection.editPlanLink')}</Link>
    </Text>
  ) : null

  if (!data) return null

  const detectedAmount = data.detectedMonthlyInflowEur ?? null
  const detectedActiveMonths = data.detectedInflowActiveMonths ?? null
  const showDetected =
    detectedAmount != null &&
    detectedActiveMonths != null &&
    shouldSuggestDetectedInflow(data.monthlyInflowEur, detectedAmount, detectedActiveMonths)
  const detectedBanner = showDetected ? (
    <Banner
      status="info"
      role="note"
      title={t('analysis.projection.detected', { amount: whole(detectedAmount) })}
      endContent={
        <Link
          href={
            idlePlan
              ? buildGoalEditUrl(idlePlan.goal.id)
              : buildRecurringGoalUrl({
                  amount: data.detectedInflowPrefillAmountEur ?? detectedAmount,
                  accountId: data.detectedInflowAccountId ?? null,
                })
          }
        >
          {idlePlan ? t('analysis.projection.editPlanLink') : t('analysis.projection.createRecurringLink')}
        </Link>
      }
    />
  ) : null
  // With a detected amount on screen, its prefilled link is the better offer: a second, empty
  // "create" link beside it would read as a different action.
  const createPlanLink = showDetected ? null : (
    <Link href={buildRecurringGoalUrl()}>{t('analysis.projection.createRecurringLink')}</Link>
  )

  if (data.baseValueEur <= 0 && data.monthlyInflowEur <= 0) {
    return (
      <Card padding={5}>
        <div className="flex flex-col gap-4">
          {idlePlanNote ?? (
            <Text>
              {t('analysis.projection.nothingToProject')} {createPlanLink}
            </Text>
          )}
          {detectedBanner}
        </div>
      </Card>
    )
  }

  const horizon = (
    <SegmentedControl
      label={t('analysis.projection.horizonLabel')}
      value={String(years)}
      onChange={(value) => setYears(Number(value))}
      size="sm"
    >
      {HORIZONS.map((h) => (
        <SegmentedControlItem key={h} value={String(h)} label={t('analysis.projection.years', { count: h })} />
      ))}
    </SegmentedControl>
  )

  const config = {
    reference: { label: t('analysis.projection.series.reference'), color: GREEN },
    range: { label: t('analysis.projection.series.range'), color: RANGE_GREEN },
    gains: { label: t('analysis.projection.series.gains'), color: GAINS_COLOR },
    contributed: { label: t('analysis.projection.contributed'), color: CONTRIBUTED_COLOR },
    custom: { label: t('analysis.projection.series.custom'), color: CUSTOM_COLOR },
  } satisfies ChartConfig

  const customFinal = last?.custom
  // In whole euros, as shown: a few cents would read "0 € already invested".
  const hasBase = Math.round(data.baseValueEur) > 0
  // Neither condition covers the other: a plan that starts later pays nothing this month but adds to
  // the total, and one into property or an alternative asset pays this month but adds nothing to it.
  const hasTotal =
    last != null && (data.monthlyInflowEur > 0 || Math.round(last.contributed - data.baseValueEur) > 0)
  const yWidth = ticksWidth(yAxis.ticks, money.tick)

  // The assumptions behind the amount: always there, never in the way.
  const resultHelp = [
    t('analysis.projection.scopeHelp'),
    reference && t('analysis.projection.rateHelp', { rate: rate(reference.annualPercent) }),
    rates.length > 1 &&
      t('analysis.projection.rangeHelp', { low: rate(Math.min(...rates)), high: rate(Math.max(...rates)) }),
    t('analysis.projection.howBody'),
  ]
    .filter(Boolean)
    .join(' ')
  // No link at all when a detected inflow is offered instead.
  const planNote = idlePlanNote ?? (createPlanLink && <Text>{createPlanLink}</Text>)

  const legend = (
    <ul className="flex min-w-0 flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground sm:pt-1.5">
      <li className="inline-flex items-center gap-1.5">
        <LineSwatch color={GREEN} />
        {t('analysis.projection.series.reference')}
      </li>
      {rates.length > 1 && (
        <li className="inline-flex items-center gap-1.5">
          <RangeSwatch />
          {t('analysis.projection.series.range')}
        </li>
      )}
      {customRate != null && (
        <li className="inline-flex items-center gap-1.5">
          <LineSwatch color={CUSTOM_COLOR} isDashed />
          {t('analysis.projection.series.custom')}
        </li>
      )}
      <li className="inline-flex items-center gap-1.5">
        <BandSwatch color={GAINS_COLOR} />
        {t('analysis.projection.series.gains')}
      </li>
      <li className="inline-flex items-center gap-1.5">
        <BandSwatch color={CONTRIBUTED_COLOR} />
        {t('analysis.projection.contributed')}
      </li>
    </ul>
  )

  return (
    <div className="flex flex-col gap-4">
      {detectedBanner}
      <div className="grid items-start gap-4 lg:grid-cols-3">
        <div className="flex min-w-0 flex-col gap-4">
          <Card padding={5}>
            <CardHeader title={t('analysis.projection.resultTitle', { years: data.years })} help={resultHelp} />
            {last && (
              <div className="flex flex-col gap-3">
                <Text type="display-3" weight="semibold" hasTabularNumbers data-fact="result">
                  {approx(last.reference)}
                </Text>
                {rates.length > 1 && (
                  <Text type="supporting" color="secondary" hasTabularNumbers data-fact="range">
                    {t('analysis.projection.rangeLine', { low: approx(last.range[0]), high: approx(last.range[1]) })}
                  </Text>
                )}
              </div>
            )}
          </Card>

          <Card padding={5}>
            {/* The month counts every plan running now, a property fund included. The other two
                amounts leave out property, loans and alternatives, and the total adds the plans to
                come: neither follows from the month, so the icon says why. */}
            <CardHeader title={t('analysis.projection.contributed')} help={t('analysis.projection.baseHelp')} />
            <div className="flex flex-col gap-3">
              <div className="flex items-baseline gap-1.5" data-fact="monthly">
                <Text type="display-3" weight="semibold" hasTabularNumbers>{whole(data.monthlyInflowEur)}</Text>
                <Text color="secondary">{t('analysis.projection.perMonth')}</Text>
              </div>
              {/* In view, not behind the icon: 200 a month under a total of 148 000 would seem to be
                  what the payments alone make. */}
              {(hasBase || hasTotal) && (
                <div className="flex flex-col gap-1">
                  {hasBase && (
                    <Text type="supporting" color="secondary" hasTabularNumbers data-fact="base">
                      {t('analysis.projection.alreadyInvested', { amount: whole(data.baseValueEur) })}
                    </Text>
                  )}
                  {/* With nothing ever paid in, the total would only repeat the starting point. */}
                  {hasTotal && (
                    <Text type="supporting" color="secondary" hasTabularNumbers data-fact="contributed">
                      {t('analysis.projection.contributedTotal', { amount: whole(last.contributed), years: data.years })}
                    </Text>
                  )}
                </div>
              )}
              {data.monthlyInflowEur <= 0 && planNote}
            </div>
          </Card>
        </div>

        <div className="min-w-0 lg:col-span-2">
          <Card padding={5}>
            <CardHeader
              title={t('analysis.projection.chartTitle')}
              help={view === 'allocation' ? t('analysis.projection.allocationHint') : undefined}
              actions={horizon}
            />
            <div className="flex flex-col gap-4">
              {/* Named over the plot, as on the value charts: the curve, the range and the payments
                  are three kinds of mark, and colour alone would not tell them apart. The legend is
                  what wraps when a custom rate adds a name to it: the switch must not move while the
                  member types, so on a phone it stands above the legend, not under it. */}
              <div className="flex flex-col-reverse items-start gap-x-4 gap-y-3 sm:flex-row sm:justify-between">
                {view === 'wealth' && legend}
                <SegmentedControl
                  label={t('analysis.projection.viewLabel')}
                  value={view}
                  onChange={(value) => setView(value as 'wealth' | 'allocation')}
                  size="sm"
                  className={view === 'wealth' ? 'shrink-0' : 'shrink-0 sm:ml-auto'}
                >
                  <SegmentedControlItem value="wealth" label={t('analysis.projection.views.wealth')} />
                  <SegmentedControlItem value="allocation" label={t('analysis.projection.views.allocation')} />
                </SegmentedControl>
              </div>

              {view === 'allocation' ? (
                <AllocationTrajectory allocation={data.allocation} />
              ) : (
                <>
                  <ChartContainer config={config} className="aspect-auto h-[260px] w-full sm:h-[320px]">
                    <ComposedChart data={rows} margin={{ left: LEFT_MARGIN, right: 0, top: 8, bottom: 0 }}>
                      <defs>
                        <linearGradient id={washId} x1="0" y1="0" x2="0" y2="1">
                          <stop offset="0" stopColor={RANGE_GREEN} className="[stop-opacity:var(--chart-area-opacity)]" />
                          <stop offset="1" stopColor={RANGE_GREEN} className="[stop-opacity:var(--chart-area-opacity)]" />
                        </linearGradient>
                      </defs>
                      <CartesianGrid vertical={false} stroke="var(--border)" />
                      <XAxis
                        dataKey="date"
                        {...AXIS_PROPS}
                        ticks={projectionYearTicks(rows.map((row) => row.date))}
                        interval={0}
                        tickFormatter={(value: string) => value.slice(0, 4)}
                      />
                      {/* On the right, where the eye ends a line, as on every value chart. */}
                      <YAxis
                        orientation="right"
                        {...AXIS_PROPS}
                        width={yWidth}
                        domain={[0, yAxis.max]}
                        ticks={yAxis.ticks}
                        tickFormatter={money.tick}
                      />
                      <ChartTooltip cursor={{ stroke: 'var(--border)' }} content={<ProjectionTooltip />} />
                      <Area type="monotone" dataKey="range" stroke="none" fill={`url(#${washId})`} dot={false} activeDot={false} />
                      {/* Stacked, so the gains start where the payments end: the curve is their sum. */}
                      <Area type="monotone" dataKey="contributed" stackId="amount" stroke="none" fill={CONTRIBUTED_COLOR} fillOpacity={1} dot={false} activeDot={false} />
                      <Area type="monotone" dataKey="gains" stackId="amount" stroke="none" fill={GAINS_COLOR} fillOpacity={1} dot={false} activeDot={false} />
                      <Area
                        type="monotone"
                        dataKey="range"
                        stroke={RANGE_GREEN}
                        strokeOpacity={EDGE_OPACITY}
                        strokeWidth={1}
                        fill="none"
                        dot={false}
                        activeDot={false}
                      />
                      {customRate != null && (
                        <Line type="monotone" dataKey="custom" stroke={CUSTOM_COLOR} strokeWidth={2} strokeDasharray="6 4" dot={false} activeDot={{ r: 4 }} />
                      )}
                      <Line
                        type="monotone"
                        dataKey="reference"
                        stroke={GREEN}
                        strokeWidth={2}
                        dot={false}
                        activeDot={{ r: 4 }}
                      />
                    </ComposedChart>
                  </ChartContainer>

                  <div className="flex flex-col gap-3 border-t border-border pt-4 sm:flex-row sm:items-end sm:gap-4">
                    {/* The whole width on a phone, where an 11rem field would fold its own label. */}
                    <div className="w-full sm:w-52 sm:shrink-0">
                      <TextInput
                        label={t('analysis.projection.customRateLabel')}
                        description={t('analysis.projection.customRateUnit')}
                        value={customRateRaw}
                        onChange={setCustomRateRaw}
                        inputMode="decimal"
                        hasClear
                        width="100%"
                        status={
                          customRateRaw.trim() !== '' && customRate == null
                            ? { type: 'error', message: t('analysis.projection.customRateInvalid') }
                            : undefined
                        }
                      />
                    </div>
                    {/* Nothing beside an unreadable entry: the field's own message says what is wrong. */}
                    {customRate != null && customFinal != null && last ? (
                      <Text color="secondary" className="sm:pb-1.5">
                        {t('analysis.projection.customRateResult', {
                          years: data.years,
                          amount: approx(customFinal),
                          gains: approx(Math.max(0, customFinal - last.contributed)),
                        })}
                      </Text>
                    ) : null}
                  </div>
                </>
              )}
            </div>
          </Card>
        </div>
      </div>
    </div>
  )
}
