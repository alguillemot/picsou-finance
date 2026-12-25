import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { ExternalConnector, ExternalSession } from '@/features/sync/external-connectors'

const { apiGet, apiPost, navigate } = vi.hoisted(() => ({ apiGet: vi.fn(), apiPost: vi.fn(), navigate: vi.fn() }))

vi.mock('@/lib/api-client', () => ({ api: { get: apiGet, post: apiPost, delete: vi.fn() } }))

// Key-echo translator, with the name a sentence takes.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: { name?: string }) => (options?.name ? `${key}|${options.name}` : key),
  }),
}))

vi.mock('react-router', () => ({ useNavigate: () => navigate }))

const { SyncAllModal } = await import('./SyncAllModal')

const ACTIVE: ExternalSession = {
  connected: true, isActive: true, syncStatus: 'SUCCESS',
  lastSyncCompletedAt: '2026-01-10T08:00:00Z', lastSuccessfulSyncAt: '2026-01-10T08:00:00Z',
}
const connector = (id: string, name: string, session: ExternalSession, status: 'READY' | 'UNAVAILABLE' = 'READY'): ExternalConnector => ({
  id, name, status, session, ...(status === 'READY' ? { category: 'investing' as const, color: '#0f766e' } : {}),
})

const CLUB = connector('demo-club', 'Demo Club', ACTIVE)
const SECOND = connector('second-club', 'Second Club', ACTIVE)
const TO_RECONNECT = connector('lapsed-club', 'Lapsed Club', { connected: true, isActive: false, syncStatus: 'FAILED', lastSyncError: 'SESSION_EXPIRED' })
const GONE = connector('old-broker', 'Old Broker', ACTIVE, 'UNAVAILABLE')
const NEVER_USED = connector('unused', 'Unused Club', { connected: false, isActive: false, syncStatus: 'IDLE' })

let listed: ExternalConnector[]
let statuses: Record<string, ExternalSession>

let client: QueryClient

function renderModal(onOpenChange: (open: boolean) => void = () => {}) {
  client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <TooltipProvider><SyncAllModal open onOpenChange={onOpenChange} /></TooltipProvider>
    </QueryClientProvider>,
  )
}

const row = async (name: string) => (await screen.findByText(name)).closest('li') as HTMLElement
const syncCalls = () => apiPost.mock.calls.map(([url]) => url as string)

