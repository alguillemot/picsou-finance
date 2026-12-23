import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { render, screen, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { beforeEach, describe, expect, it, vi } from 'vitest'

const { apiGet } = vi.hoisted(() => ({ apiGet: vi.fn() }))

vi.mock('@/lib/api-client', () => ({ api: { get: apiGet, post: vi.fn(), put: vi.fn(), delete: vi.fn() } }))

// Key-echo translator, with the version a sentence takes.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: { version?: string | number }) =>
      options?.version !== undefined ? `${key}|${options.version}` : key,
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
    apiGet.mockResolvedValue({ data: [{ id: 'gone', status: 'REMOVED' }] })
    renderSection()
    const line = await row('gone')
    expect(line).toHaveTextContent('admin.externalConnectors.status.UNKNOWN')
    expect(line).toHaveTextContent('admin.externalConnectors.fix.UNKNOWN')
    expect(line).not.toHaveTextContent('REMOVED')
  })
})
