import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Button } from '@astryxdesign/core/Button'
import { Link } from '@astryxdesign/core/Link'
import { Text } from '@astryxdesign/core/Text'
import { DeviceMobile, ShieldCheck } from '@phosphor-icons/react'
import { ConfirmDialog } from '@/components/shared/ConfirmDialog'
import {
  codeBounds, completeWindowMs, connectorName, externalErrorCode, externalErrorKey, isAdministratorFault,
  lastSuccessAt, localized, loginPayload, LOST_APPROVAL_POLL_MS, needsReconnect, refusalSentence, refusedFields,
  secondFactorOf, syncsOnDemandOnly, type ExternalAuthResult, type ExternalConnector, type ExternalSecondFactor,
} from '@/features/sync/external-connectors'
import {
  useExternalDisconnect, useExternalLogin, useExternalSession, useExternalSync,
} from '@/features/sync/external-hooks'
import { isLostRequest } from '@/features/sync/sidecar-errors'
import { useConnectorError } from '@/features/sync/use-connector-error'
import { EXTERNAL_CONNECTORS_SETTINGS_PATH } from '@/pages/settings/settings-paths'
import { selectIsAdvancedMode, useAppStore } from '@/stores/app-store'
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

/** The refusals of a code after which the backend keeps the attempt (`ends_attempt`). */
const KEEPS_ATTEMPT = ['INVALID_OTP', 'RATE_LIMITED', 'UPSTREAM_UNAVAILABLE', 'INTERNAL_ERROR', 'UNKNOWN']

/**
 * Sign-in, second factor, sync and disconnect for a connector that lives outside the repository,
 * drawn from its manifest alone: no code, type or locale key belongs to one connector. Its texts
 * are plain text in the member's language, else English; the app's own sentences name it.
 *
 * Nothing typed here outlives its request: a password is emptied by every answer, a code too,
 * and neither goes through a cache. Nothing signs in by itself either: a connection that expired
 * waits for the member, since a login is never stored.
 */
export function ExternalConnectorPanel(props: ExternalConnectorPanelProps) {
  // One panel per connector: what was typed for one, or a sign-in under way with it, must never
  // be there when the page shows another.
  return <Panel key={props.connector.id} {...props} />
}

