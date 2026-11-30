<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { isSessionError } from './diagnostics.js'

type Target = { id: string; name: string; profile?: string; app_model_hub_nfs?: boolean }
type Group = {
  node_id: string; name: string; profile: string; state: string
  placement: 'managed' | 'existing' | null; nfs_available: boolean
  last_error: string | null; can_delete_weights: boolean
  roles: { role: string; port: number | null; model_prefix: string; endpoint: string }[]
}
type Model = { model_id: string; source: 'hf' | 'ms' | 'ollama'; status: string; weight_transport?: 'ssh' | 'nfs' }
type Job = { id?: string; task_id?: string; model_id: string; state?: string; phase?: string; method?: string; bytes_total?: number; bytes_received?: number; progress?: number; error?: string; error_msg?: string }
type Runtime = { id: string; models?: { name?: string; model?: string; running?: boolean }[]; running_models?: { name?: string; model?: string }[]; error?: string }
const props=defineProps<{ request: (path: string, body?: unknown, method?: string) => Promise<any>; t: (text: string)=>string }>()
const emit=defineEmits<{ models: []; api: [] }>()
const targets=ref<Target[]>([])
const groups=ref<Group[]>([])
const weightModels=ref<Model[]>([])
const jobs=ref<Job[]>([])
const runtimes=ref<Runtime[]>([])
const target=ref('')
const chosen=ref('')
const source=ref<Model['source']>('ollama')
const transport=ref<'download'|'nfs'|'ssh'>('download')
const modelID=ref('')
const role=ref('qa')
const busy=ref(false)
const loaded=ref(false)
const message=ref('')
const failure=ref('')
const removal=ref<HTMLDialogElement>()
const removeWeights=ref(false)
let poll: ReturnType<typeof setInterval> | undefined
let requestRevision=0
let refreshing=false
const group=computed(()=>groups.value.find(item=>item.node_id===chosen.value))
const ready=computed(()=>group.value?.state==='ready' && !group.value.last_error)
const selectedTarget=computed(()=>targets.value.find(item=>item.id===target.value))
const existing=computed(()=>group.value?.placement==='existing')
const currentTargetGroup=computed(()=>groups.value.find(item=>item.node_id===target.value))
const canDeploy=(item?: Group)=>!item||item.state==='failed'||(item.state==='ready'&&!!item.last_error)
const base=(id=chosen.value)=>'ollama-nodes/'+encodeURIComponent(id)
const profiles=['amd-cpu','amd-cuda','arm-cpu','arm-cuda','jetson-orin','jetson-thor','dgx-spark']
const roleNames:Record<string,string>={qa:'对话',embedding:'向量',rerank:'重排序'}
const stateText:Record<string,string>={pending:'准备中',ready:'就绪',failed:'失败',removing:'撤销中',remove_failed:'撤销失败',queued:'排队中',running:'运行中',succeeded:'已完成',PENDING:'排队中',DOWNLOADING:'下载中',VERIFYING:'校验中',READY:'已完成',FAILED:'失败'}
const label=(value?:string)=>props.t(stateText[value||'']||value||'')
const errorText=(error:unknown)=>{
  if(isSessionError(error))return ''
  return props.t(error instanceof Error?error.message:String(error))
}
async function refresh(showErrors=false) {
  const revision=++requestRevision
  refreshing=true
  try {
    const inventory=loaded.value?null:await props.request('managed-nodes')
    const data=await props.request('ollama-nodes')
    if(revision!==requestRevision)return
    if(inventory)targets.value=(inventory.items||[]).filter((item:Target)=>profiles.includes(item.profile||''))
    groups.value=data.items||[]
    if(!groups.value.some(item=>item.node_id===chosen.value))chosen.value=groups.value[0]?.node_id||''
    if(!target.value && targets.value.length)target.value=targets.value[0].id
    loaded.value=true
    if(!ready.value){weightModels.value=[];jobs.value=[];runtimes.value=[];return}
    const scope=chosen.value
    const path=base(scope)
    const [weights,downloads,transfers,runtime]=await Promise.all([
      props.request(path+'/models?status=all'),props.request(path+'/downloads'),
      props.request(path+'/transfers'),props.request(path+'/runtime'),
    ])
    if(revision!==requestRevision||scope!==chosen.value)return
    weightModels.value=weights
    const tracked: Job[] = transfers.items || []
    const downloadKey = (id: string) => id.startsWith('ollama://') && !id.split('/').at(-1)?.includes(':') ? id + ':latest' : id
    const managed = new Set(tracked.filter(job => job.method === 'download').map(job => downloadKey(job.model_id)))
    jobs.value=[...tracked,...downloads.filter((job: Job) => !managed.has(downloadKey(job.model_id)))]
    runtimes.value=runtime.runtimes||[]
  }catch(error){if(showErrors&&revision===requestRevision)failure.value=errorText(error)}
  finally{if(revision===requestRevision)refreshing=false}
}
async function action(work:()=>Promise<void>, finished:string) {
  if(busy.value)return
  busy.value=true;failure.value='';message.value=''
  try {await work();message.value=props.t(finished);await refresh(true)}
  catch(error){failure.value=errorText(error)}
  finally{busy.value=false}
}
function deploy(){
  const id=target.value
  if(!id)return
  void action(async()=>{await props.request(base(id),{},'PUT');chosen.value=id},'部署已提交')
}
function displayRemove(){
  removeWeights.value=false
  removal.value?.showModal()
}
function remove(){
  const path=base()
  const cleanup=removeWeights.value
  removal.value?.close()
  void action(async()=>{await props.request(path+'?delete_weights='+cleanup,undefined,'DELETE')},'撤销已提交')
}
function prepare(){
  const id=modelID.value.trim()
  if(!id)return
  const path=base()
  const body={source:source.value,model_id:id,method:transport.value}
  void action(async()=>{await props.request(path+'/transfers',body,'POST')},'权重准备已提交')
}
function retryPreparation(job: Job) {
  const path = base()
  const jobSource = job.model_id.split('://', 1)[0]
  void action(async()=>{
    if (job.id) await props.request(path+'/transfers/'+encodeURIComponent(job.id)+'/retry',{},'POST')
    else await props.request(path+'/transfers',{source:jobSource,model_id:job.model_id,method:'download'},'POST')
  },'权重准备已提交')
}
function update(model:Model){
  const path=base()
  void action(async()=>{
    if(model.weight_transport)await props.request(path+'/transfers',{source:model.source,model_id:model.model_id,method:model.weight_transport},'POST')
    else await props.request(path+'/models/update?model_id='+encodeURIComponent(model.model_id),{},'POST')
  },'权重更新已提交')
}
function deleteModel(model:Model){
  if(!confirm(props.t('删除该节点的模型权重')+' '+model.model_id+'?'))return
  void action(async()=>{await props.request(base()+'/models?model_id='+encodeURIComponent(model.model_id),undefined,'DELETE')},'权重已删除')
}
function modelAction(runtimeRole:string,model:string,verb:'start'|'stop'){
  void action(async()=>{
    const result=await props.request(base()+'/runtime/'+runtimeRole+'/'+verb,{model:model.replace(/^ollama:\/\//,''),...(verb==='start'?{keep_alive:'-1m'}:{})},'POST')
    if(!result.confirmed)throw new Error('节点暂未确认模型状态，请检查运行状态后重试。')
  },verb==='start'?'模型已启动':'模型已停止')
}
function progress(job:Job){
  if(job.bytes_total)return Math.min(100,Math.round((job.bytes_received||0)/job.bytes_total*100))+'%'
  if(typeof job.progress==='number')return Math.round(job.progress*100)+'%'
  return '—'
}
function reload(){loaded.value=false;void refresh(true)}
watch(chosen,()=>{transport.value='download';weightModels.value=[];jobs.value=[];runtimes.value=[];void refresh(true)})
onMounted(()=>{void refresh(true);poll=setInterval(()=>{if(!busy.value&&!refreshing)void refresh()},6500)})
onUnmounted(()=>{requestRevision++;if(poll)clearInterval(poll)})
</script>

<template>
 <section class="panel ollama-nodes">
  <div class="toolbar">
   <h2>{{t('分节点 Ollama')}}</h2>
   <button class="quiet" type="button" @click="reload">{{t('刷新')}}</button>
   <button class="quiet" type="button" @click="emit('api')">{{t('接入 API')}}</button>
  </div>
  <form class="controls" @submit.prevent="deploy">
   <label>{{t('目标节点')}}<select v-model="target" required><option v-for="item in targets" :key="item.id" :value="item.id">{{item.name}} · {{item.profile}}</option></select></label>
   <button type="submit" :disabled="!selectedTarget||busy||!canDeploy(currentTargetGroup)">{{t('部署或接入节点后端')}}</button>
  </form>
  <p class="notes">{{t('部署启动节点后端和 Ollama 两个容器。准备权重后，可在对话、向量或重排角色上启动模型。')}}</p>
  <p v-if="message" role="status">{{message}}</p>
  <p v-if="failure" class="failure" role="alert">{{failure}}</p>
  <div v-if="groups.length" class="node-switch">
   <button v-for="item in groups" :key="item.node_id" class="quiet" :aria-pressed="chosen===item.node_id" @click="chosen=item.node_id">{{item.name}} · {{label(item.state)}}</button>
  </div>
  <p v-else-if="loaded" class="empty">{{t('尚无分节点 Ollama 部署。')}}</p>
  <template v-if="group">
   <div class="toolbar node-heading">
    <h3>{{group.name}} · {{group.profile}}</h3>
    <span>{{group.placement ? t(existing?'接入已有 V-Scheduler':'由本机部署') : label(group.state)}}</span>
    <button v-if="canDeploy(group)" class="quiet" :disabled="busy" @click="target=group.node_id;deploy()">{{t('重试部署')}}</button>
    <button class="quiet" :disabled="busy||['pending','removing'].includes(group.state)" @click="displayRemove">{{t('撤销部署')}}</button>
   </div>
   <p v-if="group.last_error" role="status">{{t(group.last_error)}}</p>
   <template v-if="ready">
    <h3>{{t('准备模型权重')}}</h3>
    <form class="controls" @submit.prevent="prepare">
     <label>{{t('方式')}}<select v-model="transport"><option value="download">{{t('目标节点直接下载')}}</option><option v-if="!existing" value="nfs" :disabled="!group.nfs_available">{{t('只读 NFS')}}</option><option v-if="!existing" value="ssh">{{t('主节点经 SSH 复制')}}</option></select></label>
     <label>{{t('来源')}}<select v-model="source"><option value="ollama">Ollama</option><option value="hf">Hugging Face</option><option value="ms">ModelScope</option></select></label>
     <label>{{t('模型 ID')}}<input v-model="modelID" required :placeholder="source==='ollama'?'name:tag':'org/repo'"></label>
     <button :disabled="busy||!modelID.trim()">{{t('准备权重')}}</button>
    </form>
    <table v-if="jobs.length" class="data"><thead><tr><th>{{t('模型 ID')}}</th><th>{{t('状态')}}</th><th>{{t('进度')}}</th><th>{{t('操作')}}</th></tr></thead>
     <tbody><tr v-for="job in jobs" :key="job.id||job.task_id"><td>{{job.model_id}}</td><td>{{label(job.phase||job.state)}}<small v-if="job.error||job.error_msg">{{t(job.error||job.error_msg||'')}}</small></td><td>{{progress(job)}}</td><td><button v-if="job.state==='failed'||job.phase==='FAILED'" class="quiet" :disabled="busy" @click="retryPreparation(job)">{{t('续传权重')}}</button></td></tr></tbody>
    </table>
    <h3>{{t('节点权重')}}</h3>
    <label>{{t('启动目标')}}<select v-model="role"><option v-for="item in group.roles" :key="item.role" :value="item.role">{{t(roleNames[item.role])}}</option></select></label>
    <table v-if="weightModels.length" class="data"><thead><tr><th>{{t('模型 ID')}}</th><th>{{t('状态')}}</th><th>{{t('操作')}}</th></tr></thead>
     <tbody><tr v-for="model in weightModels" :key="model.model_id"><td>{{model.model_id}}</td><td>{{label(model.status.toUpperCase())}}</td><td class="row-actions">
      <button v-if="model.source==='ollama'" class="quiet" :disabled="busy||model.status!=='ready'" @click="modelAction(role,model.model_id,'start')">{{t('启动模型')}}</button>
      <button class="quiet" :disabled="busy||model.status!=='ready'" @click="update(model)">{{t('更新权重')}}</button>
      <button class="quiet" :disabled="busy||model.status==='pulling'" @click="deleteModel(model)">{{t('删除权重')}}</button>
     </td></tr></tbody>
    </table>
    <p v-else class="empty">{{t('该节点尚无模型权重。')}}</p>
    <div class="toolbar node-heading"><h3>{{t('运行中的模型')}}</h3><button class="quiet" @click="emit('models')">{{t('查看模型与上游及访问 Key')}}</button></div>
    <article v-for="item in group.roles" :key="item.role" class="runtime">
     <strong>Ollama · {{t(roleNames[item.role])}}</strong><small v-if="item.port">{{t('节点固定端口')}} {{item.port}}</small>
     <code>{{item.endpoint}}</code>
     <p v-if="runtimes.find(row=>row.id===item.role)?.error">{{runtimes.find(row=>row.id===item.role)?.error}}</p>
     <ul><li v-for="model in runtimes.find(row=>row.id===item.role)?.running_models||[]" :key="model.model||model.name">
      <code>{{item.model_prefix}}/{{model.model||model.name}}</code>
      <button class="quiet" :disabled="busy" @click="modelAction(item.role,model.model||model.name||'','stop')">{{t('停止模型')}}</button>
     </li></ul>
    </article>
   </template>
  </template>
  <dialog ref="removal">
   <h3>{{t('撤销部署')}}</h3>
   <p>{{t(existing?'撤销主节点的管理接入，保留节点上已有的 V-Scheduler。':'停止并移除本次部署的服务容器。')}}</p>
   <label v-if="group?.can_delete_weights"><input v-model="removeWeights" type="checkbox"> {{t('同时删除此部署在节点上的权重副本')}}</label>
   <div class="toolbar"><button class="quiet" @click="removal?.close()">{{t('取消')}}</button><button @click="remove">{{t('撤销部署')}}</button></div>
  </dialog>
 </section>
</template>

<style scoped>
.ollama-nodes {display:grid;gap:1rem}
.toolbar,.controls,.node-switch,.row-actions {display:flex;align-items:end;flex-wrap:wrap;gap:.65rem}
.toolbar h2,.toolbar h3 {margin:0;margin-inline-end:auto}
label {display:grid;gap:.35rem}
.controls input,.controls select {max-width:100%;min-width:10rem}
.notes,.empty,small {color:#607188}
small {display:block}
.failure {color:#a0232a}
.node-heading {margin-top:.5rem}
.node-switch [aria-pressed="true"] {font-weight:700}
.runtime {display:grid;gap:.3rem;padding:.75rem;border:1px solid #d5dfec;border-radius:.5rem}
.runtime li {margin:.25rem 0}
.runtime li button {margin-inline-start:.75rem}
code {overflow-wrap:anywhere}
.data {width:100%;text-align:left}
dialog form,.toolbar {margin-top:.35rem}
</style>
