import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ExternalConnector, ExternalSession } from '@/features/sync/external-connectors'
import { syncKeys } from '@/features/sync/keys'
import { useAppStore } from '@/stores/app-store'
import { useAuthStore } from '@/stores/auth-store'
import { useProfileStore } from '@/stores/profile-store'
import { chooseSelectorOption } from '@/test/astryx-selector'

const { apiGet, apiPost, apiDelete, language } = vi.hoisted(() => ({
  apiGet: vi.fn(),
  apiPost: vi.fn(),
  apiDelete: vi.fn(),
  language: { current: 'en' },
}))

vi.mock('@/lib/api-client', () => ({
  api: { get: apiGet, post: apiPost, delete: apiDelete },
}))

// Key-echo translator, with the connector's name when a sentence takes one: the wording itself
// is checked against the locale files in external-connectors.test.ts.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: { name?: string }) => (options?.name ? `${key}|${options.name}` : key),
    i18n: { resolvedLanguage: language.current, language: language.current },
  }),
}))

const { ExternalConnectorPanel } = await import('./ExternalConnectorPanel')

const BASE = '/external-connectors/demo-club'
const NO_SESSION: ExternalSession = { connected: false, isActive: false, syncStatus: 'IDLE' }
const ACTIVE: ExternalSession = {
  connected: true, isActive: true, syncStatus: 'SUCCESS', lastSyncCompletedAt: '2026-01-10T08:00:00Z', lastSuccessfulSyncAt: '2026-01-10T08:00:00Z',
}
const PASSWORD = 'not-a-real-password'

const CLUB: ExternalConnector = {
  id: 'demo-club',
  status: 'READY',
  name: 'Demo Club',
  description: { en: 'Positions held through Demo Club.', fr: 'Participations via Demo Club.' },
  category: 'investing',
  color: '#0f766e',
  capabilities: { unattendedSync: true },
  completeSeconds: 60,
  login: {
    notice: { en: 'Use the login of your Demo Club account.' },
    fields: [
      { id: 'email', type: 'email', label: { en: 'E-mail' }, required: true, maxLength: 254 },
      { id: 'password', type: 'password', label: { en: 'Password', fr: 'Mot de passe' }, required: true },
    ],
    secondFactors: [
      { id: 'OTP', type: 'code', label: { en: 'Code received by e-mail' }, length: 6, numeric: true },
      { id: 'WORD', type: 'code', label: { en: 'Recovery word' }, hint: { en: 'Sent by post' } },
      { id: 'PUSH', type: 'app', label: { en: 'Approve in the Demo Club app' } },
    ],
  },
  session: NO_SESSION,
}

const EVERY_FIELD: ExternalConnector = {
  ...CLUB,
  login: {
    fields: [
      ...CLUB.login!.fields,
      { id: 'member', type: 'numeric', label: { en: 'Member number' }, hint: { en: 'On your card' }, minLength: 4, maxLength: 8 },
      { id: 'phone', type: 'tel', label: { en: 'Phone' } },
      { id: 'nick', type: 'text', label: { en: '<b>Nickname</b>' } },
      {
        id: 'branch', type: 'select', label: { en: 'Branch' }, required: true,
        options: [{ value: 'north', label: { en: 'North', fr: 'Nord' } }, { value: 'south', label: { en: 'South' } }],
      },
    ],
  },
}

