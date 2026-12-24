import type { TFunction } from 'i18next'
import { getErrorCode, getErrorStatus } from '@/lib/errors'

/**
 * What the app knows of the connectors that live outside the repository, as
 * `docs/features/external-connectors.md` writes their API. Every reading of that document the
 * screen relies on is in this file, so a change of the API is a change here.
 */

/** A text of a manifest: one string per language, `en` always. Plain text, never markup or a key. */
export type LocalizedText = Partial<Record<string, string>>

export type ExternalFieldType = 'text' | 'email' | 'password' | 'tel' | 'numeric' | 'select'

export interface ExternalLoginField {
  id: string
  type: ExternalFieldType
  label: LocalizedText
  hint?: LocalizedText
  required?: boolean
  minLength?: number
  maxLength?: number
  options?: { value: string; label: LocalizedText }[]
}

export interface ExternalSecondFactor {
  id: string
  /** `code`: something to type. `app`: nothing to type, the member approves on their phone. */
  type: 'code' | 'app'
  label: LocalizedText
  hint?: LocalizedText
  length?: number
  numeric?: boolean
}

export type ExternalSyncStatus = 'IDLE' | 'QUEUED' | 'RUNNING' | 'SUCCESS' | 'FAILED'

/** The member's own connection: the answer of `GET …/status`, and `session` in the list. */
export interface ExternalSession {
  /** A connection is stored, usable or not. */
  connected: boolean
  /** It can be used. Stored and not usable means "connect again". */
  isActive: boolean
  syncStatus: ExternalSyncStatus
  lastSyncStartedAt?: string
  lastSyncCompletedAt?: string
  lastSuccessfulSyncAt?: string
  lastSyncError?: string
}

export type ExternalCategory = 'banks' | 'investing' | 'cryptoAndWealth'

/**
 * One declared connector. An `UNAVAILABLE` one carries its `id`, `status` and `session` only,
 * plus the `name` it had when the member's connection was opened, if there is one.
 */
export interface ExternalConnector {
  id: string
  status: 'READY' | 'UNAVAILABLE'
  name?: string
  description?: LocalizedText
  category?: ExternalCategory
  keywords?: string[]
  color?: string
  /** Set when the manifest sent a logo: Picsou serves it itself, with a dark variant or not. */
  logo?: { dark?: boolean }
  login?: {
    notice?: LocalizedText
    fields: ExternalLoginField[]
    secondFactors?: ExternalSecondFactor[]
  }
  capabilities?: { transactions?: boolean; logout?: boolean; unattendedSync?: boolean }
  /** How long a second factor may take, in seconds: the connector's own limit. */
  completeSeconds?: number
  session: ExternalSession
}

/** The answer of `POST …/auth`. `mfaType` is the `id` of one of `login.secondFactors`. */
export interface ExternalAuthResult {
  mfaRequired: boolean
  processId?: string
  mfaType?: string
}

/** The member's language, else English, always as the string it is. */
export function localized(text: LocalizedText | undefined, language: string): string {
  if (!text || typeof text !== 'object') return ''
  const own = text[language.split('-')[0].toLowerCase()]
  if (typeof own === 'string' && own !== '') return own
  return typeof text.en === 'string' ? text.en : ''
}

/** An unavailable connector the member never connected to gives no name: its id stands for it. */
export function connectorName(connector: ExternalConnector): string {
  return connector.name ?? connector.id
}

const CATEGORIES: ReadonlySet<string> = new Set<ExternalCategory>(['banks', 'investing', 'cryptoAndWealth'])

/** The group it is listed in, when its manifest names one the app has. */
export function connectorCategory(connector: ExternalConnector): ExternalCategory | undefined {
  return connector.category && CATEGORIES.has(connector.category) ? connector.category : undefined
}

/** The colour goes into a `style`: only the form the manifest contract allows gets there. */
/**
 * Where a connector's logo is loaded from, when its manifest sent one: Picsou's own origin, which
 * stores the image it checked and wrote again. Never a URL of the connector's.
 */
export function connectorLogoUrl(connector: ExternalConnector, dark: boolean): string | undefined {
  if (!connector.logo) return undefined
  const url = `/api/external-connectors/${encodeURIComponent(connector.id)}/logo`
  return dark && connector.logo.dark === true ? `${url}?variant=dark` : url
}

export function connectorColor(connector: ExternalConnector): string | undefined {
  return typeof connector.color === 'string' && /^#[0-9a-f]{6}$/i.test(connector.color) ? connector.color : undefined
}

/**
 * The stored connection no longer works: its session ended, or the connector is not the one it
 * was opened with. Nothing signs in by itself, since a login is never stored.
 */
export function needsReconnect(session: ExternalSession): boolean {
  return session.connected && !session.isActive
}

/**
 * When the connection last synced with success. The status may give the time of a success
 * without that of its completion, so both are read.
 */
export function lastSuccessAt(session: ExternalSession): string | undefined {
  return session.lastSuccessfulSyncAt ?? (session.syncStatus === 'SUCCESS' ? session.lastSyncCompletedAt : undefined)
}

/** A connector the member can use, or one with a connection left to remove. */
export function isListed(connector: ExternalConnector): boolean {
  return connector.status === 'READY' || connector.session.connected
}

/**
 * A connector's own page. Not `?tab=`: an id is the operator's to choose, and `banks` or `bnp`
 * would open a built-in connector's page.
 */
export function externalConnectorPath(id: string): string {
  return `/sync?external=${encodeURIComponent(id)}`
}

/** What the search of a list matches a connector on, before normalisation. */
export function connectorSearchWords(connector: ExternalConnector, language: string): string {
  return [connectorName(connector), localized(connector.description, language), ...(connector.keywords ?? [])].join(' ')
}

