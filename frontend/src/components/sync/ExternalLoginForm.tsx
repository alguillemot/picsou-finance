import { useId, useState, type FormEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { Selector } from '@astryxdesign/core/Selector'
import { ConnectorField, ConnectorSubmit } from './ConnectorControls'
import { isRequired, localized, type ExternalLoginField } from '@/features/sync/external-connectors'

const KIND = { text: 'text', numeric: 'text', email: 'email', tel: 'phone', password: 'password' } as const

interface ExternalLoginFormProps {
  fields: ExternalLoginField[]
  values: Record<string, string>
  onChange: (id: string, value: string) => void
  /** The fields the API refused, by id: each says so under itself. */
  refused: string[]
  busy: boolean
  submitLabel: string
  busyLabel: string
  onSubmit: () => void
}

/**
 * The sign-in form a manifest describes: one control per field, chosen by its `type`, labelled
 * in the member's language. Nothing here knows a connector. No field asks the browser to fill it
 * in: what the browser holds for this address is Picsou's own login, and these values leave for
 * a third party. A password has no eye either: it is never shown back.
 */
export function ExternalLoginForm({
  fields, values, onChange, refused, busy, submitLabel, busyLabel, onSubmit,
}: ExternalLoginFormProps) {
  const { t, i18n } = useTranslation()
  const language = i18n.resolvedLanguage ?? i18n.language ?? 'en'
  const prefix = useId()
  // A list is not an <input>: the browser's check of a required one is the form's own.
  const [checked, setChecked] = useState(false)
  const unpicked = (field: ExternalLoginField) =>
    field.type === 'select' && isRequired(field) && !values[field.id]

  function submit(event: FormEvent) {
    event.preventDefault()
    if (fields.some(unpicked)) return
    onSubmit()
  }

  return (
    <form className="flex flex-col gap-4" onSubmit={submit}>
      {fields.map((field, index) => {
        const label = localized(field.label, language) || field.id
        const hint = localized(field.hint, language) || undefined
        const value = values[field.id] ?? ''
        const error = refused.includes(field.id) ? t('sync.field.invalid') : undefined
        if (field.type === 'select') {
          const missing = checked && unpicked(field) ? t('sync.field.chooseOne') : undefined
          return (
            <Selector
              key={field.id}
              label={label}
              description={hint}
              isOptional={!isRequired(field)}
              options={(field.options ?? []).map((option) => ({
                value: option.value,
                label: localized(option.label, language) || option.value,
              }))}
              value={value}
              onChange={(next) => onChange(field.id, next)}
              status={missing || error ? { type: 'error', message: missing ?? error } : undefined}
              presentation="adaptive"
              width="100%"
              isDisabled={busy}
            />
          )
        }
        return (
          <ConnectorField
            key={field.id}
            id={`${prefix}-${index}`}
            kind={KIND[field.type]}
            label={label}
            hint={hint}
            required={isRequired(field)}
            format={field.type === 'numeric' ? 'digits' : undefined}
            minLength={field.minLength}
            maxLength={field.maxLength}
            autoComplete={field.type === 'password' ? 'new-password' : 'off'}
            value={value}
            onChange={(next) => onChange(field.id, next)}
            disabled={busy}
            error={error}
          />
        )
      })}
      <ConnectorSubmit busy={busy} label={submitLabel} busyLabel={busyLabel} onPress={() => setChecked(true)} />
    </form>
  )
}
