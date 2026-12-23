import { useTranslation } from 'react-i18next'
import { Badge } from '@astryxdesign/core/Badge'
import { Card } from '@astryxdesign/core/Card'
import { Code } from '@astryxdesign/core/Code'
import { Text } from '@astryxdesign/core/Text'
import { CardHeader } from '@/components/shared/CardHeader'
import { EXTERNAL_CONNECTORS_ANCHOR } from '@/features/admin/external-connectors'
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
  if (!data || data.length === 0) return null

  return (
    <Card padding={5} id={EXTERNAL_CONNECTORS_ANCHOR}>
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
        <Text weight="semibold">{connector.name ?? connector.id}</Text>
        <Badge variant={ready ? 'neutral' : 'error'} label={t(`admin.externalConnectors.status.${status}`)} />
      </div>
      {ready ? (
        <Text type="supporting" color="secondary">
          <Code>{connector.id}</Code>
          {connector.version && <>{' '}{t('admin.externalConnectors.version', { version: connector.version })}</>}
        </Text>
      ) : (
        <Text type="supporting" color="secondary">
          {t(`admin.externalConnectors.fix.${status}`, { version: connector.contractVersion ?? '?' })}
        </Text>
      )}
      {fields.length > 0 && (
        <ul className="flex flex-col gap-0.5">
          {fields.map(([field, problem]) => (
            <li key={field}>
              <Text type="supporting" color="secondary"><Code>{field}</Code> {problem}</Text>
            </li>
          ))}
        </ul>
      )}
    </>
  )
}
