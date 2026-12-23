import { useEffect, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useInvalidatingMutation } from '@/hooks/use-invalidating-mutation'
import { managedMemberId } from '@/lib/managed-member'
import { externalConnectorsApi } from './api'
import {
  completeWindowMs,
  type ExternalAuthResult,
  type ExternalConnector,
  type ExternalSession,
} from './external-connectors'
import { useRefreshOnSyncCompletion } from './hooks'
import { syncKeys } from './keys'
import { PORTFOLIO_VIEWS } from './providers'

const NONE: ExternalConnector[] = []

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
  const query = useQuery({
    queryKey: syncKeys.externalStatus(connector.id),
    queryFn: () => externalConnectorsApi.getStatus(connector.id),
    staleTime: 0,
    refetchInterval: (current) => {
      const state = current.state.data?.syncStatus
      return state === 'QUEUED' || state === 'RUNNING' ? 1_500 : 30_000
    },
  })
  const session = query.data ?? connector.session

  useRefreshOnSyncCompletion(
    `external:${connector.id}`,
    query.data !== undefined,
    session.syncStatus,
    session.lastSyncCompletedAt,
    PORTFOLIO_VIEWS,
  )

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

  const cancel = () => {
    const controller = open.current
    open.current = null
    controller?.abort()
    setPending(null)
  }
  useEffect(() => () => {
    open.current?.abort()
    open.current = null
  }, [])

  function run<T>(kind: 'initiate' | 'complete', call: (signal: AbortSignal) => Promise<T>, handlers: Handlers<T>) {
    open.current?.abort()
    const controller = new AbortController()
    open.current = controller
    const sentFor = managedMemberId()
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
    initiate: (fields: Record<string, string>, handlers: Handlers<ExternalAuthResult>) =>
      run('initiate', (signal) => externalConnectorsApi.initiateAuth(id, fields, signal), {
        ...handlers,
        onSuccess: (result) => {
          // No second factor: the connection is stored and its first sync queued.
          if (!result.mfaRequired) refresh()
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
