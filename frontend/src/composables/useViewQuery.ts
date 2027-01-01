import { getCurrentInstance } from 'vue'

/** Keep applied filters and pagination shareable without adding a history entry per keystroke. */
export function useViewQuery() {
  const router = getCurrentInstance()?.appContext.config.globalProperties.$router
  const get = (key:string) => {
    const value = router?.currentRoute.value.query[key]
    return typeof value === 'string' ? value : ''
  }
  function save(fields:Record<string,string | number | undefined>) {
    if (!router) return
    const route = router.currentRoute.value
    const query = {...route.query}
    for (const [k,v] of Object.entries(fields)) {
      if (!v) delete query[k]
      else query[k] = String(v)
    }
    if (JSON.stringify(query) === JSON.stringify(route.query)) return
    void router.replace({path:route.path,query,hash:route.hash})
  }
  const size = (fallback:number) => [25,50,100].includes(+get('page_size')) ? +get('page_size') : fallback
  const page = () => /^[1-9]\d{0,6}$/.test(get('page')) ? +get('page') : 1
  return {get,save,size,page}
}
