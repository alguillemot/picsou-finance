import { useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { useLocation } from 'react-router'
import { Badge } from '@astryxdesign/core/Badge'
import { Card } from '@astryxdesign/core/Card'
import { Code } from '@astryxdesign/core/Code'
import { Text } from '@astryxdesign/core/Text'
import { CardHeader } from '@/components/shared/CardHeader'
import { EXTERNAL_CONNECTORS_ANCHOR } from '@/pages/settings/settings-paths'
import { useAdminExternalConnectors } from '@/features/admin/hooks'
import type { AdminExternalConnector, AdminExternalConnectorStatus } from '@/features/admin/api'

const KNOWN: ReadonlySet<string> = new Set<AdminExternalConnectorStatus>([
  'READY', 'UNREACHABLE', 'UNAUTHORIZED', 'INCOMPATIBLE', 'MANIFEST_INVALID',
])

/**
 * Settings, Banks and integrations, for an administrator: the connectors the operator declared
 * and, for each that is not ready, what happened and what to do. They are declared by
 * configuration alone, so the card shows and changes nothing; with none declared it is not there.
 */
export function ExternalConnectorsSection() {
  const { t } = useTranslation()
  const { data } = useAdminExternalConnectors()
  const { hash } = useLocation()
  const card = useRef<HTMLDivElement>(null)
  const shown = data !== undefined && data.length > 0

  // A link from a panel or from the instance alert names this card, which sits under the bank
  // connector's and is drawn only once its list has come: it is brought into view then.
  useEffect(() => {
    if (shown && hash === `#${EXTERNAL_CONNECTORS_ANCHOR}`) card.current?.scrollIntoView({ block: 'start' })
  }, [hash, shown])

  if (!shown) return null

  return (
    <div ref={card} id={EXTERNAL_CONNECTORS_ANCHOR}>
    <Card padding={5}>
      <CardHeader title={t('admin.externalConnectors.title')} help={t('admin.externalConnectors.help')} />
      <ul className="flex flex-col">
        {data.map((connector) => (
          <li
            key={connector.id}
            className="flex flex-col gap-1 border-b border-[var(--color-border)] py-3 first:pt-0 last:border-b-0 last:pb-0"
          >
            <ConnectorLine connector={connector} />
          </li>
        ))}
      </ul>
    </Card>
    </div>
  )
}

function ConnectorLine({ connector }: { connector: AdminExternalConnector }) {
  const { t } = useTranslation()
  // A state this version does not know yet is said as such, never guessed.
  const status = KNOWN.has(connector.status) ? connector.status : 'UNKNOWN'
  const ready = status === 'READY'
  const fields = Object.entries(connector.errors ?? {})
  return (
    <>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        {/* Nothing of a manifest is shown before it is accepted: a connector that is not ready has its id alone. */}
        <Text weight="semibold">{(ready && connector.name) || connector.id}</Text>
        <Badge variant={ready ? 'neutral' : 'error'} label={t(`admin.externalConnectors.status.${status}`)} />
      </div>
      {ready ? (
        <Text type="supporting" color="secondary">
          <Code>{connector.id}</Code>
          {connector.version && <>{' '}{t('admin.externalConnectors.version', { version: connector.version })}</>}
        </Text>
      ) : (
        <Text type="supporting" color="secondary">
          {status === 'INCOMPATIBLE' && connector.contractVersion === undefined
            ? t('admin.externalConnectors.fix.INCOMPATIBLE_UNSAID')
            : t(`admin.externalConnectors.fix.${status}`, { version: connector.contractVersion })}
        </Text>
      )}
      {fields.length > 0 && (
        <ul className="flex flex-col gap-0.5">
          {fields.map(([field, problem]) => (
            <li key={field}>
              {/* A path into a manifest can be long: it breaks rather than widen the card. */}
              <Text type="supporting" color="secondary" wordBreak="break-all"><Code>{field}</Code> {problem}</Text>
            </li>
          ))}
        </ul>
      )}
    </>
  )
}