/** A field is required only when its manifest says so. */
export function isRequired(field: ExternalLoginField): boolean {
  return field.required === true
}

/** A code is as long as its factor says, or 1 to 12 characters when it says nothing. */
export function codeBounds(factor: ExternalSecondFactor): [min: number, max: number] {
  return factor.length ? [factor.length, factor.length] : [1, 12]
}

/** The second factor a sign-in asked for, or none when its `mfaType` is not in the manifest. */
export function secondFactorOf(connector: ExternalConnector, mfaType: string | undefined): ExternalSecondFactor | undefined {
  return connector.login?.secondFactors?.find((factor) => factor.id === mfaType)
}

/**
 * The `fields` of `POST …/auth`: every value a string, sent as typed, and an optional field left
 * empty left out.
 */
export function loginPayload(fields: ExternalLoginField[], values: Record<string, string>): Record<string, string> {
  const payload: Record<string, string> = {}
  for (const field of fields) {
    const value = values[field.id] ?? ''
    if (value !== '') payload[field.id] = value
  }
  return payload
}

/** Whether the scheduled sync leaves this connector out: it then syncs only when the member asks. */
export function syncsOnDemandOnly(connector: ExternalConnector): boolean {
  return connector.capabilities?.unattendedSync !== true
}

/**
 * How long a second factor may take, in milliseconds. `POST …/auth/complete` stays open that
 * long for an approval in the provider's app, and past it the attempt is over.
 */
export function completeWindowMs(connector: ExternalConnector): number {
  return (connector.completeSeconds ?? 120) * 1_000
}
/** How often the status is read while an approval whose request was lost may still go through. */
export const LOST_APPROVAL_POLL_MS = 3_000

/** Every code the API names, and the message of `sync.external.errors` that says it. */
const ERROR_KEYS = new Map(Object.entries({
  CONNECTOR_UNAVAILABLE: 'unavailable',
  INVALID_CREDENTIALS: 'invalidCredentials',
  INVALID_OTP: 'invalidCode',
  AUTH_ATTEMPT_EXPIRED: 'attemptExpired',
  APP_VALIDATION_TIMEOUT: 'appTimeout',
  APP_VALIDATION_CANCELLED: 'appCancelled',
  MFA_TYPE_UNSUPPORTED: 'mfaUnsupported',
  ACTION_REQUIRED: 'actionRequired',
  CAPTCHA_BLOCKED: 'captcha',
  RATE_LIMITED: 'rateLimited',
  SESSION_EXPIRED: 'sessionExpired',
  INVALID_SESSION_STATE: 'sessionExpired',
  PORTFOLIO_INCOMPLETE: 'incomplete',
  UPSTREAM_FORMAT_CHANGED: 'formatChanged',
  INVALID_DATA: 'invalidData',
  UPSTREAM_UNAVAILABLE: 'upstreamUnavailable',
  INTERNAL_ERROR: 'internal',
  SIDECAR_UNAUTHORIZED: 'unauthorized',
}))

/** A fault of the deployment: only the administrator can do something about it. */
const ADMIN_CODES: ReadonlySet<string> = new Set(['CONNECTOR_UNAVAILABLE', 'SIDECAR_UNAUTHORIZED'])

export function isAdministratorFault(code: string | null | undefined): boolean {
  return typeof code === 'string' && ADMIN_CODES.has(code)
}

/** Whole minutes of the `Retry-After` of a 429, or none. */
export function retryAfterMinutes(error: unknown): number | undefined {
  const headers = (error as { response?: { headers?: unknown } })?.response?.headers as
    | { get?: (name: string) => unknown; [key: string]: unknown }
    | undefined
  const raw = typeof headers?.get === 'function' ? headers.get('retry-after') : headers?.['retry-after']
  const seconds = Number(raw)
  return Number.isFinite(seconds) && seconds > 0 ? Math.ceil(seconds / 60) : undefined
}

/** The code of a refused request, among those the API names; a 429 is its rate limit. */
export function externalErrorCode(error: unknown): string {
  if (getErrorStatus(error) === 429) return 'RATE_LIMITED'
  const code = getErrorCode(error)
  return code && ERROR_KEYS.has(code) ? code : 'UNKNOWN'
}

/**
 * The key of the message for a code. Never the `detail` of the answer nor a text of the
 * connector: a code the app does not know gets the sentence that names no cause.
 */
export function externalErrorKey(code: string | null | undefined): string {
  return `sync.external.errors.${(code && ERROR_KEYS.get(code)) || 'unknown'}`
}

/**
 * A refused request, in the app's own sentence: its code with the connector's name, how long a
 * rate limit says to wait when it says so, and, for a fault of the deployment, whom a member
 * should ask (an administrator is shown the way to the connectors' card instead).
 */
export function refusalSentence(
  t: TFunction,
  error: unknown,
  name: string,
  isAdmin: boolean,
): string {
  const code = externalErrorCode(error)
  const minutes = code === 'RATE_LIMITED' ? retryAfterMinutes(error) : undefined
  const sentence = minutes === undefined
    ? t(externalErrorKey(code), { name })
    : t('sync.external.errors.rateLimitedRetryAfter', { name, minutes })
  return isAdministratorFault(code) && !isAdmin ? `${sentence} ${t('sync.external.askAdmin')}` : sentence
}

/**
 * The fields a 422 names in its `errors` map, as `fields.<id>`. Only the ids are read: what the
 * map says of each is an English diagnostic, and the form says it in the member's language.
 */
export function refusedFields(error: unknown): string[] {
  const errors = (error as { response?: { data?: { errors?: unknown } } })?.response?.data?.errors
  if (!errors || typeof errors !== 'object') return []
  return Object.keys(errors).filter((key) => key.startsWith('fields.')).map((key) => key.slice('fields.'.length))
}
