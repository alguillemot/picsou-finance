import { useCallback, useEffect, useRef, useState } from 'react'
import { useQueries, useQuery, useQueryClient } from '@tanstack/react-query'
import { useInvalidatingMutation } from '@/hooks/use-invalidating-mutation'
import { managedMemberId } from '@/lib/managed-member'
import { externalConnectorsApi } from './api'
import {
  completeWindowMs,
  lastSuccessAt,
  type ExternalAuthResult,
  type ExternalConnector,
  type ExternalSession,
} from './external-connectors'
import { useRefreshOnSyncCompletion } from './hooks'
import { syncKeys } from './keys'
import { PORTFOLIO_VIEWS } from './providers'

const NONE: ExternalConnector[] = []

const statusQuery = (id: string) => ({
  queryKey: syncKeys.externalStatus(id),
  queryFn: () => externalConnectorsApi.getStatus(id),
  staleTime: 0,
  refetchInterval: (current: { state: { data?: ExternalSession } }) => {
    const state = current.state.data?.syncStatus
    return state === 'QUEUED' || state === 'RUNNING' ? 1_500 : 30_000
  },
})

/**
 * The declared connectors with the member's connection to each. An instance that declares none,
 * a backend from before them and a list that cannot be read all give an empty list: the built-in
 * connectors are listed the same, and nothing of the catalog waits on this answer.
 */
export function useExternalConnectors(enabled = true) {
  const query = useQuery({
    queryKey: syncKeys.externalConnectors(),
    queryFn: externalConnectorsApi.list,
    enabled,
    staleTime: 60_000,
  })
  return { connectors: query.data ?? NONE, isLoading: query.isLoading }
}

/**
 * The member's connection to one connector, polled as the built-in sidecars are: every 1.5 s
 * while a sync is queued or running, every 30 s otherwise. Until the first answer it is what the
 * list said. The status reads what is stored, so it answers for an unavailable connector too.
 */
export function useExternalSession(connector: ExternalConnector) {
  const query = useQuery(statusQuery(connector.id))
  const session = query.data ?? connector.session

  useRefreshOnSyncCompletion(
    `external:${connector.id}`,
    query.data !== undefined,
    session.syncStatus,
    lastSuccessAt(session),
    PORTFOLIO_VIEWS,
  )

  // The status learnt of a connection the list does not know (opened from another tab, or
  // approved on the phone after this page stopped listening), or of its end: the list is what
  // "Sync all" and the catalog read, so it is read again.
  const queryClient = useQueryClient()
  const listed = `${connector.session.connected}:${connector.session.isActive}`
  const read = query.data ? `${query.data.connected}:${query.data.isActive}` : listed
  useEffect(() => {
    if (read !== listed) void queryClient.invalidateQueries({ queryKey: syncKeys.externalConnectors() })
  }, [listed, queryClient, read])

  return { session, unread: query.isError && query.data === undefined, refetch: query.refetch }
}

interface Handlers<T> {
  onSuccess: (data: T) => void
  onError: (error: unknown) => void
}

/**
 * Signing in to a connector. Not a TanStack mutation: its cache keeps the variables of a call,
 * and these are a password and a one-time code. They live in the call alone. A request still
 * open when the panel goes (a profile switch remounts the page) or when the member cancels is
 * aborted, and its answer, if one comes, reaches nobody.
 */
export function useExternalLogin(connector: ExternalConnector) {
  const { id } = connector
  const queryClient = useQueryClient()
  const [pending, setPending] = useState<'initiate' | 'complete' | null>(null)
  const open = useRef<AbortController | null>(null)
  const sentAt = useRef(0)

  const cancel = useCallback(() => {
    const controller = open.current
    open.current = null
    controller?.abort()
    setPending(null)
  }, [])
  useEffect(() => () => {
    open.current?.abort()
    open.current = null
  }, [])

  /** When the request under way, or the last one, left. */
  const whenSent = useCallback(() => sentAt.current, [])

  function run<T>(kind: 'initiate' | 'complete', call: (signal: AbortSignal) => Promise<T>, handlers: Handlers<T>) {
    open.current?.abort()
    const controller = new AbortController()
    open.current = controller
    const sentFor = managedMemberId()
    sentAt.current = Date.now()
    setPending(kind)
    const settle = (deliver: () => void) => {
      // Cancelled or replaced: nobody is waiting for it.
      if (open.current !== controller) return
      open.current = null
      setPending(null)
      // Sent for the profile shown before: its answer is not the business of the one shown now.
      if (managedMemberId() === sentFor) deliver()
    }
    call(controller.signal).then(
      (data) => settle(() => handlers.onSuccess(data)),
      (error: unknown) => settle(() => handlers.onError(error)),
    )
  }

  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: syncKeys.externalStatus(id) })
    void queryClient.invalidateQueries({ queryKey: syncKeys.externalConnectors() })
  }

  return {
    pending,
    cancel,
    sentAt: whenSent,
    initiate: (fields: Record<string, string>, handlers: Handlers<ExternalAuthResult>) =>
      run('initiate', (signal) => externalConnectorsApi.initiateAuth(id, fields, signal), {
        ...handlers,
        onSuccess: (result) => {
          // No second factor: the connection is stored and its first sync queued at once. The
          // status says so from that moment, and the panel does not wait for its next read.
          if (!result.mfaRequired) {
            queryClient.setQueryData<ExternalSession>(syncKeys.externalStatus(id), (known) => ({
              ...known, connected: true, isActive: true, syncStatus: 'QUEUED', lastSyncError: undefined,
            }))
            refresh()
          }
          handlers.onSuccess(result)
        },
      }),
    complete: (processId: string, code: string | undefined, handlers: Handlers<ExternalSession>) =>
      // A little past the connector's own limit, so its answer is read rather than cut short.
      run('complete', (signal) => externalConnectorsApi.completeAuth(
        id, { processId, code }, { signal, timeout: completeWindowMs(connector) + 10_000 },
      ), {
        ...handlers,
        onSuccess: (session) => {
          queryClient.setQueryData(syncKeys.externalStatus(id), session)
          refresh()
          handlers.onSuccess(session)
        },
      }),
  }
}

