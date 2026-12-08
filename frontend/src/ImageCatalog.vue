<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'

type CatalogImage = { column: string; image_ref: string; repository: string; tag: string; date: string }
type Node = { id: string; name: string; profile?: string; access_mode?: string }
type Action = 'pull' | 'repair' | 'remove'
type Status = {
 image_ref: string
 state: 'ready' | 'missing' | 'damaged' | 'working' | 'failed'
 stage?: 'queued' | 'pulling' | 'staging' | 'sending' | 'removing'
 bytes?: number | null
 total?: number | null
 error?: string
}

const props = defineProps<{
 request: (path: string, body?: unknown) => Promise<any>
 locale: string
 t: (value: string) => string
}>()

const images = ref<CatalogImage[]>([])
const nodes = ref<Node[]>([])
const nodeId = ref('')
const primaryId = ref<string | null>(null)
const primaryAccess = ref(false)
const primaryView = 'primary'
const primaryUnavailable = () => nodeId.value === primaryView && !primaryAccess.value
const canManage = ref(false)
const loading = ref(false)
const checking = ref(false)
const statuses = ref<Record<string, Status>>({})
const catalogError = ref('')
const nodeError = ref('')
const notice = ref('')
const pending = ref('')
let timer: ReturnType<typeof setInterval> | undefined
let selection = 0

function describe(reason: unknown) {
 const code = (reason as {code?: string})?.code
 return props.t(({
  INFERENCE_IMAGE_CATALOG_NOT_CONFIGURED: '推理镜像目录尚未配置。',
  INFERENCE_IMAGE_CATALOG_UNAVAILABLE: '暂时无法读取飞书推理镜像目录。',
  INFERENCE_IMAGE_NOT_IN_CATALOG: '镜像版本已变更，请刷新目录。',
  INFERENCE_NODE_IMAGES_BUSY: '所选节点正在处理镜像，请稍后再试。',
  INFERENCE_PRIMARY_HOST_ACCESS_DISABLED: '主节点的宿主机执行权限未开启。',
  INFERENCE_NODE_IMAGES_UNAVAILABLE: '暂时无法读取所选节点的镜像状态。',
 } as Record<string, string>)[code ?? ''] ?? '操作未完成，请刷新后重试。')
}

async function load() {
 if (loading.value) return
 loading.value = true
 catalogError.value = ''
 try {
  const catalog: {items: CatalogImage[]; can_manage: boolean} = await props.request('inference/images/catalog')
  selection++
  statuses.value = {}
  images.value = catalog.items
  canManage.value = catalog.can_manage
  if (canManage.value) {
   try {
    const inventory = await props.request('managed-nodes')
    nodes.value = inventory.items
    primaryId.value = inventory.primary_node_id ?? nodes.value.find(node => node.access_mode === 'local')?.id ?? null
    primaryAccess.value = inventory.primary_host_access ?? !!primaryId.value
    if (nodeId.value !== primaryView && !nodes.value.some(node => node.id === nodeId.value)) nodeId.value = primaryView
   } catch (error) {
    nodeError.value = describe(error)
   }
  } else {
   nodes.value = []
   nodeId.value = ''
  }
 } catch (error) {
  catalogError.value = describe(error)
  if ([401, 403].includes((error as {status?: number})?.status ?? 0)) {
   canManage.value = false
   images.value = []
   nodes.value = []
   nodeId.value = ''
  }
 } finally {
  loading.value = false
  if (canManage.value && nodeId.value) void refreshStatus()
 }
}

async function refreshStatus() {
 const node = nodeId.value
 if (!canManage.value || !node || primaryUnavailable() || checking.value || pending.value) return
 const epoch = selection
 checking.value = true
 try {
  const references = [...new Set(images.value.map(image => image.image_ref))]
  const result: Status[] = []
  for (let index = 0; index < references.length; index += 64) {
   const response: {items: Status[]} = await props.request('inference/images/nodes/' + node, {
    action: 'status', images: references.slice(index, index + 64),
   })
   result.push(...response.items)
  }
  if (epoch === selection) {
   statuses.value = Object.fromEntries(result.map(item => [item.image_ref, item]))
   nodeError.value = ''
  }
 } catch (error) {
  if (epoch === selection) {
   statuses.value = {}
   nodeError.value = describe(error)
  }
 } finally {
  checking.value = false
  if (epoch !== selection) void refreshStatus()
 }
}

async function operate(image: CatalogImage, action: Action) {
 if (!nodeId.value || primaryUnavailable() || pending.value) return
 const node = nodeId.value
 const epoch = selection
 const label = nodes.value.find(item => item.id === node)?.name ?? node
 const question = action === 'repair' ? '重新拉取所选节点的镜像？' : '删除所选节点的镜像？'
 if (action !== 'pull' && !window.confirm(`${props.t(question)}\n${label} · ${image.image_ref}`)) return
 pending.value = image.image_ref
 nodeError.value = ''
 notice.value = ''
 try {
  const response: {items: Status[]} = await props.request('inference/images/nodes/' + node, {action, images: [image.image_ref]})
  if (epoch === selection && response.items[0]) statuses.value[image.image_ref] = response.items[0]
 } catch (error) {
  if (epoch === selection) nodeError.value = describe(error)
 } finally {
  pending.value = ''
  void refreshStatus()
 }
}

