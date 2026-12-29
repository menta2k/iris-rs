// How a state is shown, and advice that contains commands.

export type StateLevel = 'ok' | 'warning' | 'failed'

/** Text and style of the badge. */
export const BADGES: Record<StateLevel, [string, string]> = {
  ok: ['works', 'badge-ok'],
  warning: ['check', 'badge-warn'],
  failed: ['fails', 'badge-bad'],
}

/** Commands are between backticks. */
export const parts = (text: string): { text: string; code: boolean }[] =>
  text.split('`').map((t, i) => ({ text: t, code: i % 2 === 1 }))