describe('SyncAllModal with external connectors', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(new Date('2026-01-10T12:00:00Z'))
    listed = [CLUB, SECOND, TO_RECONNECT, GONE, NEVER_USED]
    statuses = {}
    apiGet.mockImplementation((url: string) => {
      if (url === '/external-connectors') return Promise.resolve({ data: listed })
      const id = /^\/external-connectors\/([^/]+)\/status$/.exec(url)?.[1]
      if (id) return Promise.resolve({ data: statuses[id] ?? listed.find((c) => c.id === id)?.session })
      if (['/sync/status', '/crypto/exchange/status', '/crypto/wallet', '/accounts'].includes(url)) return Promise.resolve({ data: [] })
      // The built-in connectors: no status, so no row.
      return Promise.reject(Object.assign(new Error('404'), { response: { status: 404 } }))
    })
    apiPost.mockImplementation((url: string) => Promise.resolve({ data: { ...ACTIVE, syncStatus: url.endsWith('/sync') ? 'QUEUED' : 'SUCCESS' } }))
  })

  it('lists a row for every connector the member is connected to, marked as external', async () => {
    renderModal()
    for (const name of ['Demo Club', 'Second Club', 'Lapsed Club', 'Old Broker']) {
      expect(await row(name)).toHaveTextContent('sync.external.badge')
    }
    expect(screen.queryByText('Unused Club')).not.toBeInTheDocument()
  })

  it('syncs in one go those that are ready and usable, each once, and no other', async () => {
    renderModal()
    await row('Old Broker')
    fireEvent.click(screen.getByRole('button', { name: 'sync.all.syncAll' }))
    await waitFor(() => expect(syncCalls()).toHaveLength(2))
    expect(syncCalls().sort()).toEqual(['/external-connectors/demo-club/sync', '/external-connectors/second-club/sync'])
  })

  it('sends a connection to reconnect to its own page: nothing signs in from here', async () => {
    const onOpenChange = vi.fn()
    renderModal(onOpenChange)
    const lapsed = await row('Lapsed Club')
    expect(lapsed).toHaveTextContent('sync.external.needsReconnect')
    expect(lapsed).not.toHaveTextContent('sync.connectionStatus.FAILED')
    fireEvent.click(within(lapsed).getByRole('button', { name: 'sync.all.reconnect' }))
    expect(navigate).toHaveBeenCalledWith('/sync?external=lapsed-club')
    expect(onOpenChange).toHaveBeenCalledWith(false)
    expect(apiPost).not.toHaveBeenCalled()
  })

  it('says an unavailable connector and opens its page, where the connection can be removed', async () => {
    renderModal()
    const gone = await row('Old Broker')
    expect(gone).toHaveTextContent('sync.external.unavailableLabel')
    fireEvent.click(within(gone).getByRole('button', { name: 'sync.external.openOne|Old Broker' }))
    expect(navigate).toHaveBeenCalledWith('/sync?external=old-broker')
    expect(apiPost).not.toHaveBeenCalled()
  })

  it('says why its last sync failed in its own sentence, with its name', async () => {
    statuses['demo-club'] = { ...ACTIVE, syncStatus: 'FAILED', lastSyncError: 'UPSTREAM_UNAVAILABLE' }
    renderModal()
    await waitFor(async () =>
      expect(await row('Demo Club')).toHaveTextContent('sync.external.errors.upstreamUnavailable|Demo Club'))
    // Not the sentence of the built-in connectors, which speaks of "the bank".
    expect(await row('Demo Club')).not.toHaveTextContent('sync.failure.unavailable')
  })

  it('says under its row that a sync was refused, and keeps the other rows as they were', async () => {
    apiPost.mockImplementation((url: string) => url.includes('demo-club')
      ? Promise.reject(Object.assign(new Error('429'), { response: { status: 429, data: {} } }))
      : Promise.resolve({ data: { ...ACTIVE, syncStatus: 'QUEUED' } }))
    renderModal()
    const club = await row('Demo Club')
    fireEvent.click(within(club).getByRole('button', { name: 'sync.all.syncOne|Demo Club' }))
    await waitFor(() => expect(club).toHaveTextContent('sync.external.errors.rateLimited|Demo Club'))
    expect(await row('Second Club')).not.toHaveTextContent('sync.external.errors')
  })

  it('says how long a refused sync asks to wait, and reads again what the refusal changed', async () => {
    apiPost.mockRejectedValueOnce(Object.assign(new Error('429'), { response: { status: 429, data: {}, headers: { 'retry-after': '300' } } }))
    renderModal()
    const club = await row('Demo Club')
    fireEvent.click(within(club).getByRole('button', { name: 'sync.all.syncOne|Demo Club' }))
    await waitFor(() => expect(club).toHaveTextContent('sync.external.errors.rateLimitedRetryAfter|Demo Club'))

    // The session ended since the row was drawn: the refusal says so, and the row follows.
    statuses['second-club'] = { connected: true, isActive: false, syncStatus: 'FAILED', lastSyncError: 'SESSION_EXPIRED' }
    apiPost.mockRejectedValueOnce(Object.assign(new Error('422'), { response: { status: 422, data: { code: 'SESSION_EXPIRED' } } }))
    const second = await row('Second Club')
    fireEvent.click(within(second).getByRole('button', { name: 'sync.all.syncOne|Second Club' }))
    // The row says what to do, as any connection to reconnect: its badge and its button.
    await waitFor(() => expect(second).toHaveTextContent('sync.external.needsReconnect'))
    expect(within(second).getByRole('button', { name: 'sync.all.reconnect' })).toBeInTheDocument()
  })

  it('stops saying a refused sync once a later run has taken over', async () => {
    apiPost.mockRejectedValueOnce(Object.assign(new Error('429'), { response: { status: 429, data: {} } }))
    renderModal()
    const club = await row('Demo Club')
    fireEvent.click(within(club).getByRole('button', { name: 'sync.all.syncOne|Demo Club' }))
    await waitFor(() => expect(club).toHaveTextContent('sync.external.errors.rateLimited|Demo Club'))

    // The scheduled sync ran since: the refusal is about a time that is past.
    statuses['demo-club'] = { ...ACTIVE, lastSyncCompletedAt: '2026-01-10T12:00:00Z', lastSuccessfulSyncAt: '2026-01-10T12:00:00Z' }
    await act(() => client.invalidateQueries({ queryKey: ['sync', 'external-status'] }))
    await waitFor(() => expect(club).not.toHaveTextContent('sync.external.errors'))
  })

  it('refreshes the accounts when a sync of one completes, not for a sync that ended before', async () => {
    const accountReads = () => apiGet.mock.calls.filter(([url]) => url === '/accounts').length
    statuses['demo-club'] = { ...ACTIVE, syncStatus: 'RUNNING' }
    renderModal()
    await row('Second Club')
    await waitFor(() => expect(apiGet).toHaveBeenCalledWith('/external-connectors/second-club/status', expect.anything()))
    await act(() => client.invalidateQueries({ queryKey: ['sync', 'external-status'] }))
    // Second Club's success is from before the dialog opened: nothing to read again.
    const before = accountReads()

    statuses['demo-club'] = { ...ACTIVE, lastSyncCompletedAt: '2026-01-10T12:00:00Z', lastSuccessfulSyncAt: '2026-01-10T12:00:00Z' }
    await act(() => client.invalidateQueries({ queryKey: ['sync', 'external-status'] }))
    await waitFor(() => expect(accountReads()).toBe(before + 1))
  })
})
