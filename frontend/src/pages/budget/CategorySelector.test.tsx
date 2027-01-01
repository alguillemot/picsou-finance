import '@testing-library/jest-dom/vitest'
import { describe, expect, it, vi } from 'vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import type { CategoryOption } from './operations'
import { CategorySelector } from './CategorySelector'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { resolvedLanguage: 'en', language: 'en' } }),
}))

const options: CategoryOption[] = [
  { value: '2', label: 'Home' },
  { value: '3', label: 'Rent', description: 'Home', isNested: true },
  { value: '4', label: 'Fuel', description: 'Car' },
]

const option = (name: RegExp) => screen.getByRole('option', { name })

describe('CategorySelector', () => {
  it('indents a sub-category under its parent, and only there', () => {
    render(<CategorySelector label="Category" options={options} value={undefined} isDefaultOpen />)
    expect(option(/^Rent/).querySelector('.ps-4')).not.toBeNull()
    expect(option(/^Home/).querySelector('.ps-4')).toBeNull()
    expect(option(/^Fuel/).querySelector('.ps-4')).toBeNull()
  })

  it('names the parent for a screen reader, and when a search leaves the parent out', () => {
    render(<CategorySelector label="Category" options={options} value={undefined} isDefaultOpen />)
    fireEvent.change(screen.getByPlaceholderText('common.search'), { target: { value: 'ren' } })
    expect(screen.getAllByRole('option')).toHaveLength(1)
    expect(option(/Rent.*Home/)).toBeInTheDocument()
  })
})
