import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from '@astryxdesign/core/Link'
import { Text } from '@astryxdesign/core/Text'
import { Warning } from '@phosphor-icons/react'
import {
  connectorName, externalConnectorPath, needsReconnect, type ExternalConnector,
} from '@/features/sync/external-connectors'
import { useExternalConnectors } from '@/features/sync/external-hooks'
import { cn, FRESHNESS_TEXT_CLASS } from '@/lib/utils'

/** What is wrong with the connection that feeds an account, in the panel's own words. */
interface ExternalConnectionAlert {
  connector: ExternalConnector
  /** The locale key of the state: the one the connector's page shows. */
  labelKey: 'sync.external.needsReconnect' | 'sync.external.unavailableLabel'
}

/**
 * The state of the connection behind an account an external connector feeds, when it no longer
 * updates the account: the session ended, or the connector does not answer. Null for a
 * connection that works, for any other account, for a script's pushes (a source that is no
 * connector) and until the list is read. The list is asked for only when the account has a source.
 */
function useExternalConnectionAlert(
  account: { externalSource?: string | null } | null | undefined,
): ExternalConnectionAlert | null {
  const source = account?.externalSource
  const { connectors } = useExternalConnectors(Boolean(source))
  const connector = source ? connectors.find((candidate) => candidate.id === source) : undefined
  if (!connector?.session.connected) return null
  if (connector.status === 'UNAVAILABLE') return { connector, labelKey: 'sync.external.unavailableLabel' }
  return needsReconnect(connector.session) ? { connector, labelKey: 'sync.external.needsReconnect' } : null
}

/**
 * The alert as one line of a row that is already a link: a glyph and the words, no control.
 * `children` is what the row says when the connection works. Drawn only for an account that has
 * a source, so that no other row asks for the connectors.
 */
export function ExternalConnectionAlertLine({ account, children }: {
  account: { externalSource?: string | null }
  children: ReactNode
}) {
  const { t } = useTranslation()
  const alert = useExternalConnectionAlert(account)
  if (!alert) return children
  return (
    <span className={cn('flex items-center gap-1 text-xs', FRESHNESS_TEXT_CLASS.stale)} data-connection-alert>
      <Warning className="size-3.5 shrink-0" aria-hidden />
      {t(alert.labelKey)}
    </span>
  )
}

/** The alert on the account's own page: the words, and the way to the connector's page. */
export function ExternalConnectionAlertNotice({ account }: { account: { externalSource?: string | null } }) {
  const { t } = useTranslation()
  const alert = useExternalConnectionAlert(account)
  if (!alert) return null
  return (
    <div className="flex flex-wrap items-center gap-x-2 gap-y-1" data-connection-alert>
      <span className={cn('flex items-center gap-1', FRESHNESS_TEXT_CLASS.stale)}>
        <Warning className="size-4 shrink-0" aria-hidden />
        <Text type="supporting" color="inherit" weight="medium">{t(alert.labelKey)}</Text>
      </span>
      <Link href={externalConnectorPath(alert.connector.id)} type="supporting">
        {t('sync.external.openOne', { name: connectorName(alert.connector) })}
      </Link>
    </div>
  )
}
