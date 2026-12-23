import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@astryxdesign/core/Button'
import { Text } from '@astryxdesign/core/Text'
import { DeviceMobile, ShieldCheck } from '@phosphor-icons/react'
import { ConfirmDialog } from '@/components/shared/ConfirmDialog'
import {
  codeBounds, completeWindowMs, connectorName, externalErrorCode, externalErrorKey, isAdministratorFault,
  localized, loginPayload, LOST_APPROVAL_POLL_MS, needsReconnect, refusedFields, retryAfterMinutes,
  secondFactorOf, syncsOnDemandOnly, type ExternalAuthResult, type ExternalConnector, type ExternalSecondFactor,
} from '@/features/sync/external-connectors'
import {
  useExternalDisconnect, useExternalLogin, useExternalSession, useExternalSync,
} from '@/features/sync/external-hooks'
import { isLostRequest } from '@/features/sync/sidecar-errors'
import { useConnectorError } from '@/features/sync/use-connector-error'
import { formatDateTime, formatSince } from '@/lib/utils'
import { useAuthStore } from '@/stores/auth-store'
import {
  ConnectorField, ConnectorNote, ConnectorSessionActions, ConnectorStatus, ConnectorSubmit, ConnectorWaiting,
} from './ConnectorControls'
import { ConnectorErrorCard } from './ConnectorDiagnostic'
import { ExternalLoginForm } from './ExternalLoginForm'

interface PendingFactor {
  factor: ExternalSecondFactor
  processId: string
}

interface ExternalConnectorPanelProps {
  connector: ExternalConnector
  /** Called once the first sync after a sign-in has succeeded. */
  onConnected?: () => void
}

/** A request the browser gave up on after its own limit, not one the network dropped. */
const timedOut = (error: unknown) => (error as { code?: string } | null)?.code === 'ECONNABORTED'

/**
 * Sign-in, second factor, sync and disconnect for a connector that lives outside the repository,
 * drawn from its manifest alone: no code, type or locale key belongs to one connector. Its texts
 * are plain text in the member's language, else English; the app's own sentences name it.
 *
 * Nothing typed here outlives its request: a password is emptied by every answer, a code too,
 * and neither goes through a cache. Nothing signs in by itself either: a connection that expired
 * waits for the member, since a login is never stored.
 */
