<script setup lang="ts">
import {mountDiagnosticView} from './diagnostic-view'
import {loadApiContractRenderer} from './api-contract.js'
import {isSessionError,recordDiagnostic} from './diagnostics.js'
import AboutDialog from './AboutDialog.vue'
import ApiKeysDialog from './ApiKeysDialog.vue'
import AutoRouting from './AutoRouting.vue'
import {apiBases,authenticatedFetch,isTemporaryReadFailure,jsonResponse,retryReadFetch} from './http-client.js'
import ModelHub from './ModelHub.vue'
import GatewayWorkspace from './GatewayWorkspace.vue'
import IntegrationGuide from './IntegrationGuide.vue'
import {ref,computed,onMounted,onUnmounted,watch,nextTick} from 'vue'
import Icon from './Icon.vue'
import {getVOSBearerToken,clearCachedVOSBearerToken,authorizeRemoteVos,hasRemoteVosEntry} from './vos-auth'
import logoUrl from '../../assets/icon.svg'
import TaskCard from './TaskCard.vue'
import NodeTelemetry from './NodeTelemetry.vue'
import NodeManagement from './NodeManagement.vue'
import RuntimeWorkspace from './RuntimeWorkspace.vue'
import ImageCatalog from './ImageCatalog.vue'
import ImageRegistryApiDocs from './ImageRegistryApiDocs.vue'
import ManagedComputeNodes from './ManagedComputeNodes.vue'
import ApplicationBackends from './ApplicationBackends.vue'
import RemoteOllamaNodes from './RemoteOllamaNodes.vue'
import {mountDeploymentExamples} from './deployment-examples'
import {nodeIdentity} from './node-identity'
import SchedulingActivity from './SchedulingActivity.vue'
import {createLocaleController,localeOptions,type Locale,type Preference} from './locale'
import {messages} from './messages'
import {translateAdditional} from './translations.js'
import TaskDetails from './TaskDetails.vue'
import {loadTaskRenderer,waitLabel,type Task,type TaskBoard} from './task-experience'
type Node={primary?:boolean,source_hardware?:{gpu_model?:string,gpus?:any[]},modelinfer_source?:{fresh:boolean,node:{busy?:boolean,hostname?:string,address?:string,profile?:string}},display_name?:string,management_enabled?:boolean,health_state?:string,vos_applications?:{fresh:boolean,data:{app_id:string,installed_app_id:string,state:string}[]},executors?:{id:string}[],managed?:boolean,vos_node?:{display_name?:string,role?:string},vos_metrics?:{fresh:boolean,observed_at:string,data:{device_name?:string,hostname?:string,cpu_used_percent?:number,memory_used_mib?:number,memory_total_mib?:number}},id:string,capacities:{cpu_millicores:number,memory_mib:number,gpu_slots:number},draining:boolean,heartbeat:string|null,report:{observed_at?:string,executor_health?:Record<string,{healthy:boolean,observed_at:string}>,arch?:string,memory_available_mib?:number,memory_total_mib?:number,cpu_used_percent?:number,gpus?:{utilization_percent?:number,total_mib:number,free_mib:number}[]}}
type Reservation={attempt_id:string,task_id:string,node_id:string,state:string,resources:{gpu_slots:number,memory_mib:number}}
const locale=ref<Locale>('en'),preference=ref<Preference>('auto')
const language=createLocaleController({window,document,navigator,storage:localStorage},(value, currentPreference)=>{locale.value=value;preference.value=currentPreference})
const t=(source:string)=>locale.value==='zh-CN'?source:translateAdditional('scheduler', source, locale.value) || messages[source]?.[locale.value==='zh-TW'?1:0] || source
const diagnosticHost = ref<HTMLElement | null>(null)
watch([diagnosticHost, locale], ([host, language], _, onCleanup) => {
 if (host) onCleanup(mountDiagnosticView(host, t, language))
}, {flush:'post'})
const demo=ref(false)
const appVersion=ref('')
const errorRequestId=ref('')
const setupError=ref('')
const setupMessages:Record<string,string>={
 SCHEDULER_DATABASE_RECOVERY_REQUIRED:'已配置的调度数据库或账号不存在或无法使用。请管理员恢复数据库或修正连接配置。',
 PGV_SETUP_UNAVAILABLE:'数据库初始化失败。请在诊断日志中按请求 ID 核对具体错误，处理后重试。',
 VOS_SETUP_UNAVAILABLE:"暂时无法从 VOS 确认 PGV 状态，应用会自动重试。",
 PGV_NOT_READY:"PGV 尚未安装或启动完成，应用会自动重试。",
 PGV_DATABASE_UNREACHABLE:"暂时连不上 PGV 数据库。应用会自动重试，请检查 PGV 服务和应用网络。",
 PGV_SETUP_IN_PROGRESS:"数据库正在配置，应用会自动检查进度。",
 PGV_MAINTENANCE_DATABASE_MISSING:"PGV 中找不到初始化使用的维护数据库。请由管理员核对 PGV 的数据库配置。",
 PGV_SETUP_PERMISSION_DENIED:"PGV 账号没有初始化所需权限。请由管理员核对 PGV 凭据。",
 PGV_EXISTING_DATABASE:"PGV 中已有 V-Scheduler 数据库，但当前应用缺少原来的连接配置。优先恢复原应用存储。没有备份时，可以恢复对旧数据库的访问。",
 PGV_EXISTING_DATABASE_IN_USE:"旧数据库仍有旧账号连接。请先停用旧 V-Scheduler 实例，再重试恢复。",
 TEMPORARILY_UNAVAILABLE:"V-Scheduler 正在启动，会自动重试。",

 PGV_CREDENTIAL_REQUIRED:'需要交接 PGV 的数据库凭据，请联系安装管理员。',
 VOS_ADMIN_REQUIRED:'需要使用 VOS 管理员账号完成初始化。',
}
const vosEmbedded=window.parent!==window||/\/app\/com\.ictrek\.v-scheduler(?:\/|$)/.test(location.pathname)
const pages=['overview','models','upstreams','playground','auto','api','resources','nodes','model-hub','logs','inference','images','image-hub']
const requestedPage=new URLSearchParams(location.search).get('page')||''
const entryPage=(value:string)=>value==='cluster'?'nodes':value
const vosPage=vosEmbedded&&pages.includes(entryPage(requestedPage))?entryPage(requestedPage):''
const initialPage=vosPage||entryPage(location.hash.slice(1))
const nodeTab=ref<'nodes'|'backends'|'ollama'>('nodes')
const modelHubDeploymentTarget=ref<{id:string;name:string}>()
function openModelHubDeployment(target:{id:string;name:string}) {
 modelHubDeploymentTarget.value=target
 nodeTab.value='ollama'
}
const targetService=ref('')
const page=ref(pages.includes(initialPage)?initialPage:'overview'),docMode=ref('gateway'),connected=ref(false),busy=ref(false),error=ref(''),tasks=ref<Task[]>([]),nodes=ref<Node[]>([]),reservations=ref<Reservation[]>([]),filter=ref('all'),search=ref(''),selected=ref<Task|null>(null),deleting=ref<Task|null>(null),confirmPermit=ref<Reservation|null>(null),stopEvidence=ref(''),copied=ref(false)
const pendingTasks=ref(new Set<string>())
const appFilter=ref(''),nodeFilter=ref(''),taskPages=ref(1),taskCursor=ref<string|null>(null)
const appOptions=computed(()=>[...new Set(tasks.value.map(task=>task.app_id))].sort())
const labels=computed<Record<string,string>>(()=>Object.fromEntries(Object.entries({queued:'排队中',assigned:'已预约',running:'运行中',cancelling:'取消中',recovering:'核验中',cancelled:'已取消',succeeded:'已完成',failed:'失败',retry_wait:'等待重试'}).map(([k,v])=>[k,t(v)])))
const taskRenderer=ref<Awaited<ReturnType<typeof loadTaskRenderer>>|null>(null)
const taskRendererFailed=ref(false)
const taskClock=ref(Date.now())
async function loadTaskBoard(){
 try {
  taskRenderer.value=await loadTaskRenderer()
  taskRendererFailed.value=false
 } catch {
  taskRendererFailed.value=true
 }
}
const emptyBoard:TaskBoard={shown:[],nodes:{},lanes:{}}
const board=computed(()=>taskRenderer.value?.board(tasks.value,nodes.value,{
 query:search.value,app:appFilter.value,node:nodeFilter.value,status:filter.value,
},taskClock.value)??emptyBoard)
const shown=computed(()=>board.value.shown.map(index=>tasks.value[index]))
const active=computed(()=>tasks.value.filter(task=>['assigned','running','cancelling','recovering'].includes(task.status)).length)
const queued=computed(()=>tasks.value.filter(task=>['queued','retry_wait'].includes(task.status)).length)
const basePath=new URL('./',location.href.split('#')[0]).pathname
const apiBase=apiBases(location.pathname).scheduler
const managementApiUrl=new URL(apiBase,location.origin).href
const gatewayPages=['overview','models','upstreams','playground']
const gatewayTab=computed(()=>page.value==='api'?'apidoc':page.value==='upstreams'?'models':page.value)
const gatewayVisible=computed(()=>gatewayPages.includes(page.value)||(page.value==='api'&&docMode.value==='gateway'))
const pageTitle=computed(()=>(({overview:'模型与调用',models:'模型与上游',upstreams:'模型与上游',playground:'试聊',auto:'Auto 自动选型',api:'API 文档',resources:'资源与任务',nodes:'节点管理',inference:'推理部署',images:'推理镜像','image-hub':'镜像仓库','model-hub':'权重管理',logs:'诊断日志'} as Record<string,string>)[page.value]||page.value))
const specError=ref(false),specLoading=ref(false),sessionStale=ref(false),runtimeStale=ref(false)
const signingIn = ref(false), signInFailed = ref(false)
async function signInRemotely() {
 signingIn.value = true
 signInFailed.value = false
 try {
  await authorizeRemoteVos()
  await connect(true)
 } catch {
  signInFailed.value = true
 } finally {
  signingIn.value = false
 }
}
const spec=ref<any>(null),operationKey=ref('GET /discovery'),exampleTab=ref('curl'),discoveryResult=ref<unknown>(null)
const transferOperationKey=ref('POST /backend-deployments/{id}/transfers')
const transferDocs=computed(()=>docMode.value==='weight-transfer')
const deploymentExampleHost = ref<HTMLElement | null>(null)
watch([deploymentExampleHost, locale, transferDocs], ([host, , onlyTransfer], _, onCleanup) => {
 if (host) onCleanup(mountDeploymentExamples(host, t, onlyTransfer))
}, {flush:'post'})
const operations=computed(()=>Object.entries(spec.value?.paths||{}).flatMap(([path,methods])=>Object.entries(methods as any).filter(([method])=>['get','post','put','patch','delete'].includes(method)).map(([method,op])=>({path,method,key:method.toUpperCase()+' '+path,...op as any}))))
const transferOperations=computed(()=>operations.value.filter(op=>
 /^\/backend-deployments\/\{id\}\/(model-hub|transfers|models)(?:\/|$)/.test(op.path)
 || /^\/ollama-nodes\/\{id\}\/transfers(?:\/|$)/.test(op.path)))
