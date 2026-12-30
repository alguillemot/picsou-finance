import type { ComponentType } from 'react'
import type { SyncConnectorId } from '@/features/sync/connector-catalog'
import { AmexPanel } from './AmexPanel'
import { AmundiPanel } from './AmundiPanel'
import { BanquePopulairePanel } from './BanquePopulairePanel'
import { BnpPanel } from './BnpPanel'
import { BourseDirectPanel } from './BourseDirectPanel'
import { BoursoPanel } from './BoursoPanel'
import { BricksPanel } from './BricksPanel'
import { CaisseEpargnePanel } from './CaisseEpargnePanel'
import { CicPanel } from './CicPanel'
import { CmesPanel } from './CmesPanel'
import { CorumPanel } from './CorumPanel'
import { DegiroPanel } from './DegiroPanel'
import { FortuneoPanel } from './FortuneoPanel'
import { IbkrPanel } from './IbkrPanel'
import { LbpPanel } from './LbpPanel'
import { LouvePanel } from './LouvePanel'
import { NatixisPanel } from './NatixisPanel'
import { PremiereBriquePanel } from './PremiereBriquePanel'
import { RevolutPanel } from './RevolutPanel'
import { SgPanel } from './SgPanel'
import { SimplefinPanel } from './SimplefinPanel'
import { SofidyPanel } from './SofidyPanel'
import { WisePanel } from './WisePanel'
import { YomoniPanel } from './YomoniPanel'

/**
 * The connectors that sign in with a panel of their own: what the add-account dialog opens behind
 * a source, and the Sync all dialog behind a connection that needs a new session.
 */
export const CONNECTOR_PANELS = {
  amex: AmexPanel,
  amundi: AmundiPanel,
  'banque-populaire': BanquePopulairePanel,
  bnp: BnpPanel,
  'bourse-direct': BourseDirectPanel,
  bourso: BoursoPanel,
  bricks: BricksPanel,
  'caisse-epargne': CaisseEpargnePanel,
  cic: CicPanel,
  cmes: CmesPanel,
  corum: CorumPanel,
  degiro: DegiroPanel,
  fortuneo: FortuneoPanel,
  ibkr: IbkrPanel,
  lbp: LbpPanel,
  louve: LouvePanel,
  natixis: NatixisPanel,
  'premiere-brique': PremiereBriquePanel,
  revolut: RevolutPanel,
  sg: SgPanel,
  simplefin: SimplefinPanel,
  sofidy: SofidyPanel,
  wise: WisePanel,
  yomoni: YomoniPanel,
} satisfies Partial<Record<SyncConnectorId, ComponentType<{ onConnected?: () => void }>>>

export type PanelConnectorId = keyof typeof CONNECTOR_PANELS
