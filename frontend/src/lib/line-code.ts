/**
 * The prefixes of a line no market quotes (`providers::UNLISTED_LINE_PREFIX` in the backend) and of
 * a Bricks contract (`providers::BRICKS_LINE_PREFIX`). What follows is Picsou's own key for the line: it tells one line of an account from another, and
 * says nothing to a reader. It stays the line's key everywhere (routes, list keys, requests): only
 * what is printed changes. An ISIN or a ticker a source gave is printed as before.
 */
const INTERNAL_LINE_PREFIXES = ['UNLISTED-', 'BRICKS-']

/** Whether a ticker is Picsou's own key for a line, not a code a market or an issuer gave. */
export function isInternalLineCode(ticker: string | null | undefined): boolean {
  const code = ticker?.trim().toUpperCase() ?? ''
  return INTERNAL_LINE_PREFIXES.some(prefix => code.startsWith(prefix))
}

/** The ticker to print beside a line's name: none when it is an internal key. */
export function shownTicker(ticker: string | null | undefined): string | null {
  return ticker && !isInternalLineCode(ticker) ? ticker : null
}

/**
 * What a line is called where its ticker is the usual word for it (a title, a checkbox, an
 * accessible name): the ticker, unless it is an internal key, then the name. A line an
 * account holds always has a name; where it may be gone (a goal), the caller gives a word for it. The
 * ticker is the last resort so that nothing is ever left blank.
 */
export function lineCodeOrName(ticker: string, name: string | null | undefined): string {
  return shownTicker(ticker) ?? (name?.trim() || ticker)
}
