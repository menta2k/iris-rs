// A focus-trap directive for modal drawers/dialogs that are mounted with v-if.
//
// On mount it remembers the previously focused element, moves focus into the
// drawer, and traps Tab/Shift+Tab within it; Escape invokes the supplied close
// handler. On unmount it restores focus to where it was. Usage:
//
//   <aside v-focus-trap="{ onClose: () => (open = false) }"> … </aside>
//
import type { Directive, DirectiveBinding } from 'vue'

interface FocusTrapValue {
  onClose?: () => void
}

const FOCUSABLE =
  'a[href], button:not([disabled]), textarea:not([disabled]), input:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])'

interface TrapState {
  handler: (e: KeyboardEvent) => void
  previouslyFocused: HTMLElement | null
}

const states = new WeakMap<HTMLElement, TrapState>()

function focusable(el: HTMLElement): HTMLElement[] {
  return Array.from(el.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (n) => n.offsetParent !== null || n === document.activeElement,
  )
}

export const vFocusTrap: Directive<HTMLElement, FocusTrapValue | undefined> = {
  mounted(el: HTMLElement, binding: DirectiveBinding<FocusTrapValue | undefined>) {
    if (!binding.value) return
    const previouslyFocused = document.activeElement as HTMLElement | null

    const handler = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') {
        e.stopPropagation()
        binding.value?.onClose?.()
        return
      }
      if (e.key !== 'Tab') return
      const nodes = focusable(el)
      if (nodes.length === 0) {
        e.preventDefault()
        el.focus()
        return
      }
      const first = nodes[0]
      const last = nodes[nodes.length - 1]
      const active = document.activeElement as HTMLElement | null
      if (e.shiftKey && (active === first || !el.contains(active))) {
        e.preventDefault()
        last.focus()
      } else if (!e.shiftKey && active === last) {
        e.preventDefault()
        first.focus()
      }
    }

    el.addEventListener('keydown', handler)
    states.set(el, { handler, previouslyFocused })

    // Move focus into the drawer (first focusable, else the drawer itself).
    const target = focusable(el)[0] ?? el
    if (target === el && !el.hasAttribute('tabindex')) el.setAttribute('tabindex', '-1')
    requestAnimationFrame(() => target.focus())
  },

  unmounted(el: HTMLElement) {
    const state = states.get(el)
    if (!state) return
    el.removeEventListener('keydown', state.handler)
    state.previouslyFocused?.focus?.()
    states.delete(el)
  },
}
