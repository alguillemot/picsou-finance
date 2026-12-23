import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen, within } from '@testing-library/react'
import { MemoryRouter, Route, Routes } from 'react-router'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { LinkProvider } from '@astryxdesign/core/Link'
import { RouterLink } from '@/components/layout/RouterLink'
import type { ExternalConnector } from '@/features/sync/external-connectors'

const { apiGet } = vi.hoisted(() => ({ apiGet: vi.fn() }))

vi.mock('@/lib/api-client', () => ({ api: { get: apiGet, post: vi.fn(), delete: vi.fn() } }))

// Key-echo translator: the rows of the built-in connectors are named by their keys.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { resolvedLanguage: 'fr', language: 'fr' } }),
}))

vi.mock('./BankSyncTab', () => ({ BankSyncTab: () => <div>banks-panel</div> }))
vi.mock('@/components/sync/ExternalConnectorPanel', () => ({
  ExternalConnectorPanel: ({ connector }: { connector: ExternalConnector }) => <div>panel of {connector.id}</div>,
}))

vi.stubGlobal('ResizeObserver', class {
  observe() {}
  unobserve() {}
  disconnect() {}
})

const { SyncPage } = await import('./SyncPage')

const CLUB: ExternalConnector = {
  id: 'demo-club',
  status: 'READY',
  name: 'Demo Club',
  description: { en: 'Positions held through Demo Club.', fr: 'Participations via Demo Club.' },
  category: 'investing',
  keywords: ['syndicate'],
  color: '#0f766e',
  login: { fields: [{ id: 'email', type: 'email', label: { en: 'E-mail' } }] },
  session: { connected: false, isActive: false, syncStatus: 'IDLE' },
}
/** Declared under the id of a built-in connector's page. */
const BANKS: ExternalConnector = { ...CLUB, id: 'banks', name: 'Demo Bank', category: 'banks', color: undefined }
const GONE: ExternalConnector = {
  id: 'old-broker', status: 'UNAVAILABLE', name: 'Old Broker', session: { connected: true, isActive: true, syncStatus: 'SUCCESS' },
}
/** Its connection has no name stored: the id is all there is. */
const NAMELESS: ExternalConnector = { ...GONE, id: 'nameless', name: undefined }
const NEVER_USED: ExternalConnector = { id: 'unused', status: 'UNAVAILABLE', session: CLUB.session }

function renderAt(entry: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[entry]}>
        <LinkProvider component={RouterLink}>
          <Routes>
            <Route path="/sync" element={<SyncPage />} />
          </Routes>
        </LinkProvider>
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

const group = (name: string) => screen.getByRole('list', { name })
const title = () => screen.getByRole('heading', { level: 1 })

