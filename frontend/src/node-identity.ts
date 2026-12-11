import {shallowRef} from 'vue'
import {browserOperation,loadBrowserRust} from './gateway/playground-stream.js'

type Address = { name?: string | null, hostname?: string | null, address?: string | null, profile?: string | null }
type NamedNode = Address & {
 id?: string
 host?: string | null
 display_name?: string | null
 modelinfer_source?: { node: Address | null } | null
 vos_node?: { display_name?: string | null, node_ip?: string | null } | null
 vos_metrics?: { data: { hostname?: string | null, device_name?: string | null } } | null
}
type NodeIdentity = {name: string; address: string; profile: string}
type Reader = (node?: NamedNode | null) => NodeIdentity
const empty: NodeIdentity = {name:'',address:'',profile:''}
const readIdentity = shallowRef<Reader>()
let loading: Promise<void> | undefined

export function nodeIdentity(node?: NamedNode | null): NodeIdentity {
 if (readIdentity.value) return readIdentity.value(node)
 if (node && !loading) {
  loading = loadBrowserRust().then(instance => {
   const read = browserOperation(instance,'node_identity')
   readIdentity.value = node => read(JSON.stringify(node??null)) as NodeIdentity
  }).catch(() => {
   loading = undefined
  })
 }
 return empty
}
