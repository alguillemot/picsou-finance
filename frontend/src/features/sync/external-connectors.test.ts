import { describe, expect, it } from 'vitest'
import de from '@/i18n/locales/de.json'
import en from '@/i18n/locales/en.json'
import es from '@/i18n/locales/es.json'
import fr from '@/i18n/locales/fr.json'
import {
  codeBounds, completeWindowMs, connectorCategory, connectorColor, connectorLogoUrl, connectorName,
  connectorSearchWords,
  externalConnectorPath, externalErrorCode, externalErrorKey, isAdministratorFault, isListed, lastSuccessAt,
  localized, loginPayload, needsReconnect, refusalSentence, refusedFields, retryAfterMinutes, secondFactorOf,
  syncsOnDemandOnly,
  type ExternalConnector,
} from './external-connectors'

/** Every code `docs/features/external-connectors.md` names, in its order. */
const DOCUMENTED_CODES = [
  'CONNECTOR_UNAVAILABLE', 'INVALID_CREDENTIALS', 'INVALID_OTP', 'AUTH_ATTEMPT_EXPIRED', 'APP_VALIDATION_TIMEOUT',
  'APP_VALIDATION_CANCELLED', 'MFA_TYPE_UNSUPPORTED', 'ACTION_REQUIRED', 'CAPTCHA_BLOCKED', 'RATE_LIMITED',
  'SESSION_EXPIRED', 'INVALID_SESSION_STATE', 'PORTFOLIO_INCOMPLETE', 'UPSTREAM_FORMAT_CHANGED', 'INVALID_DATA',
  'UPSTREAM_UNAVAILABLE', 'INTERNAL_ERROR', 'SIDECAR_UNAUTHORIZED',
]

const READY: ExternalConnector = {
  id: 'demo-club',
  status: 'READY',
  name: 'Demo Club',
  description: { en: 'Positions held through Demo Club.', fr: 'Participations via Demo Club.' },
  category: 'investing',
  keywords: ['club', 'private equity'],
  color: '#0f766e',
  login: {
    fields: [
      { id: 'email', type: 'email', label: { en: 'E-mail' }, required: true },
      { id: 'password', type: 'password', label: { en: 'Password' }, required: true },
      { id: 'branch', type: 'text', label: { en: 'Branch' } },
    ],
    secondFactors: [{ id: 'OTP', type: 'code', label: { en: 'Code' }, length: 6, numeric: true }],
  },
  session: { connected: false, isActive: false, syncStatus: 'IDLE' },
}

function apiError(status: number, data: Record<string, unknown>, headers?: Record<string, string>) {
  return Object.assign(new Error('refused'), { response: { status, data, headers } })
}

function message(locale: unknown, key: string): unknown {
  return key.split('.').reduce<unknown>((node, part) => (node as Record<string, unknown> | undefined)?.[part], locale)
}

describe('texts of a manifest', () => {
  it("picks the member's language, then English, and nothing else", () => {
    expect(localized({ en: 'Password', fr: 'Mot de passe' }, 'fr')).toBe('Mot de passe')
    expect(localized({ en: 'Password', fr: 'Mot de passe' }, 'fr-CA')).toBe('Mot de passe')
    expect(localized({ en: 'Password', fr: 'Mot de passe' }, 'de')).toBe('Password')
    expect(localized({ en: 'Password', fr: '' }, 'fr')).toBe('Password')
    expect(localized(undefined, 'fr')).toBe('')
  })

  it('never returns anything but a string, whatever a connector sends', () => {
    expect(localized({ en: { html: '<b>x</b>' } } as never, 'en')).toBe('')
    expect(localized('Password' as never, 'en')).toBe('')
  })
})

