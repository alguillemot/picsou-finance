import { Bank } from '@phosphor-icons/react'
import { SidecarSessionPanel } from "@/components/sync/SidecarSessionPanel"
import { premiereBriqueApi } from "@/features/sync/api"

interface PremiereBriquePanelProps {
  onConnected?: () => void
}

const webview = {
  start: premiereBriqueApi.startWebview,
  getStatus: premiereBriqueApi.getWebviewStatus,
  cancel: premiereBriqueApi.cancelWebview,
  // The first successful live check on Picsou Desktop removes it, with the warning that opens
  // docs/features/la-premiere-brique.md.
  unverified: true,
}

/**
 * La Première Brique (real-estate crowdlending). One sign-in with the e-mail
 * and password and no second factor, so the panel never reaches a code screen;
 * Picsou Desktop opens the site's own sign-in page in a window instead of the
 * form. The session is reused by every sync: a new sign-in (and its reCAPTCHA)
 * is only needed once LPB ends it.
 */
export function PremiereBriquePanel({ onConnected }: PremiereBriquePanelProps = {}) {
  return (
    <SidecarSessionPanel
      provider="premiereBrique"
      translationPrefix="sync.premiereBrique"
      fieldIdPrefix="premiere-brique"
      loginIcon={Bank}
      webview={webview}
      onConnected={onConnected}
    />
  )
}
