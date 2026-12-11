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
import {type Task} from './task-experience'
import ResourceBoard from './ResourceBoard.vue'
import './node-telemetry.css'
type Node={primary?:boolean,source_hardware?:{gpu_model?:string,gpus?:any[]},modelinfer_source?:{fresh:boolean,node:{busy?:boolean,hostname?:string,address?:string,profile?:string,host_resources?:{observed_at?:string}}},display_name?:string,management_enabled?:boolean,health_state?:string,vos_applications?:{fresh:boolean,data:{app_id:string,installed_app_id:string,state:string}[]},executors?:{id:string}[],managed?:boolean,vos_node?:{display_name?:string,role?:string},vos_metrics?:{fresh:boolean,observed_at:string,data:{device_name?:string,hostname?:string,cpu_used_percent?:number,memory_used_mib?:number,memory_total_mib?:number}},id:string,capacities:{cpu_millicores:number,memory_mib:number,gpu_slots:number},draining:boolean,heartbeat:string|null,report:{observed_at?:string,executor_health?:Record<string,{healthy:boolean,observed_at:string}>,arch?:string,memory_available_mib?:number,memory_total_mib?:number,cpu_used_percent?:number,gpus?:{utilization_percent?:number,total_mib:number,free_mib:number}[]}}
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
const page=ref(pages.includes(initialPage)?initialPage:'overview'),docMode=ref('gateway'),connected=ref(false),busy=ref(false),error=ref(''),tasks=ref<Task[]>([]),nodes=ref<Node[]>([]),reservations=ref<Reservation[]>([]),selected=ref<Task|null>(null),deleting=ref<string>(),copied=ref(false)
const taskPages=ref(1),taskCursor=ref<string|null>(null)
const resourceBoard=ref<InstanceType<typeof ResourceBoard>>()
const active=computed(()=>tasks.value.filter(task=>['assigned','running','cancelling','recovering'].includes(task.status)).length)
const queued=computed(()=>tasks.value.filter(task=>['queued','retry_wait'].includes(task.status)).length)
const basePath=new URL('./',location.href.split('#')[0]).pathname
const apiBase=apiBases(location.pathname).scheduler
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
function cancelDemo(task:Task){
 updateTask({...task,status:'cancelled',can_retry:false})
 reservations.value=reservations.value.filter(item=>item.task_id!==task.task_id)
}
function retryDemo(task:Task){
 updateTask({...task,status:'queued',can_retry:false,node_id:null,progress:{}})
}
function removeTask(id:string){
 tasks.value=tasks.value.filter(item=>item.task_id!==id)
 if(selected.value?.task_id===id)selected.value=null
 deleting.value=undefined
}
function drainDemo(node:{id:string}){
 nodes.value=nodes.value.map(item=>item.id===node.id?{...item,draining:!item.draining}:item)
}
function resourceError(failure:{code?:string,message?:string,request_id?:string,session_error?:boolean}){
 if(failure.session_error){recordDiagnostic('AUTH_REQUEST_REJECTED','scheduler_request');return}
 errorRequestId.value=failure.request_id||''
 error.value=failure.code&&errors[failure.code]?failure.code:failure.message||failure.code||''
}
function nodeName(id:string){
 const node=nodes.value.find(n=>n.id===id)
 const name=nodeIdentity(node).name
 return node?.primary ? [name,t('主节点（本机）')].filter(Boolean).join(' · ') : name||(demo.value?id:t('未命名设备'))
}
function nodeHealth(node:Node){return node.health_state||(node.managed===false?'observing':node.draining?'draining':demo.value?'ready':'unavailable')}
async function copy(value:string){try{await navigator.clipboard.writeText(value);copied.value=true;setTimeout(()=>copied.value=false,1500)}catch{error.value='COPY_UNAVAILABLE'}}
async function tryDiscovery(){try{discoveryResult.value=await (await fetch(apiBase+'discovery')).json()}catch(e){showError(e)}}
function syncPage(){
 if(vosPage)return
 const next=entryPage(location.hash.slice(1))||'overview'
 if(pages.includes(next)&&(!nodeViewerOnly.value||!['inference','image-hub'].includes(next)))page.value=next
}
window.addEventListener('hashchange',syncPage)
watch(page,value=>{if(value!=='model-hub')targetService.value='';if(!vosPage&&(location.hash.slice(1)||'overview')!==value)location.hash=value;selected.value=null;deleting.value=undefined;void nextTick(()=>window.scrollTo(0,0))})
watch(locale,()=>{document.title=`V-Scheduler · ${t('模型路由与资源调度')}`},{immediate:true})
let timer:ReturnType<typeof setInterval>
onMounted(()=>{
 void connect();void loadSpec()
 window.addEventListener('focus',resumeWorkspace)
 window.addEventListener('online',resumeWorkspace)
 document.addEventListener('visibilitychange',resumeWorkspace)
 timer=setInterval(()=>{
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
   <RemoteOllamaNodes v-if="page==='nodes'&&connected&&!nodeViewerOnly&&!demo&&nodeTab==='ollama'" :request="api" :t="t" :model-hub-target="modelHubDeploymentTarget" :locale="locale" @return-to-node="nodeTab='nodes'" @models="openPage('models')" @api="openPage('api');docMode='scheduler';operationKey='GET /ollama-nodes'"/>
   <ApplicationBackends v-if="page==='nodes'&&connected&&!nodeViewerOnly&&!demo&&nodeTab==='backends'" :request="api" :t="t" :locale="locale"
     @api="page='api';docMode='scheduler';operationKey='POST /backend-deployments'"/>
   <ManagedComputeNodes v-if="page==='nodes'&&connected" v-show="nodeViewerOnly||demo||nodeTab==='nodes'" :visible="nodeViewerOnly||demo||nodeTab==='nodes'" :request="api" :locale="locale" @deploy="openModelHubDeployment"/>
   <NodeManagement v-if="page==='nodes'&&connected&&!nodeViewerOnly&&(demo||nodeTab==='nodes')" :request="api" :nodes="nodes" :t="t" :locale="locale" @refresh="refresh" @select="openPage($event)"/>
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
   <ResourceBoard v-if="page==='resources'" ref="resourceBoard" :request="api" :t="t" :locale="locale"
     :tasks="tasks" :nodes="nodes" :reservations="reservations" :connected="connected" :demo="demo" :busy="busy"
     :setup-error="!!setupError" :selected="selected?.task_id" :delete-task="deleting" :cursor="taskCursor"
     @connect="connect(true)" @logout="logout" @nodes="page='nodes'" @refresh="refresh" @more="loadMoreTasks"
     @detail="selected=$event" @cancel="cancelDemo" @retry="retryDemo" @drain="drainDemo"
     @remove-task="removeTask" @task-updated="updateTask" @close-confirm="deleting=undefined" @error="resourceError">
    <SchedulingActivity v-if="connected||demo" :request="api" :connected="connected" :demo="demo" :t="t" :node-name="nodeName" :locale="locale"/>
   </ResourceBoard>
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
  <TaskDetails v-if="selected" :key="selected.task_id" :task="selected" :action-busy="resourceBoard?.pendingTask(selected.task_id)??false" :request="api" :demo="demo" :nodes="nodes" :t="t" :locale="locale"
    @close="selected=null" @cancel="resourceBoard?.action({type:'cancel',value:$event.task_id})"
    @retry="resourceBoard?.action({type:'retry',value:$event.task_id})" @delete="deleting=$event.task_id"/>

 </div>
</template>

<style scoped>
.shell.vos-page{display:block}.vos-return{margin-bottom:16px}
@media (min-width: 541px) {
  .shell > aside { overflow-y: auto; overscroll-behavior-y: contain; }
}
.unified-summary{display:flex;align-items:center;gap:12px;flex-wrap:wrap;padding:16px;margin-bottom:20px}.unified-summary>span{margin-left:auto;color:#64748b;font-size:12px}
</style>

<style scoped>
.overview-entry{margin-bottom:24px;padding:24px;border:1px solid #dce6e9;border-radius:16px;background:#fff}.overview-entry-tabs{display:flex;align-items:center;gap:16px;flex-wrap:wrap}.overview-entry-tabs>span{font-size:16px;font-weight:600;color:#435669}.configure-models{display:flex;align-items:center;gap:12px;padding:12px 16px;font-size:16px;border-radius:8px;background:#087e8b;color:#fff}.overview-entry p{font-size:14px;line-height:20px;color:#64748b;margin:16px 0 0}.advanced-nav{margin:8px 12px}.advanced-nav summary{cursor:pointer;padding:12px 16px;color:#a9bacb;font-size:14px}.advanced-nav button{width:100%;padding-left:24px}.advanced-nav summary:focus-visible{outline:2px solid #21beb8;outline-offset:2px;border-radius:8px}.configure-models:hover{background:#076c77}.configure-models:active{transform:translateY(1px)}.configure-models:focus-visible{outline:3px solid #58b8c0;outline-offset:4px}@media(max-width:700px){.overview-entry{padding:16px}aside nav{flex-wrap:wrap}.advanced-nav{margin:0}.advanced-nav[open]{flex-basis:100%}.overview-entry-tabs>span{flex:1}}
</style>