const visibleOperations=computed(()=>transferDocs.value?transferOperations.value:operations.value)
const operation=computed(()=>{
 const key=transferDocs.value?transferOperationKey.value:operationKey.value
 return visibleOperations.value.find(op=>op.key===key)||visibleOperations.value[0]
})
function selectOperation(key:string){
 if(transferDocs.value)transferOperationKey.value=key
 else operationKey.value=key
 discoveryResult.value=null
}
const groupFor=(path:string)=>path==='/discovery'||path==='/openapi.json'?'公开发现':path.startsWith('/tasks')||path==='/events'?'任务接口':path.startsWith('/permits')?'资源许可':path.startsWith('/ollama-nodes')?'分节点后端':path.startsWith('/backend-deploy')?'应用后端部署':path.startsWith('/workers')||path.startsWith('/attempts')?'节点与执行':'管理接口'
const groups=computed(()=>['公开发现','任务接口','资源许可','节点与执行','应用后端部署','分节点后端','管理接口'].map(name=>({name,items:visibleOperations.value.filter(op=>groupFor(op.path)===name)})).filter(group=>group.items.length))
function resolve(schema:any):any {if(!schema?.$ref)return schema||{};return schema.$ref.split('/').slice(1).reduce((obj:any,key:string)=>obj?.[key],spec.value)||{}}
const requestSchema=computed(()=>resolve(operation.value?.requestBody?.content?.['application/json']?.schema))
const fields=computed(()=>Object.entries(requestSchema.value.properties||{}).map(([name,value])=>({name,...resolve(value),required:requestSchema.value.required?.includes(name)})))
const sample=computed(()=>operation.value?.['x-example']||requestSchema.value.example||{})
const operationContract = ref('')
const operationContractError = ref(false)
watch([spec, operation, locale, page], async ([schema, endpoint, language, activePage], _, onCleanup) => {
 let current = true
 onCleanup(() => { current = false })
 operationContract.value = ''
 operationContractError.value = false
 if (activePage !== 'api' || !schema || !endpoint) return
 try {
  const renderer = await loadApiContractRenderer()
  if (current) operationContract.value = renderer.operation(schema, endpoint, language)
 } catch {
  if (current) operationContractError.value = true
 }
})
const docTitle=computed(()=>operation.value?.['x-title']?.[locale.value]||operation.value?.summary||'')
const docDescription=computed(()=>operation.value?.['x-description']?.[locale.value]||operation.value?.description||'')
const code=computed(()=>exampleTab.value==='json'?JSON.stringify(sample.value,null,2):`curl -X ${operation.value?.method.toUpperCase()||'GET'} '${location.origin}${apiBase}${(operation.value?.path||'/discovery').slice(1)}'${operation.value?.security?.length?" \\\n  -H 'Authorization: Bearer <service-access-token>'":''}${operation.value?.parameters?.some((p:any)=>p.name==='Idempotency-Key')?" \\\n  -H 'Idempotency-Key: stable-business-key'":''}${operation.value?.requestBody?" \\\n  -H 'Content-Type: application/json' \\\n  -d '"+JSON.stringify(sample.value)+"'":''}`)
function openInferenceService(id:string){targetService.value=id;page.value='model-hub'}
function selectGatewayPage(value:string){targetService.value='';page.value=value}
async function openPage(value:string){
 if(vosPage&&value===vosPage){page.value=value;return}
 const platform=window.vos_platform?.platform
 if(vosPage&&platform?.openTab){
  try{
   await platform.openTab({app:{id:'com.ictrek.v-scheduler',page:value==='overview'?'v-scheduler':value}})
   return
  }catch{ /* Keep navigation available inside the current tab. */ }
 }
 page.value=value
}
function prettyTime(value:string){return new Intl.DateTimeFormat(locale.value,{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'}).format(new Date(value))}
const errors:Record<string,string>={UNAUTHENTICATED:'未授权或令牌无效',FORBIDDEN:'权限不足',STATE_CONFLICT:'任务或资源状态不允许此操作',RETRY_NOT_ALLOWED:'任务或资源状态不允许此操作',TASK_NOT_STOPPED:'任务或资源状态不允许此操作',TEMPORARILY_UNAVAILABLE:'调度器暂不可用',WAIT_RESOURCE:'资源忙，请稍后重试',WAIT_MEMORY_HEADROOM:'可用内存不足，请卸载空闲模型或选择更小的模型配置',WAIT_RESOURCE_OR_NODE:'资源忙，请稍后重试',WAIT_STOP_CONFIRMATION:'等待停止确认'}
async function api(path:string,body?:unknown,method?:string,extra:Record<string,string>={}){
 try {
  const response=await authenticatedFetch(apiBase+path,{method:method||(body===undefined?'GET':'POST'),headers:{'Content-Type':'application/json',...extra},body:body===undefined?undefined:JSON.stringify(body)},{token:async()=>await getVOSBearerToken(),clearToken:clearCachedVOSBearerToken})
  const payload=await jsonResponse(response)
  sessionStale.value=false
  return payload?.data
 } catch (failure) {
  if(isSessionError(failure))sessionStale.value=true
  throw failure
 }
}
async function loadSpec(){
 if(specLoading.value)return
 specLoading.value=true
 try {
  const document=await jsonResponse(await retryReadFetch(apiBase+'openapi.json',{cache:'no-store'}))
  if(!document?.openapi||!document?.paths)throw new Error('Invalid OpenAPI document')
  spec.value=document;specError.value=false
 } catch {specError.value=true} finally {specLoading.value=false}
}
function resumeWorkspace(){
 if(document.visibilityState==='hidden')return
 if(!connected.value)void connect()
 else void refresh()
 if(!spec.value||specError.value)void loadSpec()
}
function showError(e:unknown){if(isSessionError(e)){recordDiagnostic("AUTH_REQUEST_REJECTED","scheduler_request");return}const failure=e as {code?:string;requestId?:string};errorRequestId.value=failure?.requestId||'';error.value=failure?.code&&errors[failure.code]?failure.code:(e instanceof Error?e.message:String(e)).replace(/^Error: /,'')}
function handleRefreshFailure(e:unknown){
 runtimeStale.value=isTemporaryReadFailure(e)
 if(isSessionError(e))sessionStale.value=true
 if(runtimeStale.value||isSessionError(e)){error.value='';errorRequestId.value=''}
 else showError(e)
}
async function refresh(){
 if(!connected.value||busy.value||nodeViewerOnly.value)return
 busy.value=true
 try{
  const taskData:Task[]=[];let cursor:string|null='0'
  for(let index=0;index<taskPages.value&&cursor!==null;index++){const data=await api(`tasks?limit=200&cursor=${cursor}`);taskData.push(...data.items);cursor=data.next_cursor}
  const [nodeData,reserved]=await Promise.all([api('nodes'),api('reservations')])
  tasks.value=[...new Map(taskData.map(task=>[task.task_id,task])).values()];taskCursor.value=cursor;nodes.value=nodeData;reservations.value=reserved;error.value='';runtimeStale.value=false
  if(selected.value)selected.value=tasks.value.find(task=>task.task_id===selected.value?.task_id)||selected.value
 }catch(e){handleRefreshFailure(e)}finally{busy.value=false}
}
async function loadMoreTasks(){if(busy.value||!taskCursor.value)return;taskPages.value++;await refresh()}
function resetFilters(){filter.value='all';search.value='';appFilter.value='';nodeFilter.value=''}
const retryableSetup = new Set(["VOS_SETUP_UNAVAILABLE","PGV_NOT_READY","PGV_DATABASE_UNREACHABLE","PGV_SETUP_IN_PROGRESS","TEMPORARILY_UNAVAILABLE"])
let nextSetupAttempt = 0
let setupDelay = 4_000
const setupRequestId = ref('')
const nodeViewerOnly=ref(false)
async function connect(manual=false, recoverExisting=false){
 if(busy.value)return
 if(manual){nextSetupAttempt=0;setupDelay=4_000;setupRequestId.value=''}
 nodeViewerOnly.value=false
 demo.value=false;error.value='';busy.value=true
 try{
  if(!await getVOSBearerToken()){if(vosEmbedded)sessionStale.value=true;return}
  const state=(await jsonResponse(await retryReadFetch(apiBase+'setup',{cache:'no-store'})))?.data
  appVersion.value=state?.version||''
  if(state?.ready===false){
   if(state.error_code){
    if(state.error_code==='SCHEDULER_DATABASE_RECOVERY_REQUIRED' || !setupError.value)
     setupError.value=state.error_code
    return
   }
   if(Date.now()<nextSetupAttempt)return
   try{
    await api('setup',recoverExisting?{recover_existing:true}:{})
    setupError.value=''
    setupRequestId.value=''
    nextSetupAttempt=Date.now()+4_000
    setupDelay=4_000
   }catch(e){
    const failure=e as {code?:string;requestId?:string}|null
    const code=failure?.code||'PGV_SETUP_UNAVAILABLE'
    setupError.value=code
    setupRequestId.value=failure?.requestId||''
    nextSetupAttempt=retryableSetup.has(code)?Date.now()+setupDelay:Number.POSITIVE_INFINITY
    setupDelay=Math.min(30_000,setupDelay*2)
   }
   return
  }
  setupError.value='';setupRequestId.value='';nextSetupAttempt=0;setupDelay=4_000;runtimeStale.value=false
  tasks.value=[];nodes.value=[];reservations.value=[];taskPages.value=1;taskCursor.value=null;connected.value=true
 }catch(e){handleRefreshFailure(e)}finally{busy.value=false}
 await refresh()
 if(error.value && vosEmbedded){
  try {
   const inventory=await api('managed-nodes')
   if(inventory?.can_manage===false){nodeViewerOnly.value=true;if(page.value!=='images')page.value='nodes';error.value='';connected.value=true}
  } catch { /* retain the existing connection error */ }
 }
 if(error.value)connected.value=false
}
function recoverDatabase(){
 if(window.confirm(t('确认旧 V-Scheduler 实例已经停用，再恢复旧数据库连接。旧库数据会保留，仅存在于原本地配置文件里的设置仍需从备份恢复。')))
  void connect(true,true)
}
function logout(){demo.value=false;connected.value=false;tasks.value=[];nodes.value=[];reservations.value=[];selected.value=null}
function updateTask(task:Task){tasks.value=tasks.value.map(current=>current.task_id===task.task_id?task:current);if(selected.value?.task_id===task.task_id)selected.value=task}
async function cancel(task:Task){
 if(pendingTasks.value.has(task.task_id))return
 if(demo.value){task.status='cancelled';task.can_retry=false;reservations.value=reservations.value.filter(r=>r.task_id!==task.task_id);return}
 pendingTasks.value.add(task.task_id)
 try{updateTask(await api(`tasks/${task.task_id}/cancel`,{}));await refresh()}catch(e){showError(e)}finally{pendingTasks.value.delete(task.task_id)}
}
async function retry(task:Task){
 if(pendingTasks.value.has(task.task_id))return
 if(demo.value){task.status='queued';task.can_retry=false;task.node_id=null;task.progress={};return}
 pendingTasks.value.add(task.task_id)
 try{updateTask(await api(`tasks/${task.task_id}/retry`,{},'POST',{'Idempotency-Key':(crypto.randomUUID?.()||Array.from(crypto.getRandomValues(new Uint8Array(16))).map(b=>b.toString(16).padStart(2,'0')).join(''))}));await refresh()}catch(e){showError(e)}finally{pendingTasks.value.delete(task.task_id)}
}
async function remove(){if(!deleting.value)return;if(demo.value){tasks.value=tasks.value.filter(t=>t.task_id!==deleting.value?.task_id);selected.value=null;deleting.value=null;return}try{await api(`tasks/${deleting.value.task_id}`,undefined,'DELETE');if(selected.value?.task_id===deleting.value.task_id)selected.value=null;deleting.value=null;await refresh()}catch(e){showError(e)}}
async function drain(node:Node){if(demo.value){node.draining=!node.draining;return}try{await api(`nodes/${node.id}/drain`,{draining:!node.draining});await refresh()}catch(e){showError(e)}}
async function confirmStop(){if(!confirmPermit.value||!stopEvidence.value.trim())return;try{await api(`permits/${confirmPermit.value.attempt_id}/confirm-stopped`,{stopped:true,evidence:stopEvidence.value});confirmPermit.value=null;stopEvidence.value='';await refresh()}catch(e){showError(e)}}
function select(task:Task){selected.value=task}
function targetNode(task:Task){return board.value.nodes[task.task_id]||'unassigned'}
function nodeName(id:string){
 const node=nodes.value.find(n=>n.id===id)
 const name=nodeIdentity(node).name
 return node?.primary ? [name,t('主节点（本机）')].filter(Boolean).join(' · ') : name||(demo.value?id:t('未命名设备'))
}
function recentTasks(id:string){return (board.value.lanes[id]?.recent??[]).map(index=>tasks.value[index])}
function laneTasks(id:string,waiting:boolean){
 const lane=board.value.lanes[id]
 return (waiting?lane?.waiting??[]:lane?.current??[]).map(index=>tasks.value[index])
}
const lanes=computed(()=>nodes.value.filter(n=>n.managed!==false).map(n=>({id:n.id,name:nodeName(n.id),draining:n.draining})).concat(Object.values(board.value.nodes).includes('unassigned')?[{id:'unassigned',name:t('待分配'),draining:false}]:[]))
function preview(){resetFilters();taskCursor.value=null;taskPages.value=1;demo.value=true;connected.value=false;error.value='';selected.value=null;filter.value='all';search.value='';const now=Date.now();nodes.value=[{id:'demo-gpu-01',managed:true,capacities:{cpu_millicores:8000,memory_mib:32768,gpu_slots:1},draining:false,heartbeat:new Date(now).toISOString(),report:{cpu_used_percent:38,memory_total_mib:32768,memory_available_mib:18432,gpus:[{total_mib:24576,free_mib:12288,utilization_percent:72}]},executors:[{id:'demo.image'}]},{id:'demo-gpu-02',managed:true,capacities:{cpu_millicores:4000,memory_mib:16384,gpu_slots:1},draining:false,heartbeat:new Date(now).toISOString(),report:{cpu_used_percent:12,memory_total_mib:16384,memory_available_mib:14336},executors:[{id:'demo.batch'}]}];tasks.value=[['000001','running','demo-gpu-01','image-studio','demo.image',0.58],['000002','queued',null,'image-studio','demo.image',0],['000003','queued',null,'image-studio','demo.image',0],['000004','queued',null,'demo-app','demo.batch',0],['000005','failed','demo-gpu-02','demo-app','demo.batch',0],['000006','succeeded','demo-gpu-01','image-studio','demo.image',1]].map(([id,status,node,app,executor,progress],index)=>({task_id:'demo-'+id,app_task_id:'sample-'+id,executor_id:executor as string,app_id:app as string,status:status as string,node_id:node as string|null,version:1,attempt_count:status==='queued'?0:1,can_retry:status==='failed',progress:{percent:progress as number},wait_reasons:[],created_at:new Date(now+index*1000).toISOString(),result:{}}));reservations.value=[{attempt_id:'demo-attempt',task_id:'demo-000001',node_id:'demo-gpu-01',state:'active',resources:{gpu_slots:1,memory_mib:8192}}]}
function used(node:Node){return reservations.value.filter(r=>r.node_id===node.id).reduce((n,r)=>n+r.resources.gpu_slots,0)}
function nodeHealth(node:Node){return node.health_state||(node.managed===false?'observing':node.draining?'draining':demo.value?'ready':'unavailable')}
const healthLabels:Record<string,string>={ready:'可调度',degraded:'降级',unavailable:'不可用',draining:'排空中',observing:'仅观察',revoked:'已撤销'}
async function copy(value:string){try{await navigator.clipboard.writeText(value);copied.value=true;setTimeout(()=>copied.value=false,1500)}catch{error.value='COPY_UNAVAILABLE'}}
async function tryDiscovery(){try{discoveryResult.value=await (await fetch(apiBase+'discovery')).json()}catch(e){showError(e)}}
function syncPage(){
 if(vosPage)return
 const next=entryPage(location.hash.slice(1))||'overview'
 if(pages.includes(next)&&(!nodeViewerOnly.value||!['inference','image-hub'].includes(next)))page.value=next
}
window.addEventListener('hashchange',syncPage)
watch(page,value=>{if(value!=='model-hub')targetService.value='';if(!vosPage&&(location.hash.slice(1)||'overview')!==value)location.hash=value;selected.value=null;void nextTick(()=>window.scrollTo(0,0))})
watch(page,value=>{if(value==='resources'&&!taskRenderer.value)void loadTaskBoard()},{immediate:true})
watch(locale,()=>{document.title=`V-Scheduler · ${t('模型路由与资源调度')}`},{immediate:true})
let timer:ReturnType<typeof setInterval>
onMounted(()=>{
 void connect();void loadSpec()
 window.addEventListener('focus',resumeWorkspace)
 window.addEventListener('online',resumeWorkspace)
 document.addEventListener('visibilitychange',resumeWorkspace)
 timer=setInterval(()=>{if(page.value==='resources')taskClock.value=Date.now()
  if(!busy.value&&!connected.value&&!demo.value)void connect();else void refresh()
  if(page.value==='api'&&specError.value&&!specLoading.value)void loadSpec()
 },4000)
})
onUnmounted(()=>{
 window.removeEventListener('focus',resumeWorkspace)
 window.removeEventListener('online',resumeWorkspace)
 document.removeEventListener('visibilitychange',resumeWorkspace)
})
onUnmounted(()=>{clearInterval(timer);language.dispose();window.removeEventListener('hashchange',syncPage)})
</script>
<template>
 <div class="shell" :class="{'vos-page':vosPage}">
  <aside v-if="!vosPage"><div class="brand"><img :src="logoUrl" alt=""><div>V-Scheduler<small>{{t('模型路由与资源调度')}}</small></div></div><nav :aria-label="t('主导航')"><button v-for="item in [{id:'overview',label:'模型与调用'},{id:'models',label:'模型与上游'},...(connected&&!demo?[nodeViewerOnly?{id:'images',label:'推理镜像'}:{id:'inference',label:'推理部署'}]:[]),{id:'playground',label:'试聊'},{id:'model-hub',label:'权重管理'},...(connected&&!nodeViewerOnly&&!demo?[{id:'image-hub',label:'镜像仓库'}]:[]),{id:'resources',label:'资源与任务'}]" :key="item.id" :class="{current:page===item.id||(item.id==='models'&&page==='upstreams')||(item.id==='inference'&&page==='images')}" @click="page=item.id"><Icon :name="item.id==='resources'?'queue':'server'"/>{{t(item.label)}}</button><details class="advanced-nav" :open="['auto','nodes','logs'].includes(page)"><summary>{{t('高级管理')}}</summary><button :class="{current:page==='auto'}" @click="page='auto'"><Icon name="server"/>{{t('Auto 自动选型')}}</button><button :class="{current:page==='nodes'}" @click="page='nodes'"><Icon name="server"/>{{t('节点管理')}}</button><button :class="{current:page==='logs'}" @click="page='logs'"><Icon name="book"/>{{t('诊断日志')}}</button></details><button :class="{current:page==='api'}" @click="page='api'"><Icon name="book"/>{{t('API 文档')}}</button></nav><div class="aside-note"><span class="connection-dot" :class="{on:connected}"></span>{{t(error==='FORBIDDEN'?'调度管理需管理员身份':demo?'演示模式':connected?'已连接':'调度未连接')}}<small>{{t('按能力分配')}}<br>{{t('确认停止后释放')}}</small><small v-if="appVersion">v{{appVersion}}</small></div></aside>
  <main>
   <header><div><h1>{{t(pageTitle)}}</h1><p v-if="page!=='inference'&&page!=='images'&&page!=='image-hub'">{{t(page==='api'?'接口标准、认证方式与可复制的请求示例。':page==='nodes'?'登记、审批与管理执行节点和服务权限。':page==='resources'?'查看执行资源、预约与排队任务。':'统一管理模型、上游和调用；本地计算经过资源准入。')}}</p></div><div class="header-actions"><label class="locale-control"><Icon name="globe"/><select v-model="preference" :aria-label="t('界面语言')" @change="language.setPreference(preference)"><option value="auto">{{t('跟随 VOS')}}</option><option v-for="(label, value) in localeOptions" :key="value" :value="value">{{label}}</option></select></label><ApiKeysDialog :t="t" :locale="locale"/><AboutDialog :t="t" :locale="locale"/></div></header>
   <div v-if="vosPage&&page!==vosPage" class="vos-return"><button class="quiet" @click="page=vosPage">{{t('返回入口页面')}}</button></div>
   <div v-if="page!=='api'&&hasRemoteVosEntry&&sessionStale" class="panel session-notice" role="status">
    <span v-if="signInFailed">{{t('登录未完成，请重试。')}}</span>
    <button class="quiet" type="button" :disabled="signingIn" @click="signInRemotely">{{t('使用 VOS 登录')}}</button>
   </div>
   <div v-else-if="page!=='api'&&(sessionStale||runtimeStale)&&!(['inference','image-hub'].includes(page)&&connected&&!nodeViewerOnly)" class="panel session-notice" role="status">
    <span>{{t(runtimeStale?'正在等待调度服务恢复，页面会自动重新连接。':'正在恢复 VOS 会话，已加载的数据仍可查看。')}}</span>
    <button class="quiet" type="button" @click="resumeWorkspace">{{t('重试连接')}}</button>
   </div>
   <div v-if="taskRendererFailed&&page==='resources'" class="error" role="alert">{{t('加载失败')}} <button class="text-button" @click="loadTaskBoard">{{t('重试')}}</button></div>
   <div v-if="error&&(page==='resources'||page==='nodes')" class="error" role="alert">{{t(errors[error]||error)}}<code v-if="errors[error]">{{error}}</code><code v-if="errorRequestId">{{errorRequestId}}</code></div>
   <div v-if="setupError" class="error" role="alert">{{locale==='zh-CN'?(setupMessages[setupError]||setupError):t(setupError)}}
    <small v-if="setupRequestId"> {{t('请求 ID')}} {{setupRequestId}}</small>
    <button v-if="setupError==='PGV_EXISTING_DATABASE'" :disabled="busy" @click="recoverDatabase">{{t('恢复旧数据库连接')}}</button>
    <button :disabled="busy" @click="connect(true)">{{t('重试连接')}}</button></div>
   <section v-if="page==='overview'" class="overview-entry" :aria-label="t('模型接入与调用')"><div class="overview-entry-tabs"><span aria-current="page">{{t('调用概览')}}</span><button class="configure-models" @click="openPage('models')"><Icon name="server"/>{{t('去配置上游模型')}}<Icon name="arrow"/></button></div><p>{{t('先连接模型来源，再试聊或接入应用。模型、上游和调度设置集中管理。')}}</p></section>
   <section v-if="page==='overview'&&connected" class="unified-summary panel"><button class="quiet" @click="openPage('resources')">{{t('就绪节点')}} {{nodes.filter(n=>nodeHealth(n)==='ready').length}} / {{nodes.length}}</button><button class="quiet" @click="openPage('resources')">{{t('正在执行')}} {{active}}</button><button class="quiet" @click="openPage('resources')">{{t('等待队列')}} {{queued}}</button><span>{{t('外部云模型不占本地资源预约')}}</span></section>
   <div v-if="page==='api'" class="documentation-tabs api-tabs"><button :class="{current:docMode==='gateway'}" @click="docMode='gateway'">{{t('模型与网关 API')}}</button><button :class="{current:docMode==='scheduler'}" :aria-pressed="docMode==='scheduler'" @click="docMode='scheduler'">{{t('调度管理 API')}}</button><button :class="{current:docMode==='model-hub'}" @click="docMode='model-hub'">{{t('模型管理 API')}}</button><button :class="{current:docMode==='image-hub'}" @click="docMode='image-hub'">{{t('镜像仓库 API')}}</button><button :class="{current:docMode==='guide'}" @click="docMode='guide'">{{t('应用接入')}}</button><button :class="{current:transferDocs}" :aria-pressed="transferDocs" @click="docMode='weight-transfer'">{{t('跨节点模型权重传输')}}</button></div>
   <AutoRouting v-if="page==='auto'" :t="t" :locale="locale"/>
   <div v-if="page==='logs'" ref="diagnosticHost"></div>
   <ModelHub v-if="page==='model-hub'" :locale="locale" :t="t" :target-service="targetService" @service-focused="targetService=''" @weight-docs="page='api';docMode='weight-transfer'"/>
   <ModelHub v-if="page==='api'&&docMode==='model-hub'" :locale="locale" :t="t" docs-only/>
   <ImageRegistryApiDocs v-if="page==='api'&&docMode==='image-hub'" :t="t" :locale="locale"/>
   <nav v-if="page==='nodes'&&connected&&!nodeViewerOnly&&!demo" class="documentation-tabs" :aria-label="t('节点管理')">
    <button :class="{current:nodeTab==='nodes'}" @click="nodeTab='nodes'">{{t('节点与权限')}}</button>
    <button :class="{current:nodeTab==='backends'}" @click="nodeTab='backends'">{{t('应用后端')}}</button>
    <button :class="{current:nodeTab==='ollama'}" @click="modelHubDeploymentTarget=undefined;nodeTab='ollama'">{{t('分节点后端')}}</button>
   </nav>
   <RemoteOllamaNodes v-if="page==='nodes'&&connected&&!nodeViewerOnly&&!demo&&nodeTab==='ollama'" :request="api" :t="t" :model-hub-target="modelHubDeploymentTarget" @return-to-node="nodeTab='nodes'" @models="openPage('models')" @api="openPage('api');docMode='scheduler';operationKey='GET /ollama-nodes'"/>
   <ApplicationBackends v-if="page==='nodes'&&connected&&!nodeViewerOnly&&!demo&&nodeTab==='backends'" :request="api" :t="t"
     @api="page='api';docMode='scheduler';operationKey='POST /backend-deployments'"/>
   <ManagedComputeNodes v-if="page==='nodes'&&connected" v-show="nodeViewerOnly||demo||nodeTab==='nodes'" :visible="nodeViewerOnly||demo||nodeTab==='nodes'" :request="api" :locale="locale" @deploy="openModelHubDeployment"/>
   <NodeManagement v-if="page==='nodes'&&connected&&!nodeViewerOnly&&(demo||nodeTab==='nodes')" :request="api" :nodes="nodes" :api-url="managementApiUrl" :t="t" :locale="locale" @refresh="refresh" @select="openPage($event)"/>
   <RuntimeWorkspace v-if="connected&&!nodeViewerOnly&&page==='image-hub'" key="image-hub"
     kind="image-hub" :session-recovering="sessionStale" :request="api" :locale="locale" :t="t"/>
   <RuntimeWorkspace v-if="connected&&!nodeViewerOnly&&(page==='inference'||page==='images')"
     key="inference" kind="inference" :images="page==='images'"
     :session-recovering="sessionStale" :request="api" :locale="locale" :t="t" @weights="page='model-hub'" @nodes="openPage('nodes')" @images="page='images'" @runtime="page='inference'">
    <template #images><ImageCatalog :locale="locale" :request="api" :t="t"/></template>
   </RuntimeWorkspace>
   <ImageCatalog v-if="connected&&nodeViewerOnly&&page==='images'" :locale="locale" :request="api" :t="t"/>
   <section v-if="(page==='nodes'||page==='inference'||page==='images'||page==='image-hub')&&!connected&&!setupError&&!runtimeStale&&!sessionStale" class="login"><h2>{{t('连接 VOS')}}</h2><button :disabled="busy" @click="connect(true)">{{t('重试连接')}}</button></section>
   <IntegrationGuide v-if="page==='api'&&docMode==='guide'" :t="t" :locale="locale"/>
   <GatewayWorkspace v-show="gatewayVisible" :tab="gatewayTab" :locale="locale" :visible="gatewayVisible" :t="t" :administrator="connected&&!demo&&nodes.length>0" :nodes="nodes" @select="selectGatewayPage" @service="openInferenceService"/>
   <template v-if="page==='resources'">
    <section v-if="!connected&&!demo&&!setupError" class="login"><div class="login-mark"><Icon name="shield"/></div><h2>{{t('连接 VOS')}}</h2><p>{{t('使用当前 VOS 管理员身份连接，首次使用自动准备 PGV 数据库。')}}</p><button :disabled="busy" @click="connect(true)">{{t('重试连接')}}</button></section>

    <div v-if="demo" class="demo-banner"><div><strong>{{t('演示模式')}}</strong><span>{{t('样例数据；操作只影响当前演示，不会执行计算或修改真实任务。')}}</span></div><button class="quiet" @click="logout">{{t('连接真实调度器')}}</button></div>
    <template v-if="connected||demo">
     <section class="summary"><div v-for="metric in [{name:'排队任务',n:queued,icon:'queue'},{name:'执行与核验',n:active,icon:'play'},{name:'纳管节点',n:nodes.filter(n=>n.managed!==false).length,icon:'server'},{name:'未释放预约',n:reservations.length,icon:'clock'}]"><span>{{t(metric.name)}}</span><div><strong>{{metric.n}}</strong><Icon :name="metric.icon"/></div><i></i></div></section>
     <section class="section panel schedule-panel"><div class="section-head"><div><h2>{{t('任务排布')}}</h2><p>{{t('按目标节点查看执行与等待顺序；确认停止后才释放资源。')}}</p></div><span>{{t('队列顺序：优先级与等待老化，同级先到先执行')}}</span></div><div class="schedule-lanes"><article v-for="lane in lanes" :key="lane.id" class="schedule-lane"><header><Icon name="server"/><strong>{{lane.name}}</strong><span>{{laneTasks(lane.id,true).length}} {{t('等待')}}</span><span v-if="lane.draining" class="status">{{t('排空中')}}</span></header><div class="lane-current"><label>{{t('正在执行')}}</label><TaskCard v-for="task in laneTasks(lane.id,false)" :key="task.task_id" :task="task" :labels="labels" :t="t" @detail="select(task)" @cancel="cancel(task)" @retry="retry(task)" @delete="deleting=task"/><p v-if="!laneTasks(lane.id,false).length" class="lane-empty">{{t('当前空闲')}}</p></div><div class="lane-queue"><label>{{t('等待队列')}}</label><TaskCard v-for="(task,index) in laneTasks(lane.id,true)" :key="task.task_id" :task="task" :position="index+1" :labels="labels" :t="t" @detail="select(task)" @cancel="cancel(task)" @retry="retry(task)" @delete="deleting=task"/><p v-if="!laneTasks(lane.id,true).length" class="lane-empty">{{t('没有等待任务')}}</p></div><div v-if="recentTasks(lane.id).length" class="lane-recent"><label>{{t('最近结束')}}</label><TaskCard v-for="task in recentTasks(lane.id)" :key="task.task_id" :task="task" :labels="labels" :t="t" @detail="select(task)" @retry="retry(task)" @delete="deleting=task"/></div></article></div><p v-if="!lanes.length" class="empty">{{t('尚无已配置节点。')}}</p></section>
     <section class="section panel"><div class="section-head"><h2>{{t('执行资源')}}</h2><button class="quiet" @click="page='nodes'">{{t('管理节点')}}</button><span>{{t('每 2.5 秒刷新')}}</span></div><div class="node-list"><article v-for="node in nodes" :key="node.id"><div><label>{{t('名称')}}</label><h3><Icon name="server"/>{{nodeName(node.id)}}</h3><small v-if="nodeIdentity(node).address || nodeIdentity(node).profile">{{[nodeIdentity(node).address,nodeIdentity(node).profile].filter(Boolean).join(' · ')}}</small></div><div><label>{{t('状态')}}</label><span class="node-state"><i :class="{online:nodeHealth(node)==='ready',degraded:nodeHealth(node)==='degraded'}"></i>{{t(healthLabels[nodeHealth(node)]||nodeHealth(node))}}</span></div><template v-if="node.managed!==false"><div><label>{{t('CPU 预算')}}</label><strong>{{node.capacities.cpu_millicores/1000}} vCPU</strong></div><div><label>{{t('内存预算')}}</label><strong>{{Math.round(node.capacities.memory_mib/1024)}} GiB</strong></div><div class="node-meter"><label>{{t('GPU 槽位')}}</label><strong>{{used(node)}} / {{node.capacities.gpu_slots}}</strong><div class="meter"><div :style="{width:`${node.capacities.gpu_slots?Math.min(100,used(node)/node.capacities.gpu_slots*100):0}%`}"></div></div></div></template><button v-if="node.managed!==false&&node.management_enabled!==false" class="quiet" @click="drain(node)">{{t(node.draining?'恢复接收':'排空节点')}}</button><div v-if="node.managed===false&&node.modelinfer_source" class="source-observation-note"><span>{{t(node.modelinfer_source.node.busy?'已有运行中的部署':'未报告运行中的部署')}}</span></div><NodeTelemetry :node="node" :demo="demo" :t="t"/></article><p v-if="!nodes.length" class="empty">{{t('尚无已配置节点。')}}</p></div></section>
     <SchedulingActivity :request="api" :connected="connected" :demo="demo" :t="t" :node-name="nodeName" :locale="locale"/>
     <section class="section panel"><div class="section-head"><h2>{{t('任务队列')}}</h2></div><div class="table-toolbar"><select v-model="filter" :aria-label="t('筛选任务状态')"><option value="all">{{t('全部状态')}}</option><option v-for="(name,value) in labels" :value="value">{{name}}</option></select><select v-model="appFilter" :aria-label="t('筛选应用')"><option value="">{{t('全部应用')}}</option><option v-for="app in appOptions" :key="app" :value="app">{{app}}</option></select><select v-model="nodeFilter" :aria-label="t('筛选节点')"><option value="">{{t('全部节点')}}</option><option v-for="lane in lanes" :key="lane.id" :value="lane.id">{{lane.name}}</option></select><label class="search"><Icon name="search"/><input v-model="search" :placeholder="t('搜索业务任务、任务 ID、应用或执行器')" :aria-label="t('搜索业务任务、任务 ID、应用或执行器')"></label><button class="quiet refresh" :disabled="busy" @click="refresh"><Icon name="refresh"/>{{t('刷新')}}</button></div><div class="table-wrap"><table><thead><tr><th>{{t('任务 / 应用')}}</th><th>{{t('状态')}}</th><th>{{t('执行节点')}}</th><th>{{t('进度')}}</th><th>{{t('创建时间')}}</th><th>{{t('操作')}}</th></tr></thead><tbody><tr v-for="task in shown" :key="task.task_id" :class="{selected:selected?.task_id===task.task_id}"><td><button class="task-link" @click="select(task)">{{task.app_task_id||task.task_id.slice(0,8)}}</button><small>{{task.app_id}}</small><small v-if="task.progress?.stage||task.progress?.message" class="task-stage">{{task.progress.stage}}<span v-if="task.progress.stage&&task.progress.message"> · </span>{{task.progress.message}}</small></td><td><span class="status" :class="task.status"><i></i>{{labels[task.status]||task.status}}</span><small v-if="['queued','retry_wait'].includes(task.status)">{{waitLabel(task.wait_reasons?.[0]||'WAIT_RESOURCE_OR_NODE',t)}}</small></td><td>{{targetNode(task)==='unassigned'?t('待分配'):nodeName(targetNode(task))}}</td><td><span>{{task.progress?.percent==null?'—':Math.round(task.progress.percent*100)+'%'}}</span><div v-if="task.progress?.percent!=null" class="meter mini"><div :style="{width:`${task.progress.percent*100}%`}"></div></div></td><td class="date">{{prettyTime(task.created_at)}}</td><td class="actions"><button v-if="['queued','retry_wait','assigned','running','recovering'].includes(task.status)" class="text-button" @click="cancel(task)">{{t('取消')}}</button><button v-if="task.can_retry" class="text-button" @click="retry(task)">{{t('重试')}}</button><button v-if="['failed','succeeded','cancelled'].includes(task.status)" class="text-button subdued" @click="deleting=task">{{t('删除')}}</button><button class="icon-button" :aria-label="t('任务详情')" @click="select(task)"><Icon name="arrow"/></button></td></tr></tbody></table><p v-if="!shown.length" class="empty">{{t('此状态下没有任务。')}}</p></div><div class="table-footer task-list-footer"><span>{{t('当前筛选任务数')}}: {{shown.length}} · {{t('已加载任务')}} {{tasks.length}} <span v-if="taskCursor">· {{t('筛选作用于已加载任务')}}</span></span><button v-if="filter!=='all'||search||appFilter||nodeFilter" class="text-button" @click="resetFilters">{{t('清除筛选')}}</button><button v-if="taskCursor" class="quiet" :disabled="busy" @click="loadMoreTasks">{{t('加载更早任务')}}</button></div></section>
     <section class="section panel"><div class="section-head"><h2>{{t('预约台账')}}</h2></div><div class="reservation-list"><div v-for="reserved in reservations" :key="reserved.attempt_id+':'+reserved.node_id"><Icon name="clock"/><div><strong>{{reserved.task_id.startsWith('permit:')?t('在线许可'):reserved.task_id.slice(0,8)}}</strong><small>{{nodeName(reserved.node_id)}} · {{reserved.resources.memory_mib}} MiB · {{reserved.resources.gpu_slots}} GPU</small></div><span class="status" :class="reserved.state==='suspect'?'recovering':'assigned'">{{reserved.state}}</span><button v-if="reserved.state==='suspect'&&reserved.task_id.startsWith('permit:')" class="quiet" @click="confirmPermit=reserved">{{t('确认该执行已停止')}}</button></div><p v-if="!reservations.length" class="empty">{{t('尚无资源预约。')}}</p></div></section>
    </template>
   </template>
   <template v-if="page==='api'&&(docMode==='scheduler'||transferDocs)">
    <div v-if="transferDocs" ref="deploymentExampleHost"></div>
    <section v-else class="api-intro"><div><Icon name="code"/><h2>V-Scheduler API <span>v1</span></h2><p>{{t('仅展示当前已实现接口；完整设计中的后续能力不在此处宣称可用。')}}</p><p>{{t('云端模型不预约本地资源；网关的本机/纳管远端 HTTP、SSE、WebSocket 和异步创建先准入。delegated 须核验任务、用户、节点及父预算；未知停止保留预约。系统保留 RAM、CPU 与显存余量，模型须批准输入和资源参数上限。')}}</p></div><a class="quiet button" :href="apiBase+'openapi.json'" target="_blank">{{t('获取 OpenAPI')}}</a></section>
    <section class="panel integration-guide"><h3>{{t('正式 host alias : 内部端口')}}</h3><p><code>http://v-scheduler:38120/api/v1</code></p><p>{{t('兼容别名')}}：<code>v-scheduler-backend:38120</code> · <code>v-scheduler-frontend:38120</code></p><p>{{t('网关代理')}}：<code>http://v-scheduler:8080/scheduler/api/v1</code></p><p>{{t('兼容')}}：<code>http://v-scheduler-gateway:8080/scheduler/api/v1</code> · <code>http://v-router:8080/scheduler/api/v1</code> · <code>http://v-router-backend:8080/scheduler/api/v1</code></p></section>
    <p v-if="specLoading&&!spec" role="status">{{t('正在加载接口文档')}}</p>
    <div v-if="specError" class="section panel" role="status">
     <span>{{t(spec?'接口文档暂时无法更新，当前显示上次读取的版本。':'接口文档暂时无法读取，正在重试。')}}</span>
     <button class="quiet" type="button" :disabled="specLoading" @click="loadSpec">{{t('重试读取')}}</button>
    </div>
    <div v-if="spec" class="api-layout"><div class="api-index"><section v-for="group in groups" :key="group.name"><h3>{{t(group.name)}}</h3><button v-for="op in group.items" :key="op.key" :class="{active:operation?.key===op.key}" @click="selectOperation(op.key)"><span class="method" :class="op.method">{{op.method.toUpperCase()}}</span><code>{{op.path}}</code></button></section></div><div class="api-content" v-if="operation"><div class="endpoint-title"><span class="method" :class="operation.method">{{operation.method.toUpperCase()}}</span><code>{{operation.path}}</code></div><h2>{{docTitle}}</h2><p>{{docDescription}}</p><section class="doc-section"><h3>{{t('认证')}}</h3><p>{{t(operation.security?.length?'使用服务身份的 Bearer token。工作节点使用独立身份，管理员令牌只用于管理操作。':'此接口公开，无需访问令牌。')}}</p><div class="auth-line"><Icon name="shield"/><code>{{operation['x-required-scope']||operation['x-role']||(operation.security?.length?'bearerAuth':'public')}}</code></div></section><section v-if="fields.length" class="doc-section"><h3>{{t('请求参数')}}</h3><table class="fields"><thead><tr><th>{{t('字段')}}</th><th>{{t('类型')}}</th><th></th></tr></thead><tbody><tr v-for="field in fields"><td><code>{{field.name}}</code></td><td>{{field.type||'object'}}</td><td><span :class="{required:field.required}">{{t(field.required?'必填':'可选')}}</span></td></tr></tbody></table></section><section class="doc-section"><div class="section-head"><h3>{{t('请求示例')}}</h3><button class="quiet small" @click="copy(code)"><Icon name="copy"/>{{t(copied?'已复制':'复制')}}</button></div><div class="code-tabs"><button :class="{active:exampleTab==='curl'}" @click="exampleTab='curl'">cURL</button><button :class="{active:exampleTab==='json'}" @click="exampleTab='json'">JSON</button></div><pre class="code-block">{{code}}</pre><p v-if="operation.parameters?.some((p:any)=>p.name==='Idempotency-Key')" class="doc-note">{{t('每个提交使用稳定的 Idempotency-Key；超时后保留原键重试。')}}</p></section><section class="doc-section"><h3>{{t('响应')}}</h3><p v-if="!transferOperations.includes(operation)&&operation.path.startsWith('/backend-deployments')">{{t('部署操作异步执行。请查询状态，实例运行后使用 endpoint。')}}</p><p v-else-if="!operation.path.startsWith('/backend-deploy')">{{t('成功受理不代表计算完成。取消受理后，须等待停止确认。')}}</p><div class="response-codes"><code v-for="(value,status) in operation.responses" :key="status">{{status}}</code></div><p v-if="operationContractError" role="status">{{t('文档加载失败')}}</p><div v-else v-html="operationContract" /><button v-if="operation.path==='/discovery'" class="quiet" @click="tryDiscovery"><Icon name="play"/>{{t('试调用发现接口')}}</button><pre v-if="discoveryResult" class="code-block">{{JSON.stringify(discoveryResult,null,2)}}</pre></section></div></div>
    <div v-if="!transferDocs&&operation?.path.startsWith('/backend-deploy')" ref="deploymentExampleHost"></div>
   </template>
  </main>
  <TaskDetails v-if="selected" :key="selected.task_id" :task="selected" :action-busy="pendingTasks.has(selected.task_id)" :request="api" :demo="demo" :labels="labels" :t="t" :node-name="nodeName" :locale="locale" @close="selected=null" @cancel="cancel" @retry="retry" @delete="deleting=$event"/>
  <div v-if="deleting||confirmPermit" class="modal-backdrop" @click.self="deleting=null;confirmPermit=null"><section class="modal" role="dialog" aria-modal="true"><Icon :name="deleting?'trash':'shield'"/><h2>{{t(deleting?'删除任务记录？':'确认该执行已停止')}}</h2><p>{{t(deleting?'任务将从列表移除。输出文件不会被删除，审计记录会保留。':'仅在核验执行端确实停止后提交。')}}</p><code>{{deleting?.task_id||confirmPermit?.attempt_id}}</code><label v-if="confirmPermit">{{t('停止证据')}}<textarea v-model="stopEvidence" rows="3"></textarea></label><div><button class="quiet" @click="deleting=null;confirmPermit=null">{{t(deleting?'保留任务':'取消')}}</button><button :disabled="!!confirmPermit&&!stopEvidence.trim()" @click="deleting?remove():confirmStop()">{{t(deleting?'确认删除':'提交停止确认')}}</button></div></section></div>
 </div>
</template>

<style scoped>
.shell.vos-page{display:block}.vos-return{margin-bottom:16px}
@media (min-width: 541px) {
  .shell > aside { overflow-y: auto; overscroll-behavior-y: contain; }
}
.table-toolbar{flex-wrap:wrap}.table-toolbar .search{flex:1;min-width:220px}.task-list-footer{display:flex;align-items:center;gap:14px;flex-wrap:wrap}.task-list-footer>span{flex:1;min-width:180px}
.unified-summary{display:flex;align-items:center;gap:12px;flex-wrap:wrap;padding:16px;margin-bottom:20px}.unified-summary>span{margin-left:auto;color:#64748b;font-size:12px}
</style>

<style scoped>
.overview-entry{margin-bottom:24px;padding:24px;border:1px solid #dce6e9;border-radius:16px;background:#fff}.overview-entry-tabs{display:flex;align-items:center;gap:16px;flex-wrap:wrap}.overview-entry-tabs>span{font-size:16px;font-weight:600;color:#435669}.configure-models{display:flex;align-items:center;gap:12px;padding:12px 16px;font-size:16px;border-radius:8px;background:#087e8b;color:#fff}.overview-entry p{font-size:14px;line-height:20px;color:#64748b;margin:16px 0 0}.advanced-nav{margin:8px 12px}.advanced-nav summary{cursor:pointer;padding:12px 16px;color:#a9bacb;font-size:14px}.advanced-nav button{width:100%;padding-left:24px}.advanced-nav summary:focus-visible{outline:2px solid #21beb8;outline-offset:2px;border-radius:8px}.configure-models:hover{background:#076c77}.configure-models:active{transform:translateY(1px)}.configure-models:focus-visible{outline:3px solid #58b8c0;outline-offset:4px}@media(max-width:700px){.overview-entry{padding:16px}aside nav{flex-wrap:wrap}.advanced-nav{margin:0}.advanced-nav[open]{flex-basis:100%}.overview-entry-tabs>span{flex:1}}
</style>