describe('what the list shows of a connector', () => {
  it('names an unavailable connector by the name its connection kept, else by its id', () => {
    expect(connectorName(READY)).toBe('Demo Club')
    expect(connectorName({ id: 'other', status: 'UNAVAILABLE', name: 'Other Club', session: READY.session })).toBe('Other Club')
    expect(connectorName({ id: 'other', status: 'UNAVAILABLE', session: READY.session })).toBe('other')
  })

  it('takes a colour only in the form the manifest contract allows', () => {
    expect(connectorColor(READY)).toBe('#0f766e')
    expect(connectorColor({ ...READY, color: 'red' })).toBeUndefined()
    expect(connectorColor({ ...READY, color: '#0f766e; background: url(//example.org)' })).toBeUndefined()
    expect(connectorColor({ ...READY, color: undefined })).toBeUndefined()
  })

  it('keeps a category the app has, and none for another', () => {
    expect(connectorCategory(READY)).toBe('investing')
    expect(connectorCategory({ ...READY, category: 'imports' as never })).toBeUndefined()
  })

  it('searches on the name, the description in the member\'s language and the keywords', () => {
    expect(connectorSearchWords(READY, 'fr')).toBe('Demo Club Participations via Demo Club. club private equity')
  })

  it('lists a connector that can be used, or one with a connection left to remove', () => {
    const gone: ExternalConnector = { id: 'other', status: 'UNAVAILABLE', session: READY.session }
    expect(isListed(READY)).toBe(true)
    expect(isListed(gone)).toBe(false)
    expect(isListed({ ...gone, session: { connected: true, isActive: true, syncStatus: 'SUCCESS' } })).toBe(true)
    expect(isListed({ ...gone, session: { connected: true, isActive: false, syncStatus: 'IDLE' } })).toBe(true)
  })

  it('loads a logo from Picsou alone, and only when the manifest sent one', () => {
    expect(connectorLogoUrl(READY, false)).toBeUndefined()
    const light = { ...READY, logo: {} }
    expect(connectorLogoUrl(light, false)).toBe(`/api/external-connectors/${READY.id}/logo`)
    // Without a dark variant, the dark palette shows the only logo there is.
    expect(connectorLogoUrl(light, true)).toBe(`/api/external-connectors/${READY.id}/logo`)
    const both = { ...READY, logo: { dark: true } }
    expect(connectorLogoUrl(both, true)).toBe(`/api/external-connectors/${READY.id}/logo?variant=dark`)
    expect(connectorLogoUrl(both, false)).toBe(`/api/external-connectors/${READY.id}/logo`)
    expect(connectorLogoUrl({ ...light, id: 'a b' }, false)).toBe('/api/external-connectors/a%20b/logo')
  })

  it('gives a page whose address cannot be a built-in connector\'s', () => {
    expect(externalConnectorPath('banks')).toBe('/sync?external=banks')
    expect(externalConnectorPath('a b')).toBe('/sync?external=a%20b')
  })
})

describe('the member\'s connection', () => {
  it('asks to connect again when it is stored and can no longer be used, whatever ended it', () => {
    expect(needsReconnect({ connected: true, isActive: false, syncStatus: 'FAILED', lastSyncError: 'SESSION_EXPIRED' })).toBe(true)
    // The connector is no longer the one it was opened with: no sync failed, and it is over all the same.
    expect(needsReconnect({ connected: true, isActive: false, syncStatus: 'SUCCESS' })).toBe(true)
    expect(needsReconnect({ connected: true, isActive: true, syncStatus: 'FAILED', lastSyncError: 'UPSTREAM_UNAVAILABLE' })).toBe(false)
    expect(needsReconnect({ connected: false, isActive: false, syncStatus: 'IDLE' })).toBe(false)
  })

  it('reads the last success from either time the status gives, and none from a failure', () => {
    expect(lastSuccessAt({ connected: true, isActive: true, syncStatus: 'FAILED', lastSuccessfulSyncAt: 'T1', lastSyncCompletedAt: 'T2' })).toBe('T1')
    expect(lastSuccessAt({ connected: true, isActive: true, syncStatus: 'SUCCESS', lastSyncCompletedAt: 'T2' })).toBe('T2')
    expect(lastSuccessAt({ connected: true, isActive: true, syncStatus: 'FAILED', lastSyncCompletedAt: 'T2' })).toBeUndefined()
  })

  it('says a connector the scheduled sync leaves out, unless its manifest says it is covered', () => {
    expect(syncsOnDemandOnly(READY)).toBe(true)
    expect(syncsOnDemandOnly({ ...READY, capabilities: { unattendedSync: false } })).toBe(true)
    expect(syncsOnDemandOnly({ ...READY, capabilities: { unattendedSync: true } })).toBe(false)
  })
})

describe('signing in', () => {
  it('sends every value as typed, and leaves an optional field that is empty out', () => {
    const fields = READY.login!.fields
    expect(loginPayload(fields, { email: ' ada@example.org', password: ' pass word ', branch: '', unknown: 'x' }))
      .toEqual({ email: ' ada@example.org', password: ' pass word ' })
  })

  it('finds the second factor a sign-in names, and none for an id the manifest lacks', () => {
    expect(secondFactorOf(READY, 'OTP')?.type).toBe('code')
    expect(secondFactorOf(READY, 'PUSH')).toBeUndefined()
    expect(secondFactorOf(READY, undefined)).toBeUndefined()
  })

  it('asks for a code of exactly its length, or of 1 to 12 characters without one', () => {
    expect(codeBounds({ id: 'OTP', type: 'code', label: { en: 'Code' }, length: 6 })).toEqual([6, 6])
    expect(codeBounds({ id: 'OTP', type: 'code', label: { en: 'Code' } })).toEqual([1, 12])
  })

  it('gives a second factor the time its connector says, two minutes without a word', () => {
    expect(completeWindowMs({ ...READY, completeSeconds: 300 })).toBe(300_000)
    expect(completeWindowMs(READY)).toBe(120_000)
  })
})