describe('SyncPage with external connectors', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    apiGet.mockResolvedValue({ data: [CLUB, BANKS, GONE, NAMELESS, NEVER_USED] })
  })

  it('lists none when the instance declares none, or when the list cannot be read', async () => {
    apiGet.mockResolvedValue({ data: [] })
    const { unmount } = renderAt('/sync')
    await screen.findByRole('link', { name: 'sync.ibkr.title' })
    expect(screen.queryByText('sync.external.badge')).not.toBeInTheDocument()
    unmount()

    apiGet.mockRejectedValue(Object.assign(new Error('404'), { response: { status: 404 } }))
    renderAt('/sync')
    expect(await screen.findByRole('link', { name: 'sync.ibkr.title' })).toBeInTheDocument()
    expect(screen.queryByText('sync.external.badge')).not.toBeInTheDocument()
    expect(screen.queryByRole('list', { name: 'sync.external.groupTitle' })).not.toBeInTheDocument()
  })

  it('lists each one in the category its manifest names, after the built-in ones, marked as external', async () => {
    renderAt('/sync')
    const row = await screen.findByRole('link', { name: /Demo Club/ })
    expect(row).toHaveAttribute('href', '/sync?external=demo-club')
    expect(row).toHaveAccessibleName('Demo Club, sync.external.badge')
    // The link covers the row: the badge sits beside it, in the same item.
    expect(row.closest('li')).toHaveTextContent('sync.external.badge')
    const investing = within(group('sync.categories.investing')).getAllByRole('link')
    expect(investing.at(-1)).toBe(row)
    expect(within(group('sync.categories.banks')).getByRole('link', { name: /Demo Bank/ }))
      .toHaveAttribute('href', '/sync?external=banks')
  })

  it('draws its initials on the colour of its accounts in place of a logo, and no image', async () => {
    renderAt('/sync')
    const row = (await screen.findByRole('link', { name: /Demo Club/ })).closest('li')!
    const disc = row.querySelector('span.rounded-full')!
    expect(disc).toHaveStyle({ backgroundColor: '#0f766e' })
    // An empty coloured disc read as a logo that had not loaded.
    expect(disc).toHaveTextContent('DC')
    expect(row.querySelector('img')).toBeNull()
    // Without a colour, the neutral disc of the other rows, with a plug.
    const plain = screen.getByRole('link', { name: /Demo Bank/ }).closest('li')!.querySelector('span.rounded-full')!
    expect(plain).not.toHaveAttribute('style')
    expect(plain.querySelector('svg')).not.toBeNull()
  })

  it('keeps an unavailable connector only while a connection is left to remove, in a group of its own', async () => {
    renderAt('/sync')
    const leftovers = within(await screen.findByRole('list', { name: 'sync.external.groupTitle' })).getAllByRole('link')
    expect(leftovers.map((link) => link.getAttribute('href'))).toEqual(['/sync?external=old-broker', '/sync?external=nameless'])
    // Under the name its connection kept, else under its id.
    expect(leftovers[0].closest('li')).toHaveTextContent('Old Broker')
    expect(leftovers[1].closest('li')).toHaveTextContent('nameless')
    // Said in its name and on its row: nothing but its removal is left there.
    expect(leftovers[0]).toHaveAccessibleName('Old Broker, sync.external.unavailableLabel')
    expect(screen.queryByText('unused')).not.toBeInTheDocument()
  })

  it("finds one by its name, its keywords or its description in the member's language", async () => {
    renderAt('/sync')
    await screen.findByRole('link', { name: /Demo Club/ })
    const search = screen.getByRole('searchbox')
    for (const query of ['demo cl', 'SYNDICATE', 'participations']) {
      fireEvent.change(search, { target: { value: query } })
      expect(screen.getByRole('link', { name: /Demo Club/ })).toBeInTheDocument()
      expect(screen.queryByRole('link', { name: 'sync.ibkr.title' })).not.toBeInTheDocument()
    }
    fireEvent.change(search, { target: { value: 'positions held' } })
    expect(screen.queryByRole('link', { name: /Demo Club/ })).not.toBeInTheDocument()
  })

  it('opens a page of its own, named after it', async () => {
    renderAt('/sync?external=demo-club')
    expect(await screen.findByText('panel of demo-club')).toBeInTheDocument()
    expect(title()).toHaveTextContent('Demo Club')
    expect(screen.getByRole('link', { name: 'common.back' })).toHaveAttribute('href', '/sync')
  })

  it("never opens a built-in connector's page for an id that is also one", async () => {
    renderAt('/sync?external=banks')
    expect(await screen.findByText('panel of banks')).toBeInTheDocument()
    expect(title()).toHaveTextContent('Demo Bank')
    expect(screen.queryByText('banks-panel')).not.toBeInTheDocument()
  })

  it('falls back to the list for an id that is not declared, or has nothing left to show', async () => {
    renderAt('/sync?external=nowhere')
    expect(await screen.findByRole('link', { name: /Demo Club/ })).toBeInTheDocument()
    expect(title()).toHaveTextContent('sync.connections')
    expect(screen.queryByText(/panel of/)).not.toBeInTheDocument()
  })

  it('falls back to the list for an unavailable connector the member never connected to', async () => {
    renderAt('/sync?external=unused')
    expect(await screen.findByRole('link', { name: /Demo Club/ })).toBeInTheDocument()
    expect(title()).toHaveTextContent('sync.connections')
    expect(screen.queryByText(/panel of/)).not.toBeInTheDocument()
  })
})