function Panel({ connector, onConnected }: ExternalConnectorPanelProps) {
  const { t, i18n } = useTranslation()
  const language = i18n.resolvedLanguage ?? i18n.language ?? 'en'
  const isAdmin = useAuthStore((s) => s.user?.role === 'ADMIN')
  // Administration's sections wait for advanced mode, which the desktop app keeps off until asked.
  const opensAdministration = useAppStore(selectIsAdvancedMode)
  const name = connectorName(connector)
  const fields = connector.login?.fields ?? []

  const { session, unread, refetch } = useExternalSession(connector)
  const login = useExternalLogin(connector)
  const { cancel: cancelLogin, sentAt } = login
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
  // A sign-in of this panel, from its form to the first sync it brings: `before` is the last sync
  // known when it started, so that only a newer one is reported.
  const signIn = useRef<{ before: string | null; done: boolean } | null>(null)
  const whenConnected = useRef(onConnected)
  useEffect(() => {
    whenConnected.current = onConnected
  }, [onConnected])

  const unavailable = connector.status === 'UNAVAILABLE'
  const connected = session.isActive
  const stored = session.connected
  const expired = needsReconnect(session)
  const syncing = session.syncStatus === 'QUEUED' || session.syncStatus === 'RUNNING'

  // The connection opened, here or elsewhere: nothing typed or under way stays behind it, to
  // come back when it is removed.
  const [wasConnected, setWasConnected] = useState(connected)
  if (connected !== wasConnected) {
    setWasConnected(connected)
    if (connected) {
      setPending(null)
      setCode('')
      setLost(false)
      setValues({})
      setRefused([])
      setAbandoned(false)
      setError(null)
    }
  }

  /** The app's sentence for a code, with the connector's name, and who can fix a deployment fault. */
  const say = (failure: string | null | undefined) => {
    const sentence = t(externalErrorKey(failure), { name })
    // A member is told whom to ask; an administrator gets the link to the card that says what is wrong.
    if (!isAdministratorFault(failure) || isAdmin) return sentence
    return `${sentence} ${t('sync.external.askAdmin')}`
  }
  const fail = (failure: string) => setError(say(failure), failure)
  const refuse = (failure: unknown) =>
    setError(refusalSentence(t, failure, name, isAdmin), externalErrorCode(failure))

  const dropSecrets = () =>
    setValues((current) => {
      const kept = { ...current }
      for (const field of fields) if (field.type === 'password') delete kept[field.id]
      return kept
    })

  // The step of a second factor takes the focus with it when it goes (its field, or Cancel). The
  // form is where the member goes on from, so its first control gets the focus instead of the
  // page losing it. A connection that opened shows no form: nothing to move to.
  const formArea = useRef<HTMLDivElement>(null)
  const hadFactor = useRef(false)
  useEffect(() => {
    const left = hadFactor.current && pending === null
    hadFactor.current = pending !== null
    if (left && !connected) formArea.current?.querySelector<HTMLElement>('input, button')?.focus()
  }, [connected, pending])

  const leaveSecondFactor = () => {
    setPending(null)
    setCode('')
    setLost(false)
  }

  /** The attempt is over without a connection: its form is back, with nothing to report later. */
  const giveUp = () => {
    signIn.current = null
    leaveSecondFactor()
  }

  const sendSecondFactor = (processId: string, typed?: string) => {
    setError(null)
    login.complete(processId, typed, {
      onSuccess: () => {
        leaveSecondFactor()
        setValues({})
      },
      onError: (failure) => {
        setCode('')
        // No answer: the phone slept, or a proxy closed a call that long. The sign-in ends on
        // the server all the same, and the status will say how.
        if (isLostRequest(failure) && !timedOut(failure)) return setLost(true)
        if (typed === undefined && timedOut(failure)) fail('APP_VALIDATION_TIMEOUT')
        else refuse(failure)
        // A wrong code, a wait to observe, an outage or an answer that says nothing of the attempt leave
        // it open: the same one can be tried again, without spending a new sign-in.
        const failureCode = externalErrorCode(failure)
        const open = typed !== undefined && KEEPS_ATTEMPT.includes(failureCode)
        if (!open) giveUp()
      },
    })
  }

  const afterSignIn = (result: ExternalAuthResult) => {
    dropSecrets()
    if (!result.mfaRequired) return setValues({})
    const factor = secondFactorOf(connector, result.mfaType)
    if (!factor || !result.processId) {
      signIn.current = null
      return fail('MFA_TYPE_UNSUPPORTED')
    }
    setPending({ factor, processId: result.processId })
    if (factor.type === 'app') sendSecondFactor(result.processId)
  }

  const send = () => {
    setError(null)
    setRefused([])
    setAbandoned(false)
    signIn.current = { before: lastSuccessAt(session) ?? null, done: false }
    login.initiate(loginPayload(fields, values), {
      onSuccess: afterSignIn,
      onError: (failure) => {
        signIn.current = null
        dropSecrets()
        const named = refusedFields(failure).filter((id) => fields.some((field) => field.id === id))
        if (named.length > 0) setRefused(named)
        else refuse(failure)
      },
    })
  }

  const abandon = () => {
    login.cancel()
    setError(null)
    // An approval already asked for cannot be taken back from here: approved all the same, it
    // connects, and that connection is still this sign-in's to report.
    if (pending?.factor.type === 'app') {
      setAbandoned(true)
      leaveSecondFactor()
    } else giveUp()
  }

  // The sign-in is finished on the server whether or not this page still listens: the status is
  // read until it says so, or until the connector's own limit since the request left.
  useEffect(() => {
    if (!lost) return
    let over = false
    const timer = setInterval(() => {
      // Counted from when the second factor left, not from its loss.
      const late = Date.now() - sentAt() >= completeWindowMs(connector)
      // A read still on its way is kept: on a slow line, cancelling it at each turn reads nothing.
      void refetch({ cancelRefetch: false }).then(({ data }) => {
        // Connected: the panel follows the status. Too late, after this last read: it is over.
        if (over || (data?.connected && data.isActive) || !late) return
        const approval = pending?.factor.type === 'app'
        signIn.current = null
        setLost(false)
        setPending(null)
        setError(
          t(externalErrorKey(approval ? 'APP_VALIDATION_TIMEOUT' : 'AUTH_ATTEMPT_EXPIRED'), { name }),
          approval ? 'APP_VALIDATION_TIMEOUT' : 'AUTH_ATTEMPT_EXPIRED',
        )
      })
    }, LOST_APPROVAL_POLL_MS)
    return () => {
      over = true
      clearInterval(timer)
    }
  }, [connector, lost, name, pending, refetch, sentAt, setError, t])

  // Connected while a sign-in of this panel was under way, whichever read said so first: a
  // request still open has nothing left to bring.
  useEffect(() => {
    if (!connected) return
    cancelLogin()
    if (signIn.current) signIn.current.done = true
  }, [cancelLogin, connected])

  const lastSuccess = lastSuccessAt(session)
  // Reported once, when the first sync that sign-in brought has succeeded: a sync that ended
  // before it (a reconnection) is not that one.
  useEffect(() => {
    const own = signIn.current
    if (!own?.done || session.syncStatus !== 'SUCCESS') return
    if ((lastSuccess ?? null) === own.before) return
    signIn.current = null
    whenConnected.current?.()
  }, [connected, session.syncStatus, lastSuccess])

  const syncFailure = session.syncStatus === 'FAILED' && !expired ? session.lastSyncError ?? 'UNKNOWN' : null
  const shownError = error ?? (syncFailure ? say(syncFailure) : unread ? t('sync.failure.statusUnavailable') : null)
  const shownCode = error ? errorCode : syncFailure
  const description = localized(connector.description, language)
  const notice = localized(connector.login?.notice, language)
  const removal = t(connected && !unavailable ? 'sync.external.clearSession' : 'sync.external.remove')
  const attention = unavailable
    // An outage is an error, as a built-in connector's failed sync is; a session that ended
    // waits for its member, as theirs do.
    ? { label: t('sync.external.unavailableLabel'), severity: 'error' as const }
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
            {t('sync.external.unavailable')}{!isAdmin && ` ${t('sync.external.askAdmin')}`}
          </Text>
        )}
        {isAdmin && (unavailable || isAdministratorFault(shownCode)) && (
          opensAdministration
            ? <Link href={EXTERNAL_CONNECTORS_SETTINGS_PATH} type="supporting">{t('sync.external.adminLink')}</Link>
            : <Text type="supporting" color="secondary">{t('sync.external.adminCheck')}</Text>
        )}
        {connected && syncing && (
          <ConnectorNote>{t(session.syncStatus === 'QUEUED' ? 'sync.external.queued' : 'sync.external.syncing')}</ConnectorNote>
        )}
        {connected && !syncing && lastSuccess && (
          <ConnectorNote>
            {t('sync.all.lastSuccess')}{' '}
            <time dateTime={lastSuccess} title={formatDateTime(lastSuccess)}>
              {formatSince(lastSuccess, t)}
            </time>
          </ConnectorNote>
        )}
        {/* The panel names no account: the page that lists them is where a sync shows. */}
        {connected && !unavailable && lastSuccess && (
          <Link href="/accounts" type="supporting">{t('sync.external.accountsLink')}</Link>
        )}
        {connected && !unavailable && syncsOnDemandOnly(connector) && (
          <ConnectorNote>{t('sync.external.onDemandOnly')}</ConnectorNote>
        )}
        {/* Approved on the phone after all: the connection shows, and this has nothing left to say. */}
        {abandoned && !connected && <ConnectorNote>{t('sync.external.abandoned')}</ConnectorNote>}
      </ConnectorStatus>

      {/* Of an unavailable connector, only what removing its connection answered is worth saying. */}
      {shownError && (!unavailable || error) && (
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
        <div ref={formArea} className="flex flex-col gap-6">
          {notice && <Text type="supporting" color="secondary">{notice}</Text>}
          <ExternalLoginForm
            fields={fields}
            values={values}
            onChange={(id, value) => setValues((current) => ({ ...current, [id]: value }))}
            refused={refused}
            busy={login.pending === 'initiate'}
            submitLabel={t(expired ? 'sync.external.reconnect' : 'sync.external.connect')}
            busyLabel={t('sync.external.connecting')}
            onSubmit={send}
          />
        </div>
      )}

      {!connected && !unavailable && pending?.factor.type === 'code' && lost && (
        <ConnectorWaiting
          title={t('sync.external.validating')}
          action={<Button type="button" label={t('common.cancel')} variant="secondary" size="sm" onClick={abandon} />}
        />
      )}

      {!connected && !unavailable && pending?.factor.type === 'code' && !lost && (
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
              signIn.current = null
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