describe('errors', () => {
  it('has a sentence for every documented code, with the connector\'s name, in the four languages', () => {
    for (const code of DOCUMENTED_CODES) {
      for (const locale of [fr, en, de, es]) {
        expect(message(locale, externalErrorKey(code)), code).toEqual(expect.stringContaining('{{name}}'))
      }
    }
  })

  it('has the same keys in the four languages', () => {
    const keys = (locale: typeof fr) => JSON.stringify(Object.entries(locale.sync.external).map(([key, value]) =>
      typeof value === 'string' ? key : [key, Object.keys(value)]))
    for (const locale of [en, de, es]) expect(keys(locale as typeof fr)).toBe(keys(fr))
  })

  it('reads the code of a refusal, a 429 as the rate limit, and nothing it does not know', () => {
    expect(externalErrorCode(apiError(422, { code: 'INVALID_OTP', detail: 'Demo Club rejected the code' }))).toBe('INVALID_OTP')
    expect(externalErrorCode(apiError(429, {}))).toBe('RATE_LIMITED')
    expect(externalErrorCode(apiError(422, { code: 'Call +00 000 to unlock' }))).toBe('UNKNOWN')
    expect(externalErrorCode(new Error('offline'))).toBe('UNKNOWN')
  })

  it('reads how long a 429 says to wait, in whole minutes', () => {
    expect(retryAfterMinutes(apiError(429, {}, { 'retry-after': '90' }))).toBe(2)
    expect(retryAfterMinutes(apiError(429, {}))).toBeUndefined()
    expect(retryAfterMinutes(apiError(429, {}, { 'retry-after': 'soon' }))).toBeUndefined()
  })

  it('never makes a key from a code it does not know', () => {
    expect(externalErrorKey('Call +00 000 to unlock')).toBe('sync.external.errors.unknown')
    expect(externalErrorKey('toString')).toBe('sync.external.errors.unknown')
    expect(externalErrorKey(undefined)).toBe('sync.external.errors.unknown')
    expect(externalErrorKey('INVALID_SESSION_STATE')).toBe('sync.external.errors.sessionExpired')
  })

  it('sends only a fault of the deployment to the administrator', () => {
    expect(isAdministratorFault('CONNECTOR_UNAVAILABLE')).toBe(true)
    expect(isAdministratorFault('SIDECAR_UNAUTHORIZED')).toBe(true)
    expect(isAdministratorFault('INVALID_CREDENTIALS')).toBe(false)
  })

  it('says a refusal in one sentence: the code, the wait, and whom a member should ask', () => {
    const t = ((key: string, options?: { name?: string; minutes?: number }) =>
      [key, options?.name, options?.minutes].filter((part) => part !== undefined).join('|')) as never
    expect(refusalSentence(t, apiError(422, { code: 'INVALID_OTP' }), 'Demo Club', false))
      .toBe('sync.external.errors.invalidCode|Demo Club')
    expect(refusalSentence(t, apiError(429, {}, { 'retry-after': '61' }), 'Demo Club', false))
      .toBe('sync.external.errors.rateLimitedRetryAfter|Demo Club|2')
    expect(refusalSentence(t, apiError(422, { code: 'SIDECAR_UNAUTHORIZED' }), 'Demo Club', false))
      .toBe('sync.external.errors.unauthorized|Demo Club sync.external.askAdmin')
    // An administrator is shown the way to the connectors' card instead.
    expect(refusalSentence(t, apiError(422, { code: 'SIDECAR_UNAUTHORIZED' }), 'Demo Club', true))
      .toBe('sync.external.errors.unauthorized|Demo Club')
  })

  it('reads the ids of the fields a 422 refuses, not what it says of them', () => {
    expect(refusedFields(apiError(422, { errors: { 'fields.email': 'must be an e-mail', other: 'x' } }))).toEqual(['email'])
    expect(refusedFields(apiError(422, { code: 'INVALID_OTP' }))).toEqual([])
    expect(refusedFields(new Error('offline'))).toEqual([])
  })
})
