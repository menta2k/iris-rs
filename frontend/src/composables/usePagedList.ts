import { useViewQuery } from './useViewQuery'
import { getCurrentScope, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { useLatestRequest } from './useLatestRequest'
import type { ListParams } from '../services/paging'

type Load<T> = (params: ListParams) => Promise<{data:T[]; meta?:{total:number}}>
const SEARCH_DELAY = 250

export function usePagedList<T>(load: Load<T>, remote = () => true) {
  const rows = shallowRef<T[]>([])
  const error = ref('')
  const view = useViewQuery()
  const page = ref(view.page())
  const pageSize = ref(view.size(50))
  const query = ref(view.get('q'))
  const total = ref(0)
  const loading = ref(false)
  const requests = useLatestRequest()
  let timer: ReturnType<typeof setTimeout> | undefined
  let resetting = false

  function clear() {
    clearTimeout(timer)
    requests.cancel()
    rows.value = []
    error.value = ''
    loading.value = false
  }

  function reset() {
    resetting = true
    clear()
    page.value = view.page()
    pageSize.value = view.size(50)
    query.value = view.get('q')
    total.value = 0
    resetting = false
  }

  async function refresh() {
    clearTimeout(timer)
    const request = requests.begin()
    error.value = ''
    loading.value = true
    try {
      const params = {page:page.value, page_size:pageSize.value, q:query.value.trim(), signal:request.signal}
      let result = await load(params)
      if (!request.current()) return
      const last = Math.max(1, Math.ceil((result.meta?.total ?? result.data.length) / params.page_size))
      if (params.page > last) {
        resetting = true
        page.value = last
        resetting = false
        result = await load({...params, page:last})
        if (!request.current()) return
      }
      rows.value = result.data
      total.value = result.meta?.total ?? result.data.length
    } catch (e) {
      if (!request.current()) return
      rows.value = []
      total.value = 0
      error.value = e instanceof Error ? e.message : 'Could not load records.'
    } finally {
      if (request.current()) loading.value = false
    }
  }

  watch([query,page,pageSize], () => {
    view.save({q:query.value.trim(),page:page.value>1 ? page.value : undefined,page_size:pageSize.value!==50 ? pageSize.value : undefined})
  })
  watch(page, () => {
    if (resetting) return
    clear()
    void refresh()
  }, {flush:'sync'})
  watch([query,pageSize], ([,size], [,previous]) => {
    if (resetting || !remote()) return
    clear()
    resetting = true
    page.value = 1
    resetting = false
    total.value = 0
    loading.value = true
    if (size === previous) timer = setTimeout(refresh, SEARCH_DELAY)
    else void refresh()
  }, {flush:'sync'})
  if (getCurrentScope()) onScopeDispose(() => clearTimeout(timer))
  return {rows, error, page, pageSize, query, total, loading, refresh, reset}
}
