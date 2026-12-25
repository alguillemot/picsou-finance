import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { beforeEach, describe, expect, it, vi } from 'vitest'

const { apiGet, apiDelete } = vi.hoisted(() => ({ apiGet: vi.fn(), apiDelete: vi.fn() }))

vi.mock('@/lib/api-client', () => ({ api: { get: apiGet, post: vi.fn(), put: vi.fn(), delete: apiDelete } }))

// Key-echo translator, with what a sentence takes: a version, a count or a name.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: { version?: string | number; count?: number; name?: string }) => {
      const taken = options?.version ?? options?.count ?? options?.name
      return taken !== undefined ? `${key}|${taken}` : key
    },
  }),
}))

const { ExternalConnectorsSection } = await import('./ExternalConnectorsSection')

function renderSection(at = '/settings?tab=integrations') {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[at]}><ExternalConnectorsSection /></MemoryRouter>
    </QueryClientProvider>,
  )
}

const row = async (id: string) => (await screen.findByText(id)).closest('li') as HTMLElement

describe('ExternalConnectorsSection', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  it('is not there when no connector is declared, or when the list cannot be read', async () => {
    apiGet.mockResolvedValue({ data: [] })
    const { container, unmount } = renderSection()
    await waitFor(() => expect(apiGet).toHaveBeenCalledWith('/admin/external-connectors', expect.anything()))
    expect(container).toBeEmptyDOMElement()
    unmount()

    apiGet.mockRejectedValue(Object.assign(new Error('404'), { response: { status: 404 } }))
    const again = renderSection()
    await waitFor(() => expect(apiGet).toHaveBeenCalledTimes(2))
    expect(again.container).toBeEmptyDOMElement()
  })

  it('names a connector that is ready, with its id and its version', async () => {
    apiGet.mockResolvedValue({ data: [{ id: 'demo-club', status: 'READY', name: 'Demo Club', version: '0.3.1' }] })
    renderSection()
    expect(await screen.findByRole('heading', { name: 'admin.externalConnectors.title' })).toBeInTheDocument()
    const ready = (await screen.findByText('Demo Club')).closest('li') as HTMLElement
    expect(ready).toHaveTextContent('admin.externalConnectors.status.READY')
    expect(ready).toHaveTextContent('demo-club')
    expect(ready).toHaveTextContent('admin.externalConnectors.version|0.3.1')
    expect(ready).not.toHaveTextContent('admin.externalConnectors.fix')
  })

  it('says for each connector that is not ready what happened and what to do, under its id', async () => {
    apiGet.mockResolvedValue({
      data: [
        { id: 'silent', status: 'UNREACHABLE' },
        { id: 'locked', status: 'UNAUTHORIZED' },
        { id: 'ahead', status: 'INCOMPATIBLE', contractVersion: 2 },
        { id: 'broken', status: 'MANIFEST_INVALID', errors: { name: 'is too long', 'login.fields[0].type': 'is not a field type' } },
      ],
    })
    renderSection()
    for (const [id, status] of [['silent', 'UNREACHABLE'], ['locked', 'UNAUTHORIZED'], ['broken', 'MANIFEST_INVALID']]) {
      const line = await row(id)
      expect(line).toHaveTextContent(`admin.externalConnectors.status.${status}`)
      expect(line).toHaveTextContent(`admin.externalConnectors.fix.${status}`)
    }
    expect(await row('ahead')).toHaveTextContent('admin.externalConnectors.fix.INCOMPATIBLE|2')
    // Each field of a manifest that breaks the contract, with what is wrong with it.
    const fields = within(await row('broken')).getAllByRole('listitem').map((item) => item.textContent)
    expect(fields).toEqual(['name is too long', 'login.fields[0].type is not a field type'])
  })

  it('shows nothing of a manifest that was not accepted, a name included', async () => {
    apiGet.mockResolvedValue({ data: [{ id: 'broken', status: 'MANIFEST_INVALID', name: 'A name nobody checked', errors: {} }] })
    renderSection()
    expect(await row('broken')).not.toHaveTextContent('A name nobody checked')
  })

  it('says an incompatible connector without a version when it gave none', async () => {
    apiGet.mockResolvedValue({ data: [{ id: 'ahead', status: 'INCOMPATIBLE' }] })
    renderSection()
    expect(await row('ahead')).toHaveTextContent('admin.externalConnectors.fix.INCOMPATIBLE_UNSAID')
  })

  it('keeps the name its members know for a connector that stopped answering, with its id beside', async () => {
    apiGet.mockResolvedValue({ data: [{ id: 'demo-club', status: 'UNREACHABLE', name: 'Demo Club', connections: 2 }] })
    renderSection()
    const line = (await screen.findByText('Demo Club')).closest('li') as HTMLElement
    expect(line).toHaveTextContent('admin.externalConnectors.status.UNREACHABLE')
    expect(line).toHaveTextContent('demo-club')
    expect(line).toHaveTextContent('admin.externalConnectors.fix.UNREACHABLE')
  })

  it('comes into view when a link names it, once its list is there', async () => {
    const scrollIntoView = vi.fn()
    Element.prototype.scrollIntoView = scrollIntoView
    apiGet.mockResolvedValue({ data: [{ id: 'demo-club', status: 'READY', name: 'Demo Club' }] })
    const { unmount } = renderSection()
    await screen.findByText('Demo Club')
    expect(scrollIntoView).not.toHaveBeenCalled()
    unmount()

    renderSection('/settings?tab=integrations#external-connectors')
    await screen.findByText('Demo Club')
    expect(scrollIntoView).toHaveBeenCalledTimes(1)
    expect(document.getElementById('external-connectors')).toContainElement(screen.getByText('Demo Club'))
  })

  it('says a state it does not know as such, without guessing what to do', async () => {
    apiGet.mockResolvedValue({ data: [{ id: 'odd', status: 'SUSPENDED' }] })
    renderSection()
    const line = await row('odd')
    expect(line).toHaveTextContent('admin.externalConnectors.status.UNKNOWN')
    expect(line).toHaveTextContent('admin.externalConnectors.fix.UNKNOWN')
    expect(line).not.toHaveTextContent('SUSPENDED')
    expect(within(line).queryByRole('button')).not.toBeInTheDocument()
  })

  it('says how many members are connected, and nothing when none is', async () => {
    apiGet.mockResolvedValue({
      data: [
        { id: 'demo-club', status: 'READY', name: 'Demo Club', connections: 2 },
        { id: 'silent', status: 'UNREACHABLE', connections: 1 },
        { id: 'unused', status: 'UNAUTHORIZED', connections: 0 },
      ],
    })
    renderSection()
    expect((await screen.findByText('Demo Club')).closest('li')).toHaveTextContent('admin.externalConnectors.connections|2')
    expect(await row('silent')).toHaveTextContent('admin.externalConnectors.connections|1')
    expect(await row('unused')).not.toHaveTextContent('admin.externalConnectors.connections')
    // Only a connector that is no longer declared has connections to forget from here.
    expect(screen.queryByRole('button', { name: 'admin.externalConnectors.forget' })).not.toBeInTheDocument()
  })

  it('lists a connector that is no longer declared under the name its connections kept, and forgets them once confirmed', async () => {
    const gone = { id: 'old-club', status: 'REMOVED', name: 'Old Club', connections: 3 }
    apiGet.mockResolvedValue({ data: [{ id: 'demo-club', status: 'READY', name: 'Demo Club', connections: 0 }, gone] })
    apiDelete.mockResolvedValue({ data: undefined })
    renderSection()
    const line = (await screen.findByText('Old Club')).closest('li') as HTMLElement
    expect(line).toHaveTextContent('admin.externalConnectors.status.REMOVED')
    expect(line).toHaveTextContent('old-club')
    expect(line).toHaveTextContent('admin.externalConnectors.fix.REMOVED')
    expect(line).toHaveTextContent('admin.externalConnectors.connections|3')

    fireEvent.click(within(line).getByRole('button', { name: 'admin.externalConnectors.forget' }))
    // Nothing is deleted before the administrator confirms.
    const dialog = await screen.findByRole('alertdialog')
    expect(dialog).toHaveTextContent('admin.externalConnectors.forgetTitle|Old Club')
    expect(apiDelete).not.toHaveBeenCalled()

    apiGet.mockResolvedValue({ data: [{ id: 'demo-club', status: 'READY', name: 'Demo Club', connections: 0 }] })
    fireEvent.click(within(dialog).getByRole('button', { name: 'admin.externalConnectors.forget' }))
    await waitFor(() => expect(apiDelete).toHaveBeenCalledWith('/admin/external-connectors/old-club/sessions'))
    // The list is read again, and the line is gone with its connections.
    await waitFor(() => expect(screen.queryByText('Old Club')).not.toBeInTheDocument())
    expect(screen.getByText('Demo Club')).toBeInTheDocument()
  })

  it('keeps the dialog open and says why when the connections could not be forgotten', async () => {
    apiGet.mockResolvedValue({ data: [{ id: 'old-club', status: 'REMOVED', connections: 1 }] })
    apiDelete.mockRejectedValue(Object.assign(new Error('409'), { response: { status: 409, data: { code: 'CONFLICT' } } }))
    renderSection()
    // Without a name kept, its id stands for it.
    fireEvent.click(within(await row('old-club')).getByRole('button', { name: 'admin.externalConnectors.forget' }))
    const dialog = await screen.findByRole('alertdialog')
    expect(dialog).toHaveTextContent('admin.externalConnectors.forgetTitle|old-club')
    fireEvent.click(within(dialog).getByRole('button', { name: 'admin.externalConnectors.forget' }))
    await waitFor(() => expect(apiDelete).toHaveBeenCalledTimes(1))
    expect(await within(dialog).findByRole('alert')).toBeInTheDocument()
    expect(await row('old-club')).toBeInTheDocument()
  })
})
