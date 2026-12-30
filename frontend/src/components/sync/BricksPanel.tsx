import { EnvelopeSimple } from '@phosphor-icons/react'
import { SidecarSessionPanel } from "@/components/sync/SidecarSessionPanel"

interface BricksPanelProps {
  onConnected?: () => void
}

/** Bricks.co: e-mail, password, then the code Bricks e-mails. A mistyped code can be typed again. */
export function BricksPanel({ onConnected }: BricksPanelProps = {}) {
  return (
    <SidecarSessionPanel
      provider="bricks"
      translationPrefix="sync.bricks"
      fieldIdPrefix="bricks"
      loginIcon={EnvelopeSimple}
      otpRetryable
      onConnected={onConnected}
    />
  )
}
