import { Plugs } from '@phosphor-icons/react'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import { connectorColor, connectorName, type ExternalConnector } from '@/features/sync/external-connectors'

/**
 * A connector's disc without a logo: a manifest holds no image, so the colour its accounts take
 * marks it, with its name's initials in an ink that reads on that colour (an empty coloured disc
 * read as a logo that had not loaded). Without a colour it is the neutral disc of the other
 * rows, with a plug.
 */
export function ExternalConnectorDisc({ connector }: { connector: ExternalConnector }) {
  const color = connectorColor(connector)
  if (color) {
    return <MerchantAvatar label={connectorName(connector)} color={color} className="size-10 text-sm" />
  }
  return (
    <span
      aria-hidden="true"
      className="flex size-10 shrink-0 items-center justify-center rounded-full bg-muted text-foreground"
    >
      <Plugs className="size-5" />
    </span>
  )
}
