import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { ReactNode } from 'react'

const { apiGet, apiPost, apiDelete } = vi.hoisted(() => ({
  apiGet: vi.fn(),
  apiPost: vi.fn(),
  apiDelete: vi.fn(),
}))

vi.mock('@/lib/api-client', () => ({
  api: { get: apiGet, post: apiPost, delete: apiDelete },
}))

// Key-echo translator: assertions target i18n keys, locale content is covered by locales-parity.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}))

const { BricksPanel } = await import('./BricksPanel')

const NO_SESSION = {
  isActive: false, syncStatus: 'IDLE', lastSyncError: null,
  lastSyncStartedAt: null, lastSyncCompletedAt: null,
}

function apiError(code: string) {
  return Object.assign(new Error(code), { response: { status: 400, data: { code } } })
}

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={client}>{children}</QueryClientProvider>
  }
  return render(<BricksPanel />, { wrapper: Wrapper })
}

async function signIn() {
  fireEvent.change(await screen.findByLabelText('sync.bricks.login'), { target: { value: 'member@example.com ' } })
  fireEvent.change(screen.getByLabelText('sync.bricks.password'), { target: { value: 'pw' } })
  fireEvent.click(screen.getByRole('button', { name: 'sync.bricks.connect' }))
}

describe('BricksPanel', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    apiGet.mockResolvedValue({ data: NO_SESSION })
  })

  /** The sidecar keeps the attempt after a wrong code: the member types it again. */
  it('sends the e-mail and password, then the code, which can be typed again', async () => {
    apiPost.mockImplementation((url: string, body: { code?: string }) => {
      if (url === '/bricks/auth/initiate') {
        return Promise.resolve({ data: { processId: 'p1', mfaRequired: true, mfaType: 'OTP' } })
      }
      if (body.code === '000000') return Promise.reject(apiError('INVALID_OTP'))
      return Promise.resolve({ data: { ...NO_SESSION, isActive: true, syncStatus: 'QUEUED' } })
    })
    renderPanel()

    await signIn()
    const code = await screen.findByLabelText('sync.bricks.otpCode')
    expect(apiPost).toHaveBeenCalledWith('/bricks/auth/initiate', { email: 'member@example.com', password: 'pw' })
    fireEvent.change(code, { target: { value: '000000' } })
    fireEvent.click(screen.getByRole('button', { name: 'sync.bricks.validate' }))
    expect(await screen.findByText('sync.bricks.errors.invalidCode')).toBeInTheDocument()

    fireEvent.change(screen.getByLabelText('sync.bricks.otpCode'), { target: { value: '123456' } })
    fireEvent.click(screen.getByRole('button', { name: 'sync.bricks.validate' }))
    await waitFor(() =>
      expect(apiPost).toHaveBeenLastCalledWith('/bricks/auth/complete', { processId: 'p1', code: '123456' }))
  })

  it('speaks of a sign-in waiting for its code only when a sign-in fails, not a sync', async () => {
    apiGet.mockResolvedValue({
      data: { ...NO_SESSION, isActive: true, syncStatus: 'FAILED', lastSyncError: 'UPSTREAM_UNAVAILABLE' },
    })
    const { unmount } = renderPanel()
    expect(await screen.findByText('sync.bricks.errors.serverError')).toBeInTheDocument()
    unmount()

    apiGet.mockResolvedValue({ data: NO_SESSION })
    apiPost.mockRejectedValue(apiError('UPSTREAM_UNAVAILABLE'))
    renderPanel()
    await signIn()
    expect(await screen.findByText('sync.bricks.errors.signInUnavailable')).toBeInTheDocument()
  })

  it('says why an account with an authenticator app cannot connect', async () => {
    apiPost.mockRejectedValue(apiError('MFA_TYPE_UNSUPPORTED'))
    renderPanel()

    await signIn()

    expect(await screen.findByText('sync.bricks.errors.mfaTypeUnsupported')).toBeInTheDocument()
  })
})
