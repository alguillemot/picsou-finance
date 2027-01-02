export type WhatsNewLocale = 'fr' | 'en' | 'de' | 'es'

export interface WhatsNewRelease {
  version: string
  date: string
  summary: Record<WhatsNewLocale, string>
  highlights: Record<WhatsNewLocale, string[]>
}

export const PICSOU_GITHUB_URL = 'https://github.com/Cloeille/picsou-finance'
export const PICSOU_RELEASES_URL = 'https://github.com/Cloeille/picsou-finance/releases'

/** GitHub page of one release; tags are bare versions such as `1.3.3`. */
export function releaseNotesUrl(version: string): string {
  return `${PICSOU_RELEASES_URL}/tag/${version}`
}

export const PICSOU_UPDATE_COMMAND = 'docker compose pull && docker compose up -d'

/**
 * Latest release highlights shown in the sidebar "Nouveautés" / "What's new" card.
 *
 * Keep only the current release here so the entry bundle stays small; when cutting a new
 * version, move the previous `LATEST_WHATS_NEW` entry to the top of `WHATS_NEW_ARCHIVE`
 * in `whats-new-archive.ts` and replace `LATEST_WHATS_NEW` with the new release.
 */
export const LATEST_WHATS_NEW: WhatsNewRelease = {
  version: '1.3.18',
  date: '2026-12-29',
  summary: {
    fr: 'Société Générale rejoint vos connexions. Un salaire qui change d’un mois à l’autre et une facture payée une fois par an sont maintenant reconnus comme récurrents.',
    en: 'Société Générale joins your connections. A salary that changes from month to month and a bill paid once a year are now recognised as recurring.',
    de: 'Société Générale kommt zu deinen Verbindungen hinzu. Ein Gehalt, das sich von Monat zu Monat ändert, und eine Rechnung, die einmal im Jahr bezahlt wird, werden jetzt als wiederkehrend erkannt.',
    es: 'Société Générale se suma a tus conexiones. Una nómina que cambia de un mes a otro y una factura que se paga una vez al año ya se reconocen como recurrentes.',
  },
  highlights: {
    fr: [
      'Les paramètres ont changé de place : ouvrez-les depuis votre nom, en bas du menu.',
      'Fortuneo lit aussi l’assurance-vie et le PER. CIC Épargne Salariale se connecte depuis l’onglet de Crédit Mutuel, et La Première Brique arrive dans Picsou Desktop.',
      'Une connexion expirée se rétablit depuis « Synchroniser les comptes », sans passer par les paramètres.',
      'Dans un compte de financement participatif manuel, « Ajouter un prêt » calcule l’échéancier et les intérêts à partir des conditions du prêt.',
      'Un virement entre vos comptes importé depuis un fichier ne compte plus comme un revenu et une dépense. Pour corriger les anciens, cliquez une fois sur « Recatégoriser » dans le budget.',
    ],
    en: [
      'Settings have moved: open them from your name, at the bottom of the menu.',
      'Fortuneo also reads life insurance and PER accounts. CIC Employee Savings signs in from the Crédit Mutuel tab, and La Première Brique comes to Picsou Desktop.',
      'An expired connection signs in again from “Sync accounts”, without going through the settings.',
      'In a manual crowdfunding account, “Record a loan” works out the schedule and the interest from the terms of the loan.',
      'A transfer between your own accounts imported from a file no longer counts as income and spending. To correct the old ones, press “Re-categorize” once in the budget.',
    ],
    de: [
      'Die Einstellungen sind umgezogen: Öffne sie über deinen Namen unten im Menü.',
      'Fortuneo liest auch Lebensversicherungen und PER-Konten. CIC Mitarbeitersparen meldest du im Tab von Crédit Mutuel an, und La Première Brique gibt es jetzt in Picsou Desktop.',
      'Eine abgelaufene Verbindung stellst du direkt unter „Konten synchronisieren“ wieder her, ohne Umweg über die Einstellungen.',
      'In einem manuellen Crowdfunding-Konto berechnet „Darlehen erfassen“ den Zahlungsplan und die Zinsen aus den Bedingungen des Darlehens.',
      'Eine Überweisung zwischen deinen eigenen Konten, die aus einer Datei importiert wurde, zählt nicht mehr als Einnahme und Ausgabe. Um die alten zu korrigieren, klicke im Budget einmal auf „Re-categorize“.',
    ],
    es: [
      'Los ajustes han cambiado de sitio: ábrelos desde tu nombre, en la parte inferior del menú.',
      'Fortuneo también lee los seguros de vida y los PER. CIC Ahorro salarial se conecta desde la pestaña de Crédit Mutuel, y La Première Brique llega a Picsou Desktop.',
      'Una conexión caducada se restablece desde «Sincronizar cuentas», sin pasar por los ajustes.',
      'En una cuenta manual de financiación participativa, «Añadir un préstamo» calcula el calendario y los intereses a partir de las condiciones del préstamo.',
      'Una transferencia entre tus propias cuentas importada de un archivo ya no cuenta como ingreso y gasto. Para corregir las antiguas, pulsa una vez «Re-categorize» en el presupuesto.',
    ],
  },
}

export function resolveWhatsNewLocale(language: string | undefined): WhatsNewLocale {
  const code = (language ?? 'en').toLowerCase().slice(0, 2)
  if (code === 'fr' || code === 'en' || code === 'de' || code === 'es') return code
  return 'en'
}

export function getLatestWhatsNew(): WhatsNewRelease {
  return LATEST_WHATS_NEW
}
