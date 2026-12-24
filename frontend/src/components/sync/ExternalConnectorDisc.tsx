import { useState } from 'react'
import { Plugs } from '@phosphor-icons/react'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import { Avatar, AvatarFallback, AvatarImage } from '@/components/ui/avatar'
import { connectorColor, connectorLogoUrl, connectorName, type ExternalConnector } from '@/features/sync/external-connectors'
import { useDarkTheme } from '@/hooks/use-dark-theme'

/**
 * A connector's disc: the logo its manifest sent, served by Picsou, with its dark variant under
 * the dark palette. Without a logo, or while it loads or when it fails, the colour its accounts
 * take marks it, with its name's initials in an ink that reads on that colour (an empty coloured
 * disc read as a logo that had not loaded). Without a colour it is the neutral disc of the other
 * rows, with a plug.
 */
export function ExternalConnectorDisc({ connector }: { connector: ExternalConnector }) {
  const dark = useDarkTheme()
  const url = connectorLogoUrl(connector, dark)
  // Keyed on the URL, as HoldingLogo: a failed image is not asked again until the URL changes.
  const [failedUrl, setFailedUrl] = useState<string | null>(null)
  if (url && url !== failedUrl) {
    return (
      <Avatar className="size-10 shrink-0">
        <AvatarImage key={url} src={url} alt="" className="object-contain" onError={() => setFailedUrl(url)} />
        <AvatarFallback aria-hidden>
          <Initials connector={connector} />
        </AvatarFallback>
      </Avatar>
    )
  }
  return <Initials connector={connector} />
}

function Initials({ connector }: { connector: ExternalConnector }) {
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
