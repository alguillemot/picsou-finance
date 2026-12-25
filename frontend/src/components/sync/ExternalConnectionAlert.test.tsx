import '@testing-library/jest-dom/vitest'
import { render, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { ExternalConnector, ExternalSession } from '@/features/sync/external-connectors'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: { name?: string }) => (options?.name ? `${key}|${options.name}` : key),
  }),
}))

const list = vi.hoisted(() => ({ connectors: [] as unknown[], asked: [] as boolean[] }))
vi.mock('@/features/sync/external-hooks', () => ({
  useExternalConnectors: (enabled = true) => {
    list.asked.push(enabled)
    return { connectors: enabled ? list.connectors : [], isLoading: false }
  },
}))

const { ExternalConnectionAlertLine, ExternalConnectionAlertNotice } = await import('./ExternalConnectionAlert')

const ACTIVE: ExternalSession = { connected: true, isActive: true, syncStatus: 'SUCCESS' }
const ENDED: ExternalSession = { connected: true, isActive: false, syncStatus: 'FAILED', lastSyncError: 'SESSION_EXPIRED' }
const club = (extra: Partial<ExternalConnector>): ExternalConnector =>
  ({ id: 'demo-club', status: 'READY', name: 'Demo Club', session: ACTIVE, ...extra })

const line = (source?: string) =>
  render(<ExternalConnectionAlertLine account={{ externalSource: source }}><span>synced</span></ExternalConnectionAlertLine>)

describe('ExternalConnectionAlert', () => {
  beforeEach(() => {
    list.connectors = []
    list.asked = []
  })

  it('says nothing while the connection works: the row keeps its own line', () => {
    list.connectors = [club({})]
    line('demo-club')
    expect(screen.getByText('synced')).toBeInTheDocument()
    expect(screen.queryByText('sync.external.needsReconnect')).not.toBeInTheDocument()
  })

  it('says that the session ended in place of an age that would still read as fresh', () => {
    list.connectors = [club({ session: ENDED })]
    line('demo-club')
    expect(screen.getByText('sync.external.needsReconnect')).toBeInTheDocument()
    expect(screen.queryByText('synced')).not.toBeInTheDocument()
  })

  it('says that the connector does not answer, only when a connection is stored', () => {
    list.connectors = [club({ status: 'UNAVAILABLE' })]
    const { unmount } = line('demo-club')
    expect(screen.getByText('sync.external.unavailableLabel')).toBeInTheDocument()
    unmount()
    list.connectors = [club({ status: 'UNAVAILABLE', session: { connected: false, isActive: false, syncStatus: 'IDLE' } })]
    line('demo-club')
    expect(screen.getByText('synced')).toBeInTheDocument()
  })

  it('has nothing to say of a source that is no connector: a script pushes it', () => {
    list.connectors = [club({ session: ENDED })]
    line('my-script')
    expect(screen.getByText('synced')).toBeInTheDocument()
  })

  it('links the account page to the page of its connector, by its name', () => {
    list.connectors = [club({ session: ENDED })]
    render(<ExternalConnectionAlertNotice account={{ externalSource: 'demo-club' }} />)
    expect(screen.getByText('sync.external.needsReconnect')).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'sync.external.openOne|Demo Club' }))
      .toHaveAttribute('href', '/sync?external=demo-club')
  })

  it('draws nothing on the page of an account whose connection works', () => {
    list.connectors = [club({})]
    const { container } = render(<ExternalConnectionAlertNotice account={{ externalSource: 'demo-club' }} />)
    expect(container).toBeEmptyDOMElement()
  })
})
