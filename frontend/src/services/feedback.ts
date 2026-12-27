import { ref } from 'vue'

export const notice = ref('')
let timer: ReturnType<typeof setTimeout>
export function notify(message: string) {
  clearTimeout(timer)
  notice.value = message
  if (message) timer = setTimeout(() => { notice.value = '' }, 4000)
}

export const question = ref('')
export const actionLabel = ref('')
let resolve: ((accepted: boolean) => void) | undefined
export function finishConfirmation(accepted = false) {
  const done = resolve
  resolve = undefined
  question.value = ''
  done?.(accepted)
}
export function ask(message: string, label: string): Promise<boolean> {
  if (!HTMLDialogElement.prototype.showModal) return Promise.resolve(window.confirm(message))
  if (resolve) return Promise.resolve(false)
  actionLabel.value = label
  question.value = message
  return new Promise(done => { resolve = done })
}
