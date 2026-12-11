<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,recordDiagnostic} from './diagnostics.js'
import InferenceQueue from './InferenceQueue.vue'
import {mountRustView} from './rust-view'

const props=defineProps<{
 request:(path:string)=>Promise<any>,connected:boolean,demo:boolean,
 t:(text:string)=>string,nodeName:(id:string)=>string,locale:string
}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
let nodes:string[]=[]
type PermitTimes = {node_id:string,created_at:string,released_at?:string,placements?:{node_id:string}[]}
async function request(path:string){
 try {
  const data=await props.request(path)
  if(path==='statistics')return data?{...data,window:{...data.window,until_ms:Date.parse(data.window.until)}}:null
  const items:PermitTimes[]=data?.items??[]
  nodes=items.flatMap(item=>[item.node_id,...(item.placements??[]).map(part=>part.node_id)])
  return {...data,items:items.map(item=>({...item,
   createdMs:Date.parse(item.created_at),releasedMs:item.released_at?Date.parse(item.released_at):null,
  }))}
 }catch(error){throw {session:isSessionError(error)}}
}
function formatLocalTimes(){
 const dates=host.value?.querySelectorAll<HTMLTimeElement>('time[data-local-ms]')
 if(!dates?.length)return
 const format=new Intl.DateTimeFormat(props.locale,{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',second:'2-digit'})
 for(const time of Array.from(dates)){
  const value=time.dataset.localMs
  time.textContent=value?format.format(Number(value)):'—'
  if(value&&!time.dateTime)time.dateTime=new Date(Number(value)).toISOString()
 }
}
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'scheduling_activity',{
  request,translate:props.t,pollMs:2500,
  context:()=>({connected:props.connected,demo:props.demo,now:Date.now(),
   names:Object.fromEntries(nodes.map(id=>[id,props.nodeName(id)]))}),
  receive:formatLocalTimes,
  notify(name,value){if(name==='expired'&&typeof value==='string')recordDiagnostic('AUTH_REQUEST_REJECTED',value)},
  failed:()=>{failed.value=true},
 })
})
watch(()=>[props.connected,props.demo,props.locale],()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <InferenceQueue :t="t" :locale="locale" :enabled="connected&&!demo"/>
 <p v-if="failed" role="alert">{{t('加载失败')}}</p>
 <div ref="host" class="scheduling-activity"/>
</template>

<style scoped>
.scheduling-activity :deep(.section-head p){margin:8px 0 0;font-size:12px;color:#73869a;line-height:1.6}
.scheduling-activity :deep(.section-head>small){font-size:11px;color:#73869a}
.scheduling-activity :deep(.activity-metrics){display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:14px}
.scheduling-activity :deep(.activity-metrics article){border:1px solid #e7edf3;background:#f8fafc;border-radius:9px;padding:16px;min-width:0}
.scheduling-activity :deep(.activity-metrics article>span){font-size:12px;color:#6b7e91;display:block}
.scheduling-activity :deep(.activity-metrics strong){font-size:15px;line-height:1.5;display:block;margin:12px 0;color:#193a50;font-variant-numeric:tabular-nums}
.scheduling-activity :deep(.activity-metrics small){font-size:11px;line-height:1.6;color:#73869a}
.scheduling-activity :deep(.activity-note){font-size:11px;color:#73869a;line-height:1.7;margin:14px 0 0}
.scheduling-activity :deep(.table-toolbar){display:flex;justify-content:space-between;gap:14px;align-items:center}
.scheduling-activity :deep(.table-toolbar small){color:#73869a;font-size:11px}
.scheduling-activity :deep(.permit-history td){font-size:12px;vertical-align:top;line-height:1.6}
.scheduling-activity :deep(.permit-history td>strong){font-size:12px;overflow-wrap:anywhere}
.scheduling-activity :deep(.permit-history td>small){display:block;font-size:11px;color:#73869a}
.scheduling-activity :deep(.permit-budget){min-width:170px}
.scheduling-activity :deep(.permit-budget span){white-space:nowrap}
.scheduling-activity :deep(.permit-history time){font-size:11px;white-space:nowrap;font-variant-numeric:tabular-nums}
.scheduling-activity :deep(.status.active){color:#147b70;background:#edf9f5}
.scheduling-activity :deep(.status.suspect){color:#966618;background:#fff7e7}
.scheduling-activity :deep(.status.released){color:#617789;background:#f1f5f8}
.scheduling-activity :deep(.permit-pages){display:flex;gap:16px;justify-content:flex-end;align-items:center;margin-top:18px}
.scheduling-activity :deep(.permit-pages span){font-size:12px;color:#73869a}
.scheduling-activity :deep(.quiet:disabled){opacity:.45;cursor:not-allowed}
@media(max-width:1050px){.scheduling-activity :deep(.activity-metrics){grid-template-columns:repeat(2,minmax(0,1fr))}}
@media(max-width:540px){.scheduling-activity :deep(.activity-metrics){grid-template-columns:minmax(0,1fr)}.scheduling-activity :deep(.section-head){flex-wrap:wrap;gap:12px}.scheduling-activity :deep(.table-toolbar){align-items:flex-start;flex-direction:column}}
</style>
