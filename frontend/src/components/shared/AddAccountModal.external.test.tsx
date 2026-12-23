import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { ExternalConnector } from '@/features/sync/external-connectors'

const { apiGet } = vi.hoisted(() => ({ apiGet: vi.fn() }))

vi.mock('@/lib/api-client', () => ({ api: { get: apiGet, post: vi.fn(), put: vi.fn(), delete: vi.fn() } }))

// Key-echo translator: the built-in sources are named by their keys.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { resolvedLanguage: 'fr', language: 'fr' } }),
}))

vi.mock('@/components/sync/ExternalConnectorPanel', () => ({
  ExternalConnectorPanel: ({ connector, onConnected }: { connector: ExternalConnector; onConnected?: () => void }) => (
    <button type="button" onClick={onConnected}>connect {connector.id}</button>
  ),
}))

vi.stubGlobal('ResizeObserver', class {
  observe() {}
  unobserve() {}
  disconnect() {}
})

const { AddAccountModal } = await import('./AddAccountModal')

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
/** A connection left on a connector that is gone: nothing there adds an account. */
const GONE: ExternalConnector = {
  id: 'old-broker', status: 'UNAVAILABLE', name: 'Old Broker', session: { connected: true, isActive: true, syncStatus: 'SUCCESS' },
}

function renderModal() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <AddAccountModal open onOpenChange={() => {}} />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

describe('AddAccountModal with external connectors', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    apiGet.mockImplementation((url: string) =>
      Promise.resolve({ data: url === '/external-connectors' ? [CLUB, GONE] : [] }))
  })

  it('lists a usable one in the category its manifest names, marked as external, and never an unavailable one', async () => {
    renderModal()
    const row = (await screen.findByText('Demo Club')).closest('li')!
    expect(within(screen.getByRole('list', { name: 'sync.categories.investing' })).getAllByRole('listitem').at(-1)).toBe(row)
    expect(row).toHaveTextContent('sync.external.badge')
    expect(screen.queryByText('Old Broker')).not.toBeInTheDocument()
  })

  it('finds it by a keyword or by its description in the member\'s language', async () => {
    renderModal()
    await screen.findByText('Demo Club')
    const search = screen.getByRole('searchbox')
    fireEvent.change(search, { target: { value: 'syndic' } })
    expect(screen.getByText('Demo Club')).toBeInTheDocument()
    expect(screen.queryByText('sync.ibkr.title')).not.toBeInTheDocument()
    fireEvent.change(search, { target: { value: 'participations' } })
    expect(screen.getByText('Demo Club')).toBeInTheDocument()
  })

  it('opens its panel under its name, then the accounts it brought', async () => {
    renderModal()
    fireEvent.click(await screen.findByText('Demo Club'))
    expect(screen.getByRole('heading', { name: 'Demo Club' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'common.back' })).toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'connect demo-club' }))
    expect(await screen.findByRole('heading', { name: 'addAccount.chooseAccounts.title' })).toBeInTheDocument()
  })

  it('lists none when the instance declares none', async () => {
    apiGet.mockResolvedValue({ data: [] })
    renderModal()
    expect(await screen.findByText('sync.ibkr.title')).toBeInTheDocument()
    expect(screen.queryByText('sync.external.badge')).not.toBeInTheDocument()
  })
})
