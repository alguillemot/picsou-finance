import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { SignInContext } from '@/features/sync/sign-in-again'

const { get, post } = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }))
vi.mock('@/lib/api-client', () => ({ api: { get, post } }))
vi.mock('react-i18next', () => ({ useTranslation: () => ({ t: (key: string) => key }) }))

const { BoursoPanel } = await import('./BoursoPanel')

const DISCONNECTED = { isActive: false, syncStatus: 'IDLE', lastSyncCompletedAt: null, lastSyncError: null }
const QUEUED = { ...DISCONNECTED, isActive: true, syncStatus: 'QUEUED' }
const IMPORTED = { ...QUEUED, syncStatus: 'SUCCESS', lastSyncCompletedAt: '2026-01-15T10:02:00Z' }
const REFUSED_BY_BANK = {
  ...QUEUED, syncStatus: 'FAILED', lastSyncCompletedAt: '2026-01-10T06:00:00Z', lastSyncError: 'UPSTREAM_UNAVAILABLE',
}
const LOST = new Error('Network Error')

const onConnected = vi.fn()

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true })
  onConnected.mockReset()
  get.mockReset().mockResolvedValue({ data: DISCONNECTED })
  post.mockReset()
})
afterEach(() => vi.useRealTimers())

/** Signs in up to the app validation, whose request then fails with `failure`. */
async function validateInApp(failure: unknown, onSignedIn: (() => void) | null = null) {
  post.mockResolvedValueOnce({ data: { processId: 'p1', mfaRequired: true, mfaType: 'APP_PUSH' } })
    .mockRejectedValueOnce(failure)
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <SignInContext value={onSignedIn}><BoursoPanel onConnected={onConnected} /></SignInContext>
    </QueryClientProvider>,
  )
  fireEvent.change(await screen.findByLabelText('sync.bourso.customerId'), { target: { value: '12345678' } })
  fireEvent.change(screen.getByLabelText('sync.bourso.password'), { target: { value: '123456' } })
  fireEvent.click(screen.getByRole('button', { name: 'sync.bourso.connect' }))
  await waitFor(() => expect(post).toHaveBeenCalledTimes(2))
  await act(() => vi.advanceTimersByTimeAsync(0))
}

const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms))

// What Safari gives back once the member returns from the BoursoBank app, and what a proxy answers.
it.each([
  ['no response', LOST],
  ['a proxy timeout', { response: { status: 504, data: '<html>' } }],
])('follows the session when the validation ends with %s', async (_, failure) => {
  await validateInApp(failure)
  expect(screen.getByText('sync.bourso.appValidationPrompt')).toBeInTheDocument()
  expect(screen.queryByText('sync.bourso.errors.serverError')).not.toBeInTheDocument()

  // The network comes back after the page does: the regular status read, every 30 s, fails as well.
  get.mockRejectedValue(LOST)
  await wait(33_000)
  expect(screen.getByText('sync.bourso.appValidationPrompt')).toBeInTheDocument()
  expect(screen.queryByText('sync.bourso.errors.serverError')).not.toBeInTheDocument()

  get.mockResolvedValue({ data: QUEUED })
  await wait(3_000)
  expect(screen.getByText('sync.bourso.sessionActive')).toBeInTheDocument()
  expect(screen.queryByText('sync.bourso.appValidationPrompt')).not.toBeInTheDocument()
  expect(onConnected).not.toHaveBeenCalled()

  get.mockResolvedValue({ data: IMPORTED })
  await wait(3_000)
  expect(onConnected).toHaveBeenCalledOnce()
  // The attempt is spent: nothing sends it again.
  expect(post).toHaveBeenCalledTimes(2)
})

it('connects once when the regular status read saw the finished import first', async () => {
  await validateInApp(LOST)
  // The reads of the follow-up are the bounded ones.
  get.mockImplementation((_, { timeout }) => (timeout ? Promise.reject(LOST) : Promise.resolve({ data: IMPORTED })))
  await wait(30_000)
  expect(screen.getByText('sync.bourso.sessionActive')).toBeInTheDocument()
  expect(onConnected).not.toHaveBeenCalled()

  get.mockResolvedValue({ data: IMPORTED })
  await wait(6_000)
  expect(onConnected).toHaveBeenCalledOnce()
})

it('never brings the form back between the new session and the next status read', async () => {
  await validateInApp(LOST)
  get.mockResolvedValueOnce({ data: QUEUED }).mockReturnValue(new Promise(() => {}))
  await wait(3_000)
  expect(screen.getByText('sync.bourso.sessionActive')).toBeInTheDocument()
  expect(screen.queryByLabelText('sync.bourso.customerId')).not.toBeInTheDocument()
})

it('does not take the session the member is replacing for the new one', async () => {
  const onSignedIn = vi.fn()
  get.mockResolvedValue({ data: REFUSED_BY_BANK })
  await validateInApp(LOST, onSignedIn)
  await wait(6_000)
  expect(screen.getByText('sync.bourso.appValidationPrompt')).toBeInTheDocument()
  expect(onSignedIn).not.toHaveBeenCalled()

  get.mockResolvedValue({ data: QUEUED })
  await wait(3_000)
  expect(onSignedIn).toHaveBeenCalledOnce()
})

it('says the validation never came once the backend has stopped waiting', async () => {
  await validateInApp(LOST)
  await wait(147_000)
  expect(screen.getByText('sync.bourso.appValidationPrompt')).toBeInTheDocument()
  await wait(6_000)
  expect(screen.getByText('sync.bourso.errors.appValidationTimeout')).toBeInTheDocument()
  expect(screen.queryByText('sync.bourso.appValidationPrompt')).not.toBeInTheDocument()
  expect(onConnected).not.toHaveBeenCalled()
})

it('shows at once a failure the backend did answer', async () => {
  await validateInApp({ response: { status: 504, data: { code: 'APP_VALIDATION_TIMEOUT', detail: 'not approved' } } })
  expect(screen.getByText('sync.bourso.errors.appValidationTimeout')).toBeInTheDocument()
  expect(screen.queryByText('sync.bourso.appValidationPrompt')).not.toBeInTheDocument()
})