function refusal(code: string, status = 422, headers?: Record<string, string>) {
  return Object.assign(new Error(code), {
    response: { status, headers, data: { code, detail: 'Demo Club said something' } },
  })
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

let client: QueryClient

function Harness({ connector, onConnected }: { connector: ExternalConnector; onConnected?: () => void }) {
  return (
    <QueryClientProvider client={client}>
      <ExternalConnectorPanel connector={connector} onConnected={onConnected} />
    </QueryClientProvider>
  )
}

/** The status the API answers with; a test changes it as its connection changes. */
let status: ExternalSession

async function fillLogin(email = 'ada@example.org') {
  fireEvent.change(await screen.findByLabelText('E-mail'), { target: { value: email } })
  fireEvent.change(screen.getByLabelText('Password'), { target: { value: PASSWORD } })
}
const submit = () => fireEvent.click(screen.getByRole('button', { name: /^sync\.external\.(re)?connect$/ }))
/** The panel's own banner: Astryx keeps an empty live region of the same role on the page. */
const banners = () => screen.queryAllByRole('alert').filter((node) => !node.hasAttribute('data-astryx-live-region'))
const findBanner = () => waitFor(() => {
  expect(banners()).toHaveLength(1)
  return banners()[0]
})
/** The card that waits on the member's phone. */
const findWaiting = async () => (await screen.findByText('sync.external.appHint')).closest('[role="status"]') as HTMLElement
const queryWaiting = () => screen.queryByText('sync.external.appHint')
const authCalls = () => apiPost.mock.calls.filter(([url]) => url === `${BASE}/auth`)
const completeCalls = () => apiPost.mock.calls.filter(([url]) => url === `${BASE}/auth/complete`)

describe('ExternalConnectorPanel', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    language.current = 'en'
    status = NO_SESSION
    client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
    apiGet.mockImplementation(() => Promise.resolve({ data: status }))
    useAuthStore.setState({ user: { username: 'ada', role: 'MEMBER' } as never, isAuthenticated: true })
    useProfileStore.setState({ activeMemberId: null })
    useAppStore.setState({ desktopMode: false, advancedMode: true })
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  describe('the form a manifest describes', () => {
    it('draws one control per field, of its type, with its bounds and its hint', async () => {
      render(<Harness connector={EVERY_FIELD} />)
      expect(await screen.findByLabelText('E-mail')).toHaveAttribute('type', 'email')
      expect(screen.getByLabelText('E-mail')).toBeRequired()
      expect(screen.getByLabelText('E-mail')).toHaveAttribute('maxlength', '254')
      const member = screen.getByLabelText(/Member number/)
      expect(member).toHaveAttribute('inputmode', 'numeric')
      expect(member).toHaveAttribute('pattern', '[0-9]{4,8}')
      expect(member).not.toBeRequired()
      expect(screen.getByText('On your card')).toBeInTheDocument()
      expect(screen.getByLabelText(/Phone/)).toHaveAttribute('type', 'tel')
      expect(screen.getByRole('combobox', { name: /Branch/ })).toBeInTheDocument()
      // A number keeps its leading zeros and takes digits only.
      fireEvent.change(member, { target: { value: '00a12' } })
      expect(member).toHaveValue('0012')
    })

    it("writes a manifest's texts in the member's language, else in English", async () => {
      language.current = 'fr'
      render(<Harness connector={CLUB} />)
      expect(await screen.findByLabelText('Mot de passe')).toBeInTheDocument()
      expect(screen.getByLabelText('E-mail')).toBeInTheDocument()
      expect(screen.getByText('Participations via Demo Club.')).toBeInTheDocument()
      expect(screen.getByText('Use the login of your Demo Club account.')).toBeInTheDocument()
    })

    it('shows markup in a text as the characters it is', async () => {
      render(<Harness connector={EVERY_FIELD} />)
      expect(await screen.findByLabelText(/<b>Nickname<\/b>/)).toBeInTheDocument()
      expect(document.querySelector('label b, form b')).toBeNull()
    })

    it('never prefills a password, asks the browser for none, and has no way to show it', async () => {
      render(<Harness connector={CLUB} />)
      const password = await screen.findByLabelText('Password')
      expect(password).toHaveValue('')
      expect(password).toHaveAttribute('type', 'password')
      expect(password).toHaveAttribute('autocomplete', 'new-password')
      expect(screen.getByLabelText('E-mail')).toHaveAttribute('autocomplete', 'off')
      expect(screen.getAllByRole('button').map((button) => button.textContent)).toEqual(['sync.external.connect'])
    })

    it('sends what was typed as `fields`, once the list a manifest requires is picked', async () => {
      apiPost.mockResolvedValue({ data: { mfaRequired: false } })
      render(<Harness connector={EVERY_FIELD} />)
      await fillLogin()
      submit()
      expect(await screen.findByText('sync.field.chooseOne')).toBeInTheDocument()
      expect(authCalls()).toHaveLength(0)

      await chooseSelectorOption(() => screen.getByRole('combobox', { name: /Branch/ }), 'North')
      submit()
      await waitFor(() => expect(authCalls()).toHaveLength(1))
      expect(authCalls()[0][1]).toEqual({
        fields: { email: 'ada@example.org', password: PASSWORD, branch: 'north' },
      })
    })

    it('says under a field that the API refused it, in the app\'s own words', async () => {
      apiPost.mockRejectedValue(Object.assign(new Error('422'), {
        response: { status: 422, data: { errors: { 'fields.email': 'not an address the provider knows' } } },
      }))
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      expect(await screen.findByText('sync.field.invalid')).toBeInTheDocument()
      expect(screen.queryByText(/not an address/)).not.toBeInTheDocument()
      expect(banners()).toHaveLength(0)
    })
  })

  describe('signing in', () => {
    it('reads the status after a sign-in without a second factor, and says once its first sync is done', async () => {
      const onConnected = vi.fn()
      apiPost.mockImplementation(() => {
        status = { connected: true, isActive: true, syncStatus: 'QUEUED' }
        return Promise.resolve({ data: { mfaRequired: false } })
      })
      render(<Harness connector={CLUB} onConnected={onConnected} />)
      await fillLogin()
      submit()
      expect(await screen.findByText('sync.external.active')).toBeInTheDocument()
      expect(screen.getByText('sync.external.queued')).toBeInTheDocument()
      expect(onConnected).not.toHaveBeenCalled()

      status = ACTIVE
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      await waitFor(() => expect(onConnected).toHaveBeenCalledTimes(1))
    })

    it('goes back to the form on refused credentials, the password gone and the rest kept', async () => {
      apiPost.mockRejectedValue(refusal('INVALID_CREDENTIALS'))
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      expect(await findBanner()).toHaveTextContent('sync.external.errors.invalidCredentials|Demo Club')
      expect(screen.getByLabelText('Password')).toHaveValue('')
      expect(screen.getByLabelText('E-mail')).toHaveValue('ada@example.org')
      // The diagnostic of the API is English, for a log: the member reads the app's sentence.
      expect(screen.queryByText(/said something/)).not.toBeInTheDocument()
    })

    it('offers no way to report a problem to the project: the connector is not its own', async () => {
      apiPost.mockRejectedValue(refusal('UPSTREAM_FORMAT_CHANGED'))
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      expect(await findBanner()).toHaveTextContent('sync.external.errors.formatChanged|Demo Club')
      expect(screen.queryByRole('button', { name: /reportProblem/ })).not.toBeInTheDocument()
    })

    it('shows the step of the second factor the sign-in names, bounded as its manifest says', async () => {
      apiPost.mockResolvedValueOnce({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      const code = await screen.findByLabelText('Code received by e-mail')
      expect(code).toHaveAttribute('autocomplete', 'one-time-code')
      expect(code).toHaveAttribute('inputmode', 'numeric')
      expect(code).toHaveAttribute('maxlength', '6')
      expect(code).toHaveFocus()
      expect(screen.queryByLabelText('Password')).not.toBeInTheDocument()
    })

    it('takes letters for a code that is not numeric', async () => {
      apiPost.mockResolvedValueOnce({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'WORD' } })
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      const word = await screen.findByLabelText('Recovery word')
      fireEvent.change(word, { target: { value: 'maple7' } })
      expect(word).toHaveValue('maple7')
      // No length in its manifest: 1 to 12 characters.
      expect(word).toHaveAttribute('minlength', '1')
      expect(word).toHaveAttribute('maxlength', '12')
      expect(screen.getByText('Sent by post')).toBeInTheDocument()
    })

    it('keeps the same attempt after a wrong code, the code emptied', async () => {
      apiPost.mockImplementation((url: string, body: { code?: string }) => {
        if (url === `${BASE}/auth`) return Promise.resolve({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
        if (body.code === '000000') return Promise.reject(refusal('INVALID_OTP'))
        status = ACTIVE
        return Promise.resolve({ data: ACTIVE })
      })
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      fireEvent.change(await screen.findByLabelText('Code received by e-mail'), { target: { value: '000000' } })
      fireEvent.click(screen.getByRole('button', { name: 'sync.external.validate' }))
      expect(await findBanner()).toHaveTextContent('sync.external.errors.invalidCode|Demo Club')
      const again = screen.getByLabelText('Code received by e-mail')
      expect(again).toHaveValue('')

      fireEvent.change(again, { target: { value: '123456' } })
      fireEvent.click(screen.getByRole('button', { name: 'sync.external.validate' }))
      expect(await screen.findByText('sync.external.active')).toBeInTheDocument()
      expect(completeCalls().map(([, body]) => body)).toEqual([
        { processId: 'p-1', code: '000000' },
        { processId: 'p-1', code: '123456' },
      ])
      expect(authCalls()).toHaveLength(1)
    })

    it('goes back to the form when the attempt is too old', async () => {
      apiPost.mockImplementation((url: string) => url === `${BASE}/auth`
        ? Promise.resolve({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
        : Promise.reject(refusal('AUTH_ATTEMPT_EXPIRED')))
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      fireEvent.change(await screen.findByLabelText('Code received by e-mail'), { target: { value: '123456' } })
      fireEvent.click(screen.getByRole('button', { name: 'sync.external.validate' }))
      expect(await findBanner()).toHaveTextContent('sync.external.errors.attemptExpired|Demo Club')
      expect(screen.getByLabelText('Password')).toHaveValue('')
      // The field that held the focus went with its step: the form takes it, not the page.
      await waitFor(() => expect(screen.getByLabelText('E-mail')).toHaveFocus())
    })

    it('keeps the attempt when a code is sent too often: waiting spends no new sign-in', async () => {
      apiPost.mockImplementation((url: string) => url === `${BASE}/auth`
        ? Promise.resolve({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
        : Promise.reject(refusal('', 429, { 'retry-after': '120' })))
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      fireEvent.change(await screen.findByLabelText('Code received by e-mail'), { target: { value: '123456' } })
      fireEvent.click(screen.getByRole('button', { name: 'sync.external.validate' }))
      expect(await findBanner()).toHaveTextContent('sync.external.errors.rateLimitedRetryAfter|Demo Club')
      expect(screen.getByLabelText('Code received by e-mail')).toHaveValue('')
      expect(screen.queryByLabelText('Password')).not.toBeInTheDocument()
    })

    it('waits on the status when a typed code gets no answer: the sign-in ends on the server', async () => {
      apiPost.mockImplementation((url: string) => url === `${BASE}/auth`
        ? Promise.resolve({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
        : Promise.reject(Object.assign(new Error('Network Error'), { code: 'ERR_NETWORK' })))
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      fireEvent.change(await screen.findByLabelText('Code received by e-mail'), { target: { value: '123456' } })
      vi.useFakeTimers()
      fireEvent.click(screen.getByRole('button', { name: 'sync.external.validate' }))
      await act(() => vi.advanceTimersByTimeAsync(10))
      expect(screen.getByText('sync.external.validating')).toBeInTheDocument()
      expect(screen.queryByLabelText('Code received by e-mail')).not.toBeInTheDocument()
      expect(banners()).toHaveLength(0)

      status = ACTIVE
      await act(() => vi.advanceTimersByTimeAsync(3_000))
      await act(() => vi.advanceTimersByTimeAsync(10))
      expect(screen.getByText('sync.external.active')).toBeInTheDocument()
      expect(authCalls()).toHaveLength(1)
    })

    it('goes back to the form on Cancel at the code step, with nothing to say of a phone', async () => {
      apiPost.mockResolvedValueOnce({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      fireEvent.change(await screen.findByLabelText('Code received by e-mail'), { target: { value: '12' } })
      fireEvent.click(screen.getByRole('button', { name: 'common.cancel' }))
      expect(screen.getByLabelText('Password')).toHaveValue('')
      expect(screen.queryByText('sync.external.abandoned')).not.toBeInTheDocument()
      expect(completeCalls()).toHaveLength(0)
    })

    it('says the connection at once after a sign-in without a second factor, before any read of the status', async () => {
      apiPost.mockResolvedValue({ data: { mfaRequired: false } })
      render(<Harness connector={CLUB} />)
      await fillLogin()
      apiGet.mockRejectedValue(new Error('offline'))
      submit()
      expect(await screen.findByText('sync.external.active')).toBeInTheDocument()
      expect(screen.getByText('sync.external.queued')).toBeInTheDocument()
      expect(screen.queryByLabelText('Password')).not.toBeInTheDocument()
    })

    it('reports a connection once, when the sync its sign-in brought has succeeded', async () => {
      const onConnected = vi.fn()
      apiPost.mockImplementation((url: string) => {
        if (url === `${BASE}/auth`) return Promise.resolve({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
        status = { connected: true, isActive: true, syncStatus: 'RUNNING' }
        return Promise.resolve({ data: status })
      })
      // A caller that hands a new function at every render, as a dialog's step does.
      const { rerender } = render(<Harness connector={CLUB} onConnected={() => onConnected()} />)
      await fillLogin()
      submit()
      fireEvent.change(await screen.findByLabelText('Code received by e-mail'), { target: { value: '123456' } })
      fireEvent.click(screen.getByRole('button', { name: 'sync.external.validate' }))
      await screen.findByText('sync.external.active')
      rerender(<Harness connector={CLUB} onConnected={() => onConnected()} />)
      expect(onConnected).not.toHaveBeenCalled()

      status = ACTIVE
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      await waitFor(() => expect(onConnected).toHaveBeenCalledTimes(1))
      rerender(<Harness connector={CLUB} onConnected={() => onConnected()} />)
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      expect(onConnected).toHaveBeenCalledTimes(1)
    })

    it('does not take the sync from before a reconnection for the one it brings', async () => {
      const onConnected = vi.fn()
      const lapsed: ExternalSession = { ...ACTIVE, isActive: false }
      status = lapsed
      apiPost.mockResolvedValue({ data: { mfaRequired: false } })
      render(<Harness connector={{ ...CLUB, session: lapsed }} onConnected={onConnected} />)
      await fillLogin()
      // The status still reads the earlier success until the new sync has run.
      status = { ...ACTIVE }
      submit()
      await screen.findByText('sync.external.active')
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      expect(onConnected).not.toHaveBeenCalled()

      status = { ...ACTIVE, lastSyncCompletedAt: '2026-01-10T12:00:00Z', lastSuccessfulSyncAt: '2026-01-10T12:00:00Z' }
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      await waitFor(() => expect(onConnected).toHaveBeenCalledTimes(1))
    })

    it('refuses a second factor its manifest does not describe', async () => {
      apiPost.mockResolvedValueOnce({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'HARDWARE_KEY' } })
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      expect(await findBanner()).toHaveTextContent('sync.external.errors.mfaUnsupported|Demo Club')
      expect(completeCalls()).toHaveLength(0)
    })
  })

  describe('an approval in the provider\'s app', () => {
    function approvalPending() {
      const approval = deferred<{ data: ExternalSession }>()
      let signal: AbortSignal | undefined
      apiPost.mockImplementation((url: string, _body: unknown, config?: { signal?: AbortSignal }) => {
        if (url === `${BASE}/auth`) return Promise.resolve({ data: { mfaRequired: true, processId: 'p-9', mfaType: 'PUSH' } })
        signal = config?.signal
        return approval.promise
      })
      return { approval, signal: () => signal }
    }

    it('holds the call open with nothing typed, and says what to do', async () => {
      const { approval } = approvalPending()
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      expect(await findWaiting()).toHaveTextContent('Approve in the Demo Club app')
      expect(completeCalls().map(([, body]) => body)).toEqual([{ processId: 'p-9', code: undefined }])

      status = ACTIVE
      await act(async () => approval.resolve({ data: ACTIVE }))
      expect(await screen.findByText('sync.external.active')).toBeInTheDocument()
    })

    it('says a refusal in the app and goes back to the form', async () => {
      const { approval } = approvalPending()
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      await findWaiting()
      await act(async () => approval.reject(refusal('APP_VALIDATION_CANCELLED')))
      expect(await findBanner()).toHaveTextContent('sync.external.errors.appCancelled|Demo Club')
      expect(screen.getByLabelText('Password')).toBeInTheDocument()
    })

    it('lets go of the call on Cancel, without promising the request is gone from the phone', async () => {
      const { approval, signal } = approvalPending()
      const onConnected = vi.fn()
      render(<Harness connector={CLUB} onConnected={onConnected} />)
      await fillLogin()
      submit()
      await findWaiting()
      fireEvent.click(screen.getByRole('button', { name: 'common.cancel' }))

      expect(signal()?.aborted).toBe(true)
      expect(screen.getByText('sync.external.abandoned')).toBeInTheDocument()
      expect(screen.getByLabelText('Password')).toHaveValue('')
      // An answer that still comes reaches nobody: the member gave this sign-in up.
      await act(async () => approval.resolve({ data: ACTIVE }))
      expect(screen.queryByText('sync.external.active')).not.toBeInTheDocument()
      expect(client.getQueryData(syncKeys.externalStatus('demo-club'))).toEqual(NO_SESSION)

      // Approved on the phone all the same: the sign-in ends on the server, and the status shows it.
      status = ACTIVE
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      expect(await screen.findByText('sync.external.active')).toBeInTheDocument()
      expect(screen.queryByText('sync.external.abandoned')).not.toBeInTheDocument()
      // It is this sign-in's connection: a dialog waiting on it moves on.
      expect(onConnected).toHaveBeenCalledTimes(1)

      // And when that connection lapses one day, the note about the phone is not back.
      status = { ...ACTIVE, isActive: false }
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      expect(await screen.findByText('sync.external.needsReconnect')).toBeInTheDocument()
      expect(screen.queryByText('sync.external.abandoned')).not.toBeInTheDocument()
    })

    it('reads the status when the call gets no answer: the approval may still go through', async () => {
      const { approval } = approvalPending()
      const onConnected = vi.fn()
      render(<Harness connector={CLUB} onConnected={onConnected} />)
      await fillLogin()
      submit()
      await findWaiting()

      vi.useFakeTimers()
      await act(async () => approval.reject(Object.assign(new Error('Network Error'), { code: 'ERR_NETWORK' })))
      expect(queryWaiting()).toBeInTheDocument()
      expect(banners()).toHaveLength(0)

      status = ACTIVE
      // One turn of the poll, then the moment the cache takes to tell the page.
      await act(() => vi.advanceTimersByTimeAsync(3_000))
      await act(() => vi.advanceTimersByTimeAsync(10))
      expect(screen.getByText('sync.external.active')).toBeInTheDocument()
      expect(queryWaiting()).not.toBeInTheDocument()
      expect(onConnected).toHaveBeenCalledTimes(1)
    })

    it('lets go of a call still open once the status says the connection is there', async () => {
      const { signal } = approvalPending()
      const onConnected = vi.fn()
      render(<Harness connector={CLUB} onConnected={onConnected} />)
      await fillLogin()
      submit()
      await findWaiting()
      expect(signal()?.aborted).toBe(false)

      // Approved on the phone: a read of the status says so before the held call answers.
      status = ACTIVE
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      expect(await screen.findByText('sync.external.active')).toBeInTheDocument()
      expect(signal()?.aborted).toBe(true)
      expect(onConnected).toHaveBeenCalledTimes(1)
    })

    it('gives the attempt up once the connector\'s own limit has passed since the call left', async () => {
      const { approval } = approvalPending()
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      await findWaiting()

      // Lost half a minute after it left: the connector's 60 s run from the departure.
      vi.useFakeTimers()
      await act(() => vi.advanceTimersByTimeAsync(30_000))
      await act(async () => approval.reject(Object.assign(new Error('Network Error'), { code: 'ERR_NETWORK' })))
      await act(() => vi.advanceTimersByTimeAsync(27_000))
      expect(queryWaiting()).toBeInTheDocument()
      await act(() => vi.advanceTimersByTimeAsync(3_100))
      expect(banners()[0]).toHaveTextContent('sync.external.errors.appTimeout|Demo Club')
      expect(screen.getByLabelText('Password')).toBeInTheDocument()
    })

    it('reads the status one last time before giving up: an approval at the last second counts', async () => {
      const { approval } = approvalPending()
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      await findWaiting()

      vi.useFakeTimers()
      await act(async () => approval.reject(Object.assign(new Error('Network Error'), { code: 'ERR_NETWORK' })))
      await act(() => vi.advanceTimersByTimeAsync(57_000))
      status = ACTIVE
      await act(() => vi.advanceTimersByTimeAsync(3_100))
      expect(screen.getByText('sync.external.active')).toBeInTheDocument()
      expect(banners()).toHaveLength(0)
    })
  })

  describe('a connection', () => {
    beforeEach(() => {
      vi.useFakeTimers({ toFake: ['Date'] })
      vi.setSystemTime(new Date('2026-01-10T12:00:00Z'))
    })

    it('says when it last synced, and syncs on demand: the status tells the rest', async () => {
      status = ACTIVE
      apiPost.mockImplementation(() => {
        status = { ...ACTIVE, syncStatus: 'RUNNING' }
        return Promise.resolve({ data: status })
      })
      render(<Harness connector={{ ...CLUB, session: ACTIVE }} />)
      expect(await screen.findByText('sync.external.active')).toBeInTheDocument()
      expect(screen.getByText(/sync\.all\.lastSuccess/).querySelector('time')).toHaveAttribute('datetime', ACTIVE.lastSuccessfulSyncAt)
      // The panel names no account: it sends to the page that lists them.
      expect(screen.getByRole('link', { name: 'sync.external.accountsLink' })).toHaveAttribute('href', '/accounts')
      expect(screen.queryByLabelText('Password')).not.toBeInTheDocument()

      fireEvent.click(screen.getByRole('button', { name: 'sync.external.sync' }))
      // Said in the head of the panel, and by the button while it spins.
      expect(await screen.findAllByText('sync.external.syncing')).toHaveLength(2)
      expect(apiPost).toHaveBeenCalledWith(`${BASE}/sync`)
    })

    it('says why the last sync failed, with the name and the code, and nothing of the provider', async () => {
      status = { ...ACTIVE, syncStatus: 'FAILED', lastSyncError: 'UPSTREAM_UNAVAILABLE' }
      render(<Harness connector={{ ...CLUB, session: status }} />)
      const alert = await findBanner()
      expect(alert).toHaveTextContent('sync.external.errors.upstreamUnavailable|Demo Club')
      fireEvent.click(screen.getByRole('button', { name: 'sync.failure.code' }))
      expect(alert).toHaveTextContent('UPSTREAM_UNAVAILABLE')
      expect(screen.queryByRole('button', { name: /reportProblem/ })).not.toBeInTheDocument()
    })

    it('says a code it does not know without repeating it', async () => {
      status = { ...ACTIVE, syncStatus: 'FAILED', lastSyncError: 'Call +00 000 to unlock' }
      render(<Harness connector={{ ...CLUB, session: status }} />)
      const alert = await findBanner()
      expect(alert).toHaveTextContent('sync.external.errors.unknown|Demo Club')
      expect(alert).not.toHaveTextContent('Call')
    })

    it('says a sync asked for too often, and how long to wait when the API says', async () => {
      status = ACTIVE
      apiPost.mockRejectedValueOnce(refusal('', 429))
      render(<Harness connector={{ ...CLUB, session: ACTIVE }} />)
      fireEvent.click(await screen.findByRole('button', { name: 'sync.external.sync' }))
      expect(await findBanner()).toHaveTextContent(/^sync\.external\.errors\.rateLimited\|Demo Club/)

      apiPost.mockRejectedValueOnce(refusal('', 429, { 'retry-after': '240' }))
      fireEvent.click(screen.getByRole('button', { name: 'sync.external.sync' }))
      await waitFor(() => expect(banners()[0]).toHaveTextContent('sync.external.errors.rateLimitedRetryAfter|Demo Club'))
    })

    it('has the list read again when the status knows of a connection the list does not', async () => {
      client.setQueryData(syncKeys.externalConnectors(), [CLUB])
      status = NO_SESSION
      render(<Harness connector={CLUB} />)
      await screen.findByLabelText('Password')
      expect(client.getQueryState(syncKeys.externalConnectors())?.isInvalidated).toBe(false)

      // Opened from another tab: "Sync all" and the catalog read the list, not this status.
      status = ACTIVE
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      await screen.findByText('sync.external.active')
      expect(client.getQueryState(syncKeys.externalConnectors())?.isInvalidated).toBe(true)
    })

    it('reads a success that gives its time without that of its completion', async () => {
      status = { connected: true, isActive: true, syncStatus: 'SUCCESS', lastSuccessfulSyncAt: '2026-01-10T08:00:00Z' }
      render(<Harness connector={{ ...CLUB, session: status }} />)
      expect((await screen.findByText(/sync\.all\.lastSuccess/)).querySelector('time'))
        .toHaveAttribute('datetime', '2026-01-10T08:00:00Z')
    })

    it('says that it syncs only when asked, for a connector the scheduled sync leaves out', async () => {
      status = ACTIVE
      const { unmount } = render(<Harness connector={{ ...CLUB, session: ACTIVE }} />)
      await screen.findByText('sync.external.active')
      expect(screen.queryByText('sync.external.onDemandOnly')).not.toBeInTheDocument()
      unmount()

      render(<Harness connector={{ ...CLUB, session: ACTIVE, capabilities: { unattendedSync: false } }} />)
      expect(await screen.findByText('sync.external.onDemandOnly')).toBeInTheDocument()
    })

    it('is forgotten once the member confirms, the accounts kept', async () => {
      status = ACTIVE
      apiDelete.mockImplementation(() => {
        status = NO_SESSION
        return Promise.resolve({ status: 204 })
      })
      render(<Harness connector={{ ...CLUB, session: ACTIVE }} />)
      fireEvent.click(await screen.findByRole('button', { name: 'sync.external.clearSession' }))
      expect(apiDelete).not.toHaveBeenCalled()
      expect(screen.getByText('sync.external.removeConfirm')).toBeInTheDocument()
      const [, confirm] = screen.getAllByRole('button', { name: 'sync.external.clearSession' })
      fireEvent.click(confirm)
      await waitFor(() => expect(apiDelete).toHaveBeenCalledWith(`${BASE}/session`))
      expect(await screen.findByLabelText('Password')).toBeInTheDocument()
    })

    it('waits for the member when it stopped working: nothing signs in by itself', async () => {
      status = { connected: true, isActive: false, syncStatus: 'FAILED', lastSyncError: 'SESSION_EXPIRED' }
      render(<Harness connector={{ ...CLUB, session: status }} />)
      expect(await screen.findByText('sync.external.needsReconnect')).toBeInTheDocument()
      expect(banners()).toHaveLength(0)
      expect(screen.getByRole('button', { name: 'sync.external.reconnect' })).toBeInTheDocument()
      expect(screen.getByLabelText('Password')).toHaveValue('')
      expect(screen.getByRole('button', { name: 'sync.external.remove' })).toBeInTheDocument()
      expect(screen.queryByRole('button', { name: 'sync.external.sync' })).not.toBeInTheDocument()
      await waitFor(() => expect(apiGet).toHaveBeenCalled())
      expect(apiPost).not.toHaveBeenCalled()
    })
  })

  describe('a connector that is unavailable', () => {
    const GONE: ExternalConnector = { id: 'demo-club', status: 'UNAVAILABLE', name: 'Demo Club', session: ACTIVE }

    it('offers nothing but removing the connection', async () => {
      status = ACTIVE
      apiDelete.mockImplementation(() => {
        status = NO_SESSION
        return Promise.resolve({ status: 204 })
      })
      render(<Harness connector={GONE} />)
      expect(screen.getByText('sync.external.unavailableLabel')).toBeInTheDocument()
      // An outage is drawn as an error, and sends to no list of accounts.
      expect(screen.getByRole('img', { name: 'sync.external.unavailableLabel', hidden: true }))
        .toHaveAttribute('data-variant', 'error')
      expect(screen.queryByRole('link', { name: 'sync.external.accountsLink' })).not.toBeInTheDocument()
      expect(screen.getByText(/sync\.external\.unavailable sync\.external\.askAdmin/)).toBeInTheDocument()
      expect(screen.getAllByRole('button').map((button) => button.textContent)).toEqual(['sync.external.remove'])
      expect(document.querySelector('form')).toBeNull()

      fireEvent.click(screen.getByRole('button', { name: 'sync.external.remove' }))
      const [, confirm] = screen.getAllByRole('button', { name: 'sync.external.remove' })
      fireEvent.click(confirm)
      await waitFor(() => expect(apiDelete).toHaveBeenCalledWith(`${BASE}/session`))
      // The status reads what is stored, whatever the connector's state: nothing is left to remove.
      await waitFor(() => expect(screen.queryByRole('button')).not.toBeInTheDocument())
      expect(apiPost).not.toHaveBeenCalled()
    })

    it('says that removing the connection failed', async () => {
      status = ACTIVE
      apiDelete.mockRejectedValue(refusal('INTERNAL_ERROR'))
      render(<Harness connector={GONE} />)
      fireEvent.click(screen.getByRole('button', { name: 'sync.external.remove' }))
      const [, confirm] = screen.getAllByRole('button', { name: 'sync.external.remove' })
      fireEvent.click(confirm)
      expect(await findBanner()).toHaveTextContent('sync.external.errors.internal|Demo Club')
    })

    it('has nothing to remove for a member who never connected', () => {
      render(<Harness connector={{ ...GONE, session: NO_SESSION }} />)
      expect(screen.queryByRole('button')).not.toBeInTheDocument()
    })

    it('gives an administrator the way to the card that says what is wrong, instead of whom to tell', () => {
      status = ACTIVE
      useAuthStore.setState({ user: { username: 'ada', role: 'ADMIN' } as never })
      render(<Harness connector={GONE} />)
      expect(screen.getByText('sync.external.unavailable')).toBeInTheDocument()
      expect(screen.queryByText(/askAdmin/)).not.toBeInTheDocument()
      expect(screen.getByRole('link', { name: 'sync.external.adminLink' }))
        .toHaveAttribute('href', '/settings?tab=integrations#external-connectors')
    })

    it('tells an administrator what to check where Administration is not open to them', () => {
      status = ACTIVE
      useAuthStore.setState({ user: { username: 'ada', role: 'ADMIN' } as never })
      // The desktop app keeps advanced mode, and Administration with it, off until asked.
      useAppStore.setState({ desktopMode: true, advancedMode: false })
      render(<Harness connector={GONE} />)
      expect(screen.getByText('sync.external.adminCheck')).toBeInTheDocument()
      expect(screen.queryByRole('link')).not.toBeInTheDocument()
    })

    it('gives a member no link to settings they cannot open', () => {
      status = ACTIVE
      render(<Harness connector={GONE} />)
      expect(screen.queryByRole('link')).not.toBeInTheDocument()
    })
  })

  describe('a fault of the deployment', () => {
    it('sends a member to the administrator, and an administrator to the card', async () => {
      apiPost.mockRejectedValue(refusal('SIDECAR_UNAUTHORIZED'))
      const { unmount } = render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      expect(await findBanner()).toHaveTextContent('sync.external.errors.unauthorized|Demo Club sync.external.askAdmin')
      expect(screen.queryByRole('link')).not.toBeInTheDocument()
      unmount()

      useAuthStore.setState({ user: { username: 'ada', role: 'ADMIN' } as never })
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      expect(await findBanner()).not.toHaveTextContent('askAdmin')
      expect(screen.getByRole('link', { name: 'sync.external.adminLink' })).toBeInTheDocument()
    })

    it('offers no such link for a refusal of the provider', async () => {
      useAuthStore.setState({ user: { username: 'ada', role: 'ADMIN' } as never })
      apiPost.mockRejectedValue(refusal('INVALID_CREDENTIALS'))
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      await findBanner()
      expect(screen.queryByRole('link')).not.toBeInTheDocument()
    })
  })

  describe('what is typed', () => {
    it('stays out of every cache: the password and the code live in their request alone', async () => {
      const CODE = '424242'
      apiPost.mockImplementation((url: string) => {
        if (url === `${BASE}/auth`) return Promise.resolve({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
        status = ACTIVE
        return Promise.resolve({ data: ACTIVE })
      })
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      fireEvent.change(await screen.findByLabelText('Code received by e-mail'), { target: { value: CODE } })
      fireEvent.click(screen.getByRole('button', { name: 'sync.external.validate' }))
      await screen.findByText('sync.external.active')

      // Sent, each in its own request.
      expect(authCalls()[0][1]).toEqual({ fields: { email: 'ada@example.org', password: PASSWORD } })
      expect(completeCalls()[0][1]).toEqual({ processId: 'p-1', code: CODE })
      const kept = JSON.stringify([
        client.getQueryCache().getAll().map((query) => [query.queryKey, query.state]),
        client.getMutationCache().getAll().map((mutation) => [mutation.options.mutationKey, mutation.state]),
      ])
      expect(kept).not.toContain(PASSWORD)
      expect(kept).not.toContain(CODE)
      expect(document.body.innerHTML).not.toContain(PASSWORD)
      expect(document.body.innerHTML).not.toContain(CODE)
    })

    it('goes with the page on a profile switch, the sign-in under way given up', async () => {
      const approval = deferred<{ data: ExternalSession }>()
      let signal: AbortSignal | undefined
      apiPost.mockImplementation((url: string, _body: unknown, config?: { signal?: AbortSignal }) => {
        if (url === `${BASE}/auth`) return Promise.resolve({ data: { mfaRequired: true, processId: 'p-9', mfaType: 'PUSH' } })
        signal = config?.signal
        return approval.promise
      })
      // As AppLayout does: the page is keyed by the profile shown.
      const { rerender } = render(<div key="own"><Harness connector={CLUB} /></div>)
      await fillLogin()
      submit()
      await findWaiting()

      rerender(<div key="member-7"><Harness connector={CLUB} /></div>)
      expect(signal?.aborted).toBe(true)
      expect(await screen.findByLabelText('E-mail')).toHaveValue('')
      expect(queryWaiting()).not.toBeInTheDocument()

      await act(async () => approval.resolve({ data: ACTIVE }))
      expect(screen.queryByText('sync.external.active')).not.toBeInTheDocument()
    })

    it('never follows the page to another connector: its fields may bear the same ids', async () => {
      const other: ExternalConnector = { ...CLUB, id: 'other-club', name: 'Other Club' }
      apiPost.mockResolvedValueOnce({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
      const { rerender } = render(<Harness connector={CLUB} />)
      await fillLogin()
      rerender(<Harness connector={other} />)
      expect(await screen.findByLabelText('Password')).toHaveValue('')
      expect(screen.getByLabelText('E-mail')).toHaveValue('')

      // Nor does a second factor asked of the first: its attempt is not the other's.
      rerender(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      await screen.findByLabelText('Code received by e-mail')
      rerender(<Harness connector={other} />)
      expect(screen.queryByLabelText('Code received by e-mail')).not.toBeInTheDocument()
      expect(screen.getByLabelText('Password')).toHaveValue('')
    })

    it('is gone once the connection opens elsewhere, and does not come back when it is removed', async () => {
      apiPost.mockResolvedValueOnce({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } })
      apiDelete.mockImplementation(() => {
        status = NO_SESSION
        return Promise.resolve({ status: 204 })
      })
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      fireEvent.change(await screen.findByLabelText('Code received by e-mail'), { target: { value: '4242' } })

      // Signed in from another tab: the status says so at its next read.
      status = ACTIVE
      await act(() => client.invalidateQueries({ queryKey: syncKeys.externalStatus('demo-club') }))
      fireEvent.click(await screen.findByRole('button', { name: 'sync.external.clearSession' }))
      const [, confirm] = screen.getAllByRole('button', { name: 'sync.external.clearSession' })
      fireEvent.click(confirm)
      expect(await screen.findByLabelText('Password')).toHaveValue('')
      expect(screen.getByLabelText('E-mail')).toHaveValue('')
      expect(screen.queryByLabelText('Code received by e-mail')).not.toBeInTheDocument()
      expect(document.body.innerHTML).not.toContain('4242')
    })

    it('drops the answer of a sign-in sent for the profile shown before', async () => {
      useAuthStore.setState({ user: { username: 'ada', role: 'ADMIN' } as never })
      const answer = deferred<{ data: unknown }>()
      apiPost.mockReturnValue(answer.promise)
      render(<Harness connector={CLUB} />)
      await fillLogin()
      submit()
      await waitFor(() => expect(authCalls()).toHaveLength(1))

      useProfileStore.setState({ activeMemberId: 7 })
      await act(async () => answer.resolve({ data: { mfaRequired: true, processId: 'p-1', mfaType: 'OTP' } }))
      expect(screen.queryByLabelText('Code received by e-mail')).not.toBeInTheDocument()
      expect(screen.getByRole('button', { name: 'sync.external.connect' })).toBeInTheDocument()
    })
  })
})
