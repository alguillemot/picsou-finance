import { AxiosHeaders } from 'axios'
import { describe, expect, it } from 'vitest'
import { createDemoAdapter } from './index'

describe('demo external connectors', () => {
  it('declares none: connectors that live outside the repository are an operator\'s own', async () => {
    const adapter = createDemoAdapter()
    const list = await adapter({ method: 'GET', url: '/external-connectors', headers: new AxiosHeaders() })
    expect(list.data).toEqual([])
  })
})
