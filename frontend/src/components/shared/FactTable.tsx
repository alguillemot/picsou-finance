import { Children, createContext, isValidElement, use, type CSSProperties, type ReactNode } from 'react'
import { InfoTip } from '@astryxdesign/core/InfoTip'
import { Text } from '@astryxdesign/core/Text'
import { cn } from '@/lib/utils'
import { layoutFacts } from './fact-layout'

/** The tile's own spans, one per number of tiles a line can hold: `--span-2` to `--span-5`. */
const SpanContext = createContext<CSSProperties>({})

const cssVariables = (name: string, values: Record<number, number>) =>
  Object.fromEntries(Object.entries(values).map(([fit, value]) => [`--${name}-${fit}`, value])) as CSSProperties

/**
 * A card's secondary figures: each one a tile, its name above its value.
 *
 * Three layouts came before it. Figures side by side with nothing between them read as one run of
 * unrelated numbers. One figure a line, its name at one edge of the card and its value at the
 * other, sent the eye across a thousand pixels of nothing to pair the two. Cells with a hairline
 * between them left the last line ragged and the figures adrift in the card. A tile holds its
 * figure on its own ground, so nothing else has to separate two of them: no hairline, not even
 * above the table.
 *
 * One column in a very narrow panel, two on a phone, then up to five as the card widens. Every line
 * is full, with tiles of one width (see `layoutFacts`), so a figure alone takes the whole line.
 * Children are `FactRow`s, or nothing: a component around one would hide its `wide` from the count.
 */
export function FactTable({ children, className, label }: { children: ReactNode; className?: string; label?: string }) {
  const facts = Children.toArray(children).filter((child) => isValidElement<FactRowProps>(child))
  const { columns, spans } = layoutFacts(facts.map((fact) => (fact.props.wide ? 2 : 1)))
  return (
    <div className={cn('@container', className)}>
      <dl
        aria-label={label}
        style={cssVariables('columns', columns)}
        className={cn(
          'grid gap-2',
          // About 11rem a tile: the width of a six-figure amount with its cents.
          '@min-[17rem]:grid-cols-[repeat(var(--columns-2),minmax(0,1fr))]',
          '@min-[34rem]:grid-cols-[repeat(var(--columns-3),minmax(0,1fr))]',
          '@min-[45rem]:grid-cols-[repeat(var(--columns-4),minmax(0,1fr))]',
          '@min-[56rem]:grid-cols-[repeat(var(--columns-5),minmax(0,1fr))]',
        )}
      >
        {facts.map((fact, i) => <SpanContext key={fact.key} value={cssVariables('span', spans[i])}>{fact}</SpanContext>)}
      </dl>
    </div>
  )
}

interface FactRowProps {
  label: ReactNode
  help?: { label: string; content: string }
  /** Already formatted. An amount reads in ink, semibold, in tabular figures. */
  value: ReactNode
  /** A short note on the value, under it: what share of the value a debt is. */
  detail?: ReactNode
  /** A value in words (an address, a note, an account's name): it counts for two tiles. */
  wide?: boolean
  /** Stable id for tests and styles, as `data-fact`. */
  id?: string
}

export function FactRow({ label, help, value, detail, id }: FactRowProps) {
  const spans = use(SpanContext)
  return (
    // The name and the value share the grid's own rows: beside a name that wraps, the values of a
    // line of tiles still stand level.
    <div
      className={cn(
        'row-span-2 grid min-w-0 grid-rows-subgrid gap-y-1 rounded-xl bg-muted px-3 py-3 @min-[34rem]:px-4',
        '@min-[17rem]:col-span-(--span-2) @min-[34rem]:col-span-(--span-3)',
        '@min-[45rem]:col-span-(--span-4) @min-[56rem]:col-span-(--span-5)',
      )}
      style={spans}
      data-fact={id}
    >
      {/* Both are held to the tile's width: a flex item grows to its longest word rather than break it. */}
      <dt className="flex min-w-0 items-center gap-1.5 self-start break-words">
        <span className="min-w-0"><Text type="label" color="secondary">{label}</Text></span>
        {help && <InfoTip label={help.label} content={help.content} />}
      </dt>
      <dd className="flex min-w-0 flex-col items-start gap-0.5 break-words *:max-w-full">
        <Text type="large" weight="semibold" hasTabularNumbers>{value}</Text>
        {detail && <Text type="supporting" color="secondary">{detail}</Text>}
      </dd>
    </div>
  )
}