export function useExternalSync(id: string) {
  return useInvalidatingMutation({
    mutationFn: () => externalConnectorsApi.sync(id),
    writesTo: syncKeys.externalStatus(id),
    invalidates: [syncKeys.externalStatus(id)],
  })
}

/** Forgets the connection. The accounts stay, as those of any removed connection. */
export function useExternalDisconnect(id: string) {
  return useInvalidatingMutation({
    mutationFn: () => externalConnectorsApi.clearSession(id),
    invalidates: [syncKeys.externalStatus(id), syncKeys.externalConnectors(), ...PORTFOLIO_VIEWS],
  })
}

/** One row of "Sync all": a connector the member is connected to, and what a sync of it takes. */
export interface ExternalSyncRow {
  connector: ExternalConnector
  session: ExternalSession
  /**
   * Queues a sync, with the callbacks of this call alone: the rows of a batch each have their
   * own, which one shared mutation would not run.
   */
  sync: (variables: undefined, callbacks: { onSuccess: () => void; onError: (error: unknown) => void; onSettled: () => void }) => void
}

/**
 * The connections "Sync all" lists beside the built-in ones: every declared connector the member
 * is connected to, with its status polled as on its own page. A sync that completes refreshes
 * the views its accounts feed.
 */
export function useExternalSyncRows(): ExternalSyncRow[] {
  const queryClient = useQueryClient()
  const { connectors } = useExternalConnectors()
  const connected = connectors.filter((connector) => connector.session.connected)
  const statuses = useQueries({ queries: connected.map((connector) => statusQuery(connector.id)) })
  const rows = connected.map((connector, index) => ({
    connector,
    session: statuses[index]?.data ?? connector.session,
    sync: ((_variables, callbacks) => {
      const sentFor = managedMemberId()
      const key = syncKeys.externalStatus(connector.id)
      externalConnectorsApi.sync(connector.id).then(
        (session) => {
          if (managedMemberId() === sentFor) queryClient.setQueryData(key, session)
          void queryClient.invalidateQueries({ queryKey: key })
          callbacks.onSuccess()
        },
        (error: unknown) => {
          // A refusal says something the row does not know yet (a session that ended, a
          // connector that went away): what it shows is read again.
          void queryClient.invalidateQueries({ queryKey: key })
          void queryClient.invalidateQueries({ queryKey: syncKeys.externalConnectors() })
          callbacks.onError(error)
        },
      ).finally(callbacks.onSettled)
    }) satisfies ExternalSyncRow['sync'],
  }))

  // What each row's last successful sync was when its status was last read: a newer one
  // refreshes the views. Only the status counts: the list may be older than the last sync.
  const seen = useRef(new Map<string, string | undefined>())
  const completed = connected.flatMap((connector, index) => {
    const status = statuses[index]?.data
    return status ? [`${connector.id}=${status.syncStatus === 'SUCCESS' ? lastSuccessAt(status) ?? '' : ''}`] : []
  }).join('|')
  useEffect(() => {
    let refresh = false
    for (const entry of completed === '' ? [] : completed.split('|')) {
      const [id, at] = [entry.slice(0, entry.indexOf('=')), entry.slice(entry.indexOf('=') + 1)]
      // The first sight of a row is its baseline: a sync that ended before is not news.
      if (seen.current.has(id) && at !== '' && seen.current.get(id) !== at) refresh = true
      if (at !== '' || !seen.current.has(id)) seen.current.set(id, at === '' ? undefined : at)
    }
    if (refresh) for (const queryKey of PORTFOLIO_VIEWS) void queryClient.invalidateQueries({ queryKey })
  }, [completed, queryClient])

  return rows
}
