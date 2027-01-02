import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'

const { apiGet, apiPost } = vi.hoisted(() => ({ apiGet: vi.fn(), apiPost: vi.fn() }))

vi.mock('@/lib/api-client', () => ({ api: { get: apiGet, post: apiPost, delete: vi.fn() } }))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}))

const { PremiereBriquePanel } = await import('./PremiereBriquePanel')

const DISCONNECTED = {
  isActive: false,
  syncStatus: 'IDLE',
  lastSyncStartedAt: null,
  lastSyncCompletedAt: null,
  lastSyncError: null,
}
const ON_DESKTOP = { ...DISCONNECTED, webviewLoginSupported: true }

/** `sessions`: the successive answers of the session status, the last one repeated. */
function mockApi(sessions: object[], windowStatus: object) {
  const answers = [...sessions]
  apiGet.mockImplementation((url: string) => {
    if (url === '/premiere-brique/status') {
      return Promise.resolve({ data: answers.length > 1 ? answers.shift() : answers[0] })
    }
    if (url === '/premiere-brique/webview/status/w1') return Promise.resolve({ data: windowStatus })
    return Promise.reject(new Error(`unexpected ${url}`))
  })
  apiPost.mockImplementation((url: string) => {
    if (url === '/premiere-brique/webview/start') {
      return Promise.resolve({ data: { processId: 'w1', status: 'WAITING_LOGIN' } })
    }
    if (url === '/premiere-brique/webview/cancel/w1') return Promise.resolve({ data: { cancelled: true } })
    return Promise.reject(new Error(`unexpected ${url}`))
  })
}

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  render(<QueryClientProvider client={client}><PremiereBriquePanel /></QueryClientProvider>)
}

describe('PremiereBriquePanel', () => {
  beforeEach(() => {
    apiGet.mockReset()
    apiPost.mockReset()
  })

  it('asks for the e-mail and password outside Picsou Desktop', async () => {
    mockApi([DISCONNECTED], {})
    renderPanel()

    expect(await screen.findByLabelText(/sync\.premiereBrique\.login/)).toBeInTheDocument()
    expect(screen.queryByText('sync.premiereBrique.webview.connect')).toBeNull()
    expect(screen.queryByText('sync.unverifiedConnector')).toBeNull()
  })

  it('says on Picsou Desktop, signed in or not, that no real account has run it yet', async () => {
    mockApi([ON_DESKTOP, { ...ON_DESKTOP, isActive: true }], { status: 'SYNCING' })
    renderPanel()

    expect(await screen.findByText('sync.unverifiedConnector')).toBeInTheDocument()
    fireEvent.click(screen.getByText('sync.premiereBrique.webview.connect'))

    expect(await screen.findByText('sync.premiereBrique.sessionActive', {}, { timeout: 4000 })).toBeInTheDocument()
    expect(screen.getByText('sync.unverifiedConnector')).toBeInTheDocument()
  })

  it('opens the sign-in window on Picsou Desktop, with nothing to type, and closes it on cancel', async () => {
    mockApi([ON_DESKTOP], { status: 'WAITING_LOGIN' })
    renderPanel()

    fireEvent.click(await screen.findByText('sync.premiereBrique.webview.connect'))
    expect(screen.queryByLabelText(/sync\.premiereBrique\.password/)).toBeNull()
    expect(await screen.findByText('sync.premiereBrique.webview.waiting')).toBeInTheDocument()

    fireEvent.click(screen.getByText('common.cancel'))
    await waitFor(() => expect(apiPost).toHaveBeenCalledWith('/premiere-brique/webview/cancel/w1'))
    expect(await screen.findByText('sync.premiereBrique.webview.connect')).toBeInTheDocument()
  })

  it('shows the session once the window signed in', async () => {
    mockApi([ON_DESKTOP, { ...ON_DESKTOP, isActive: true, syncStatus: 'RUNNING' }], { status: 'SYNCING' })
    renderPanel()

    fireEvent.click(await screen.findByText('sync.premiereBrique.webview.connect'))

    expect(await screen.findByText('sync.premiereBrique.sessionActive', {}, { timeout: 4000 })).toBeInTheDocument()
  })

  it('says why the window failed', async () => {
    mockApi([ON_DESKTOP], { status: 'FAILED', errorCode: 'CAPTCHA_BLOCKED' })
    renderPanel()

    fireEvent.click(await screen.findByText('sync.premiereBrique.webview.connect'))

    expect(
      await screen.findByText('sync.premiereBrique.errors.captchaBlocked', {}, { timeout: 4000 }),
    ).toBeInTheDocument()
  })
})
