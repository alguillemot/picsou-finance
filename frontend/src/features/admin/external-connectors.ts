import { settingsPath } from '@/pages/settings/settings-paths'

/** The card of Settings that lists the declared connectors, for a link from elsewhere in the app. */
export const EXTERNAL_CONNECTORS_ANCHOR = 'external-connectors'
export const EXTERNAL_CONNECTORS_SETTINGS_PATH = `${settingsPath('integrations')}#${EXTERNAL_CONNECTORS_ANCHOR}`
