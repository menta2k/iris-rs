import { notify } from './feedback'
export async function copyText(text:string) {
  try {
    await navigator.clipboard.writeText(text)
    notify('Copied to clipboard')
  } catch {
    notify('Copy unavailable. Select the text to copy it manually.')
  }
}