function statusText(item?: Status) {
 if (!item && primaryUnavailable()) return props.t('暂不可操作')
 if (!item) return props.t(checking.value ? '正在检查镜像' : '未知')
 if (item.state === 'working') return props.t(({
  queued: '已排队', pulling: '正在拉取镜像', staging: '正在准备镜像归档',
  sending: '正在传输镜像', removing: '正在删除镜像',
 } as Record<string, string>)[item.stage ?? ''] ?? '正在处理')
 if (item.state === 'failed') return props.t(({
  NODE_IMAGE_IN_USE: '镜像正在被容器使用',
  NODE_IMAGE_PULL_FAILED: '拉取失败',
  NODE_IMAGE_REMOVE_FAILED: '删除失败',
 } as Record<string, string>)[item.error ?? ''] ?? '操作失败')
 return props.t(({ready: '已准备', missing: '未准备', damaged: '镜像需修复'})[item.state])
}

function percent(item?: Status) {
 return item?.total && item.bytes != null ? Math.floor(100 * item.bytes / item.total) : undefined
}

async function copy(image: CatalogImage) {
 try {
  await navigator.clipboard.writeText(image.image_ref)
  notice.value = props.t('已复制')
 } catch (error) {
  nodeError.value = describe(error)
 }
}

watch(nodeId, () => {
 selection++
 statuses.value = {}
 nodeError.value = ''
 void refreshStatus()
})

onMounted(() => {
 void load()
 timer = setInterval(() => {
  if (Object.values(statuses.value).some(item => item.state === 'working')) void refreshStatus()
 }, 2500)
})
onUnmounted(() => clearInterval(timer))
</script>

<template>
 <section class="section panel image-catalog">
  <div class="catalog-toolbar">
   <label v-if="canManage">{{t('目标节点')}}
    <select v-model="nodeId">
     <option :value="primaryView">{{t('主节点（本机）')}}</option>
     <option v-for="node in nodes.filter(node => node.access_mode !== 'local' && node.id !== primaryId)" :key="node.id" :value="node.id">{{node.name}}{{node.profile ? ' · ' + node.profile : ''}}</option>
    </select>
   </label>
   <button class="quiet" type="button" :disabled="loading" @click="load">{{t('刷新')}}</button>
  </div>
  <p v-if="catalogError" class="error" role="alert">{{catalogError}}</p>
  <p v-if="nodeError" class="error" role="alert">{{nodeError}}</p>
  <p v-if="notice" role="status">{{notice}}</p>
  <p v-if="canManage && !loading && primaryUnavailable()" role="status">{{t('在 VOS 应用商店安装或升级 V-Scheduler 时，开启「ModelInfer 本机免密访问」，将「ModelInfer 宿主机 PID 模式」设为 host。完成后刷新。')}}</p>
  <div v-if="images.length" class="table-wrap">
   <table>
    <thead><tr><th>{{t('镜像地址')}}</th><th>{{t('最近更新')}}</th><th v-if="canManage">{{t('状态')}}</th><th>{{t('操作')}}</th></tr></thead>
    <tbody>
     <tr v-for="image in images" :key="image.column + ':' + image.tag">
      <td><code>{{image.image_ref}}</code></td>
      <td><time :datetime="`${image.date.slice(0,4)}-${image.date.slice(4,6)}-${image.date.slice(6)}`">{{image.date}}</time></td>
      <td v-if="canManage" aria-live="polite">
       <span class="catalog-state" :class="statuses[image.image_ref]?.state">{{statusText(statuses[image.image_ref])}}</span>
       <div v-if="percent(statuses[image.image_ref]) !== undefined">
        <progress max="100" :value="percent(statuses[image.image_ref])"/>
        {{percent(statuses[image.image_ref])}}%
       </div>
       <div v-else-if="statuses[image.image_ref]?.state === 'working'">
        <progress/>
        <small v-if="statuses[image.image_ref].bytes">{{(statuses[image.image_ref].bytes! / 1048576).toFixed(0)}} MiB</small>
       </div>
      </td>
      <td><div class="catalog-actions">
       <button type="button" class="quiet" @click="copy(image)">{{t('复制地址')}}</button>
       <template v-if="canManage && nodeId && statuses[image.image_ref] && statuses[image.image_ref].state!=='working'">
        <button v-if="statuses[image.image_ref].state!=='ready'" type="button" class="quiet" :disabled="!!pending || !!catalogError" @click="operate(image,'pull')">
         {{t(statuses[image.image_ref].state==='missing' ? '拉取镜像' : '继续拉取')}}
        </button>
        <button v-if="statuses[image.image_ref].state!=='missing'" type="button" class="quiet" :disabled="!!pending || !!catalogError" @click="operate(image,'repair')">{{t('重新拉取')}}</button>
        <button v-if="statuses[image.image_ref].state!=='missing'" type="button" class="quiet" :disabled="!!pending || !!catalogError" @click="operate(image,'remove')">{{t('删除镜像')}}</button>
       </template>
      </div></td>
     </tr>
    </tbody>
   </table>
  </div>
  <p v-else-if="!catalogError" role="status">{{t(loading ? '正在读取推理镜像目录' : '暂无已登记的镜像')}}</p>
 </section>
</template>

<style scoped>
.catalog-toolbar,.catalog-actions {display:flex;align-items:center;gap:10px;flex-wrap:wrap}
.catalog-toolbar {justify-content:space-between;margin-bottom:16px}
.catalog-toolbar select {margin-inline-start:8px;padding:8px 10px;border:1px solid #d9e3ee;border-radius:7px;background:#fff;color:inherit}
.catalog-state {display:inline-block;border-radius:5px;padding:3px 7px;background:#eef2f7;color:#455c75}
.catalog-state.ready {background:#dff3e7;color:#17613f}
.catalog-state.damaged,.catalog-state.failed {background:#fce8e6;color:#9b2929}
td code {overflow-wrap:anywhere}
</style>
