import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useLocation } from 'react-router'
import { Badge } from '@astryxdesign/core/Badge'
import { Button } from '@astryxdesign/core/Button'
import { Card } from '@astryxdesign/core/Card'
import { Code } from '@astryxdesign/core/Code'
import { Text } from '@astryxdesign/core/Text'
import { CardHeader } from '@/components/shared/CardHeader'
import { ConfirmDialog } from '@/components/shared/ConfirmDialog'
import { formatApiError } from '@/lib/errors'
import { EXTERNAL_CONNECTORS_ANCHOR } from '@/pages/settings/settings-paths'
import { useAdminExternalConnectors, useForgetExternalConnector } from '@/features/admin/hooks'
import type { AdminExternalConnector, AdminExternalConnectorStatus } from '@/features/admin/api'

const KNOWN: ReadonlySet<string> = new Set<AdminExternalConnectorStatus>([
  'READY', 'UNREACHABLE', 'UNAUTHORIZED', 'INCOMPATIBLE', 'MANIFEST_INVALID', 'REMOVED',
])

/**
 * Settings, Banks and integrations, for an administrator: the connectors the operator declared
 * and, for each that is not ready, what happened and what to do. They are declared by
 * configuration alone, so the card declares and removes none; with nothing to list it is not
 * there. Its one action is on a connector that is no longer declared: forgetting the connections
 * its members had opened, which are kept until then.
 */
export function ExternalConnectorsSection() {
  const { t } = useTranslation()
  const { data } = useAdminExternalConnectors()
  const { hash } = useLocation()
  const card = useRef<HTMLDivElement>(null)
  const shown = data !== undefined && data.length > 0
  const forget = useForgetExternalConnector()
  const [forgetting, setForgetting] = useState<AdminExternalConnector | null>(null)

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
            <ConnectorLine connector={connector} onForget={() => setForgetting(connector)} />
          </li>
        ))}
      </ul>
    </Card>
    <ConfirmDialog
      open={forgetting !== null}
      onOpenChange={(open) => {
        if (!open && !forget.isPending) {
          setForgetting(null)
          forget.reset()
        }
      }}
      title={t('admin.externalConnectors.forgetTitle', { name: forgetting ? shownName(forgetting) : '' })}
      description={t('admin.externalConnectors.forgetConfirm')}
      confirmLabel={t('admin.externalConnectors.forget')}
      onConfirm={() => {
        if (forgetting) forget.mutate(forgetting.id, { onSuccess: () => setForgetting(null) })
      }}
      loading={forget.isPending}
      error={forget.isError ? formatApiError(forget.error, t) : undefined}
      variant="destructive"
    />
    </div>
  )
}

/**
 * Nothing of a manifest is shown before it is accepted. A connector that is ready has its name;
 * one that is not, or is no longer declared, has the name its members' connections were opened
 * with, which was accepted then. Without a connection there is no such name: its id alone.
 */
function shownName(connector: AdminExternalConnector): string {
  const named = connector.status === 'READY' || (connector.connections ?? 0) > 0
  return (named && connector.name) || connector.id
}

function ConnectorLine({ connector, onForget }: { connector: AdminExternalConnector; onForget: () => void }) {
  const { t } = useTranslation()
  // A state this version does not know yet is said as such, never guessed.
  const status = KNOWN.has(connector.status) ? connector.status : 'UNKNOWN'
  const ready = status === 'READY'
  const removed = status === 'REMOVED'
  const connections = connector.connections ?? 0
  const fields = Object.entries(connector.errors ?? {})
  return (
    <>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <Text weight="semibold">{shownName(connector)}</Text>
        <Badge
          variant={ready ? 'neutral' : removed ? 'warning' : 'error'}
          label={t(`admin.externalConnectors.status.${status}`)}
        />
      </div>
      {ready ? (
        <Text type="supporting" color="secondary">
          <Code>{connector.id}</Code>
          {connector.version && <>{' '}{t('admin.externalConnectors.version', { version: connector.version })}</>}
        </Text>
      ) : removed ? (
        <Text type="supporting" color="secondary">
          {shownName(connector) !== connector.id && <><Code>{connector.id}</Code>{' '}</>}
          {t('admin.externalConnectors.fix.REMOVED')}
        </Text>
      ) : (
        <Text type="supporting" color="secondary">
          {shownName(connector) !== connector.id && <><Code>{connector.id}</Code>{' '}</>}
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
      {/* Members connected to a connector that does not work are who its outage reaches. */}
      {connections > 0 && (
        <Text type="supporting" color="secondary">
          {t('admin.externalConnectors.connections', { count: connections })}
        </Text>
      )}
      {removed && (
        <div>
          <Button type="button" variant="secondary" size="sm" label={t('admin.externalConnectors.forget')} onClick={onForget} />
        </div>
      )}
    </>
  )
}
