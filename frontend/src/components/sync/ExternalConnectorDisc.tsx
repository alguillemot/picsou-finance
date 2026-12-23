import { Plugs } from '@phosphor-icons/react'
import { connectorColor, type ExternalConnector } from '@/features/sync/external-connectors'

/**
 * A connector's disc without a logo: a manifest holds no image, so the colour its accounts take
 * is all that marks it. Without one it is the neutral disc of the other rows, with a plug.
 */
export function ExternalConnectorDisc({ connector }: { connector: ExternalConnector }) {
  const color = connectorColor(connector)
  return (
    <span
      aria-hidden="true"
      className="flex size-10 shrink-0 items-center justify-center rounded-full bg-muted text-foreground"
      style={color ? { backgroundColor: color } : undefined}
    >
      {!color && <Plugs className="size-5" />}
    </span>
  )
}
