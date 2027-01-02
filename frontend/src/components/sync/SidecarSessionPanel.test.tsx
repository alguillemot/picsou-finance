import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ReactElement } from 'react'

const { get, post } = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }))
vi.mock('@/lib/api-client', () => ({ api: { get, post } }))
vi.mock('react-i18next', () => {
  const t = (key: string) => key
  return { useTranslation: () => ({ t }) }
})

const { AmexPanel } = await import('./AmexPanel')
const { AmundiPanel } = await import('./AmundiPanel')
const { BourseDirectPanel } = await import('./BourseDirectPanel')
const { CicPanel } = await import('./CicPanel')
const { CmesPanel } = await import('./CmesPanel')
const { SgPanel } = await import('./SgPanel')

const DISCONNECTED = { isActive: false, syncStatus: 'IDLE', lastSyncCompletedAt: null, lastSyncError: null }
const CONNECTED = { ...DISCONNECTED, isActive: true, syncStatus: 'QUEUED' }
const LOST = new Error('Network Error')

const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))

/** Signs in with synthetic credentials, up to the second factor the bank asked for. */
async function signIn(panel: ReactElement, prefix: string, mfaType: 'APP_PUSH' | 'SMS') {
  post.mockResolvedValueOnce({ data: { processId: 'p1', mfaRequired: true, mfaType } })
  show(panel)
  fireEvent.change(await screen.findByLabelText(`${prefix}.login`), { target: { value: '12345678' } })
  fireEvent.change(screen.getByLabelText(`${prefix}.password`), { target: { value: '123456' } })
  const terms = screen.queryByRole('checkbox', { name: `${prefix}.termsConfirm` })
  if (terms) fireEvent.click(terms)
  fireEvent.click(screen.getByRole('button', { name: `${prefix}.connect` }))
  await wait(0)
}

function show(panel: ReactElement) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(<QueryClientProvider client={client}>{panel}</QueryClientProvider>)
}

// A status read that fails with the phone's network says nothing of the login under way, and the
// retry of its error card gives that login up.
describe('SidecarSessionPanel while a sign-in waits for the member', () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true })
    get.mockReset().mockResolvedValue({ data: DISCONNECTED })
    post.mockReset()
  })
  afterEach(() => vi.useRealTimers())

  it.each([
    ['CIC', <CicPanel />, 'sync.cic'],
    ['Crédit Mutuel Épargne Salariale', <CmesPanel />, 'sync.cmes'],
    ['Amundi', <AmundiPanel />, 'sync.amundi'],
    ['Société Générale', <SgPanel />, 'sync.sg'],
  ])('follows a lost %s approval through failed status reads', async (_, panel, prefix) => {
    await signIn(panel, prefix, 'APP_PUSH')
    post.mockRejectedValue(LOST)
    get.mockRejectedValue(LOST)
    // The first read of the follow-up comes after 3 s.
    await wait(4_000)
    expect(screen.getByText(`${prefix}.appValidationPrompt`)).toBeInTheDocument()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()

    get.mockResolvedValue({ data: CONNECTED })
    await wait(3_000)
    expect(screen.getByText(`${prefix}.sessionActive`)).toBeInTheDocument()
  })

  it('still shows the refusal of the bank after a failed status read', async () => {
    let refuse: (answer: unknown) => void = () => {}
    post.mockResolvedValueOnce({ data: { processId: 'p1', mfaRequired: true, mfaType: 'APP_PUSH' } })
      .mockReturnValueOnce(new Promise((_, reject) => { refuse = reject }))
    show(<CicPanel />)
    fireEvent.change(await screen.findByLabelText('sync.cic.login'), { target: { value: '12345678' } })
    fireEvent.change(screen.getByLabelText('sync.cic.password'), { target: { value: '123456' } })
    fireEvent.click(screen.getByRole('button', { name: 'sync.cic.connect' }))
    await wait(0)

    // The request is still open: only the regular status read, every 30 s, fails.
    get.mockRejectedValue(LOST)
    await wait(31_000)
    expect(screen.getByText('sync.cic.appValidationPrompt')).toBeInTheDocument()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()

    refuse({ response: { status: 401, data: { code: 'APP_VALIDATION_CANCELLED' } } })
    await wait(0)
    expect(screen.getByRole('alert')).toHaveTextContent('sync.cic.errors.appValidationCancelled')
    expect(screen.queryByText('sync.cic.appValidationPrompt')).not.toBeInTheDocument()
  })

  it('keeps the code form, and only says what the bank said of the code', async () => {
    await signIn(<CicPanel />, 'sync.cic', 'SMS')
    fireEvent.change(screen.getByLabelText('sync.cic.otpCode'), { target: { value: '000000' } })
    get.mockRejectedValue(LOST)
    await wait(31_000)
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(screen.getByLabelText('sync.cic.otpCode')).toHaveValue('000000')

    post.mockRejectedValueOnce({ response: { status: 400, data: { code: 'INVALID_OTP' } } })
    fireEvent.click(screen.getByRole('button', { name: 'sync.cic.validate' }))
    await wait(0)
    expect(screen.getByRole('alert')).toHaveTextContent('sync.cic.errors.invalidCode')
    expect(screen.getByLabelText('sync.cic.otpCode')).toBeInTheDocument()
  })

  it('leaves the failure of the old session unsaid', async () => {
    get.mockResolvedValue({ data: { ...DISCONNECTED, syncStatus: 'FAILED', lastSyncError: 'SESSION_EXPIRED' } })
    await signIn(<AmundiPanel />, 'sync.amundi', 'APP_PUSH')
    post.mockRejectedValue(LOST)
    get.mockRejectedValue(LOST)
    await wait(4_000)
    expect(screen.getByText('sync.amundi.appValidationPrompt')).toBeInTheDocument()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })

  it("keeps waiting for the bank's own sign-in window", async () => {
    get.mockResolvedValue({ data: { ...DISCONNECTED, webviewLoginSupported: true } })
    post.mockResolvedValueOnce({ data: { processId: 'w1', status: 'WAITING_LOGIN' } })
    show(<AmexPanel />)
    fireEvent.click(await screen.findByRole('button', { name: 'sync.amex.webview.connect' }))
    await wait(0)

    get.mockImplementation((url: string) =>
      url.startsWith('/amex/webview/') ? Promise.resolve({ data: { status: 'WAITING_LOGIN' } }) : Promise.reject(LOST))
    await wait(31_000)
    expect(screen.getByText('sync.amex.webview.waiting')).toBeInTheDocument()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })

  it('reports a failed status read when no sign-in is under way', async () => {
    show(<BourseDirectPanel />)
    await screen.findByLabelText('sync.bourseDirect.login')
    get.mockRejectedValue(LOST)
    await wait(31_000)
    expect(screen.getByRole('alert')).toHaveTextContent('sync.bourseDirect.errors.serverError')
  })
})