export function ExternalConnectorPanel({ connector, onConnected }: ExternalConnectorPanelProps) {
  const { t, i18n } = useTranslation()
  const language = i18n.resolvedLanguage ?? i18n.language ?? 'en'
  const isAdmin = useAuthStore((s) => s.user?.role === 'ADMIN')
  const name = connectorName(connector)
  const fields = connector.login?.fields ?? []

  const { session, unread, refetch } = useExternalSession(connector)
  const login = useExternalLogin(connector)
  const sync = useExternalSync(connector.id)
  const disconnect = useExternalDisconnect(connector.id)
  const { error, errorCode, setError } = useConnectorError()

  const [values, setValues] = useState<Record<string, string>>({})
  const [refused, setRefused] = useState<string[]>([])
  const [pending, setPending] = useState<PendingFactor | null>(null)
  const [code, setCode] = useState('')
  const [lost, setLost] = useState(false)
  const [abandoned, setAbandoned] = useState(false)
  const [confirmingRemoval, setConfirmingRemoval] = useState(false)
  const notifyOnSuccess = useRef(false)
  const approvalSentAt = useRef(0)

  const unavailable = connector.status === 'UNAVAILABLE'
  const connected = session.isActive
  const stored = session.connected
  const expired = needsReconnect(session)
  const syncing = session.syncStatus === 'QUEUED' || session.syncStatus === 'RUNNING'

  /** The app's sentence for a code, with the connector's name, and who can fix a deployment fault. */
  const say = (failure: string | null | undefined) => {
    const sentence = t(externalErrorKey(failure), { name })
    if (!isAdministratorFault(failure)) return sentence
    return `${sentence} ${t(isAdmin ? 'sync.external.adminCheck' : 'sync.external.askAdmin')}`
  }
  const fail = (failure: string) => setError(say(failure), failure)
  /** A refused request: its code, and for a rate limit how long the API says to wait. */
  const refuse = (failure: unknown) => {
    const failureCode = externalErrorCode(failure)
    const minutes = failureCode === 'RATE_LIMITED' ? retryAfterMinutes(failure) : undefined
    if (minutes === undefined) fail(failureCode)
    else setError(t('sync.external.errors.rateLimitedRetryAfter', { name, minutes }), failureCode)
  }

  const dropSecrets = () =>
    setValues((current) => {
      const kept = { ...current }
      for (const field of fields) if (field.type === 'password') delete kept[field.id]
      return kept
    })

  const leaveSecondFactor = () => {
    setPending(null)
    setCode('')
    setLost(false)
  }

  const signedIn = (syncStatus: string | undefined) => {
    leaveSecondFactor()
    setValues({})
    if (syncStatus === 'SUCCESS') onConnected?.()
    else notifyOnSuccess.current = true
  }

  const sendSecondFactor = (processId: string, typed?: string) => {
    setError(null)
    login.complete(processId, typed, {
      onSuccess: (result) => signedIn(result.syncStatus),
      onError: (failure) => {
        setCode('')
        // Nothing to type and no answer: the phone slept, or a proxy closed a call that long.
        // The approval may still go through, and the status will say so.
        if (typed === undefined && isLostRequest(failure) && !timedOut(failure)) return setLost(true)
        if (typed === undefined && timedOut(failure)) fail('APP_VALIDATION_TIMEOUT')
        else refuse(failure)
        // A wrong code leaves the attempt open: the same one can be tried again.
        if (externalErrorCode(failure) !== 'INVALID_OTP') leaveSecondFactor()
      },
    })
  }

  const afterSignIn = (result: ExternalAuthResult) => {
    dropSecrets()
    if (!result.mfaRequired) return signedIn(undefined)
    const factor = secondFactorOf(connector, result.mfaType)
    if (!factor || !result.processId) return fail('MFA_TYPE_UNSUPPORTED')
    setPending({ factor, processId: result.processId })
    if (factor.type === 'app') sendSecondFactor(result.processId)
  }

  const signIn = () => {
    setError(null)
    setRefused([])
    setAbandoned(false)
    login.initiate(loginPayload(fields, values), {
      onSuccess: afterSignIn,
      onError: (failure) => {
        dropSecrets()
        const named = refusedFields(failure).filter((id) => fields.some((field) => field.id === id))
        if (named.length > 0) setRefused(named)
        else refuse(failure)
      },
    })
  }

  const abandon = () => {
    login.cancel()
    // An approval already asked for cannot be taken back from here.
    setAbandoned(pending?.factor.type === 'app')
    setError(null)
    leaveSecondFactor()
  }

  // When the approval was asked for: the step appears as its request leaves.
  useEffect(() => {
    if (pending?.factor.type === 'app') approvalSentAt.current = Date.now()
  }, [pending])

  // The sign-in is finished on the server whether or not this page still listens: the status is
  // read until it says so, or until the connector's own limit since the request left.
  useEffect(() => {
    if (!lost) return
    const timer = setInterval(() => {
      if (Date.now() - approvalSentAt.current >= completeWindowMs(connector)) {
        setLost(false)
        setPending(null)
        setError(t(externalErrorKey('APP_VALIDATION_TIMEOUT'), { name }), 'APP_VALIDATION_TIMEOUT')
        return
      }
      void refetch().then(({ data }) => {
        if (!data?.connected || !data.isActive) return
        setLost(false)
        setPending(null)
        setValues({})
        if (data.syncStatus === 'SUCCESS') onConnected?.()
        else notifyOnSuccess.current = true
      })
    }, LOST_APPROVAL_POLL_MS)
    return () => clearInterval(timer)
  }, [connector, lost, name, onConnected, refetch, setError, t])

  useEffect(() => {
    if (session.syncStatus !== 'SUCCESS' || !notifyOnSuccess.current) return
    notifyOnSuccess.current = false
    onConnected?.()
  }, [onConnected, session.syncStatus])

  const syncFailure = session.syncStatus === 'FAILED' && !expired ? session.lastSyncError ?? 'UNKNOWN' : null
  const shownError = error ?? (syncFailure ? say(syncFailure) : unread ? t('sync.failure.statusUnavailable') : null)
  const shownCode = error ? errorCode : syncFailure
  const description = localized(connector.description, language)
  const notice = localized(connector.login?.notice, language)
  const removal = t(connected && !unavailable ? 'sync.external.clearSession' : 'sync.external.remove')
  const attention = unavailable
    ? { label: t('sync.external.unavailableLabel'), severity: 'warning' as const }
    : expired ? { label: t('sync.external.needsReconnect'), severity: 'warning' as const } : undefined

  return (
    <div className="flex flex-col gap-6">
      <ConnectorStatus
        connected={connected}
        activeLabel={t('sync.external.active')}
        attention={attention}
        scope={description || undefined}
      >
        {unavailable && (
          <Text type="supporting" color="secondary">
            {t('sync.external.unavailable')} {t(isAdmin ? 'sync.external.adminCheck' : 'sync.external.askAdmin')}
          </Text>
        )}
        {connected && syncing && (
          <ConnectorNote>{t(session.syncStatus === 'QUEUED' ? 'sync.external.queued' : 'sync.external.syncing')}</ConnectorNote>
        )}
        {connected && !syncing && session.lastSuccessfulSyncAt && (
          <ConnectorNote>
            {t('sync.all.lastSuccess')}{' '}
            <time dateTime={session.lastSuccessfulSyncAt} title={formatDateTime(session.lastSuccessfulSyncAt)}>
              {formatSince(session.lastSuccessfulSyncAt, t)}
            </time>
          </ConnectorNote>
        )}
        {connected && !unavailable && syncsOnDemandOnly(connector) && (
          <ConnectorNote>{t('sync.external.onDemandOnly')}</ConnectorNote>
        )}
        {abandoned && <ConnectorNote>{t('sync.external.abandoned')}</ConnectorNote>}
      </ConnectorStatus>

      {shownError && !unavailable && (
        <ConnectorErrorCard
          message={shownError}
          code={shownCode}
          onRetry={!error && !syncFailure ? () => void refetch() : undefined}
        />
      )}

      {connected && !unavailable && (
        <ConnectorSessionActions
          translationPrefix="sync.external"
          syncing={sync.isPending || syncing}
          disconnecting={disconnect.isPending}
          onSync={() => {
            setError(null)
            sync.mutate(undefined, { onError: refuse })
          }}
          onDisconnect={() => setConfirmingRemoval(true)}
        />
      )}

      {!connected && !unavailable && !pending && (
        <>
          {notice && <Text type="supporting" color="secondary">{notice}</Text>}
          <ExternalLoginForm
            fields={fields}
            values={values}
            onChange={(id, value) => setValues((current) => ({ ...current, [id]: value }))}
            refused={refused}
            busy={login.pending === 'initiate'}
            submitLabel={t(expired ? 'sync.external.reconnect' : 'sync.external.connect')}
            busyLabel={t('sync.external.connecting')}
            onSubmit={signIn}
          />
        </>
      )}

      {!connected && !unavailable && pending?.factor.type === 'code' && (
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault()
            sendSecondFactor(pending.processId, code)
          }}
        >
          <ConnectorField
            id={`external-code-${pending.processId}`}
            kind={pending.factor.numeric ? 'otp' : 'text'}
            icon={ShieldCheck}
            label={localized(pending.factor.label, language) || pending.factor.id}
            hint={localized(pending.factor.hint, language) || undefined}
            minLength={codeBounds(pending.factor)[0]}
            maxLength={codeBounds(pending.factor)[1]}
            autoComplete="one-time-code"
            autoFocus
            value={code}
            onChange={setCode}
            disabled={login.pending === 'complete'}
          />
          <div className="flex flex-wrap gap-2">
            <ConnectorSubmit
              busy={login.pending === 'complete'}
              label={t('sync.external.validate')}
              busyLabel={t('sync.external.validating')}
            />
            <Button type="button" label={t('common.cancel')} variant="secondary" onClick={abandon} />
          </div>
        </form>
      )}

      {!connected && !unavailable && pending?.factor.type === 'app' && (
        <ConnectorWaiting
          icon={DeviceMobile}
          title={localized(pending.factor.label, language) || pending.factor.id}
          hint={t('sync.external.appHint')}
          action={<Button type="button" label={t('common.cancel')} variant="secondary" size="sm" onClick={abandon} />}
        >
          {localized(pending.factor.hint, language) && (
            <Text type="supporting" color="secondary">{localized(pending.factor.hint, language)}</Text>
          )}
        </ConnectorWaiting>
      )}

      {stored && (unavailable || (!connected && !pending)) && (
        // A connection that no longer works, or whose connector is gone, can still be removed.
        <ConnectorSessionActions
          translationPrefix="sync.external"
          syncing={false}
          disconnecting={disconnect.isPending}
          onDisconnect={() => setConfirmingRemoval(true)}
          disconnectLabel={t('sync.external.remove')}
        />
      )}

      <ConfirmDialog
        open={confirmingRemoval}
        onOpenChange={(open) => {
          if (!open && !disconnect.isPending) setConfirmingRemoval(false)
        }}
        title={removal}
        description={t('sync.external.removeConfirm')}
        confirmLabel={removal}
        variant="destructive"
        loading={disconnect.isPending}
        onConfirm={() => {
          setError(null)
          disconnect.mutate(undefined, {
            onSuccess: () => {
              notifyOnSuccess.current = false
              setAbandoned(false)
            },
            onError: refuse,
            onSettled: () => setConfirmingRemoval(false),
          })
        }}
      />
    </div>
  )
}
