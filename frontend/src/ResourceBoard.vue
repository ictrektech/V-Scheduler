<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,userErrorMessage} from './diagnostics.js'
import {mountRustView} from './rust-view'
import type {Task} from './task-experience'

type Node = {
 id:string
 heartbeat?:string|null
 report?:{observed_at?:string,executor_health?:Record<string,{observed_at?:string}>}
 vos_metrics?:{observed_at?:string}
 modelinfer_source?:{node?:{host_resources?:{observed_at?:string}}}
}
type BrowserTaskAction = {type:'retry'|'cancel'|'delete',value:string}
const props=defineProps<{
 request:(path:string,body?:unknown,method?:string,headers?:Record<string,string>)=>Promise<unknown>
 tasks:Task[],nodes:Node[],reservations:unknown[],connected:boolean,demo:boolean,busy:boolean,
 setupError:boolean,selected?:string,deleteTask?:string,cursor?:string|null,
 t:(text:string)=>string,locale:string
}>()
const emit=defineEmits<{
 connect:[],logout:[],nodes:[],refresh:[],more:[],
 detail:[task:Task],cancel:[task:Task],retry:[task:Task],
 drain:[node:Node],removeTask:[id:string],taskUpdated:[task:Task],closeConfirm:[],
 error:[error:{code?:string,message?:string,request_id?:string,session_error?:boolean}],
}>()
const pool=ref<HTMLElement>(),queue=ref<HTMLElement>(),failed=ref(false)
const filters=ref<unknown>(),pending=ref<Record<string,boolean>>()
let hardware:ReturnType<typeof mountRustView>|undefined
let tasks:ReturnType<typeof mountRustView>|undefined
function context(region:'pool'|'queue',event:{type:string}){
 const dates=new Set<string>(props.tasks.map(task=>task.created_at))
 for(const node of props.nodes){
  for(const stamp of [node.heartbeat,node.report?.observed_at,node.vos_metrics?.observed_at,
   node.modelinfer_source?.node?.host_resources?.observed_at,
   ...Object.values(node.report?.executor_health??{}).map(probe=>probe.observed_at)]){
   if(stamp)dates.add(stamp)
  }
 }
 return {
  region,tasks:props.tasks,nodes:props.nodes,reservations:props.reservations,connected:props.connected,
  demo:props.demo,busy:props.busy,setup_error:props.setupError,selected:props.selected,
  delete_task:props.deleteTask,cursor:props.cursor,now:Date.now(),filters:filters.value,pending:pending.value,
  timestamps:Object.fromEntries(Array.from(dates,stamp=>[stamp,Date.parse(stamp)])),
  times:Object.fromEntries(Array.from(dates,stamp=>[stamp,new Date(stamp).toLocaleString()])),
  request_key:event.type==='retry'?(crypto.randomUUID?.()??
   Array.from(crypto.getRandomValues(new Uint8Array(16)),byte=>byte.toString(16).padStart(2,'0')).join('')):undefined,
 }
}
function notify(name:string,value:unknown){
 switch(name){
  case 'connect':emit('connect');break
  case 'logout':emit('logout');break
  case 'nodes':emit('nodes');break
  case 'refresh':emit('refresh');break
  case 'more':emit('more');break
  case 'detail':emit('detail',value as Task);break
  case 'cancel':emit('cancel',value as Task);break
  case 'retry':emit('retry',value as Task);break
  case 'drain':emit('drain',value as Node);break
  case 'close_confirm':emit('closeConfirm');break
  case 'remove_task':emit('removeTask',String(value));break
  case 'task_updated':emit('taskUpdated',value as Task);break
  case 'task_action':tasks?.dispatch(value as BrowserTaskAction);break
  case 'error':emit('error',value as {code?:string,message?:string,request_id?:string,session_error?:boolean});break
 }
}
function mount(host:HTMLElement,region:'pool'|'queue'){
 return mountRustView(host,'resource_board',{
  request:props.request,context:event=>context(region,event),translate:props.t,notify,
  dateLocale:()=>props.locale,dateFormat:{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit'},
  errorMessage:userErrorMessage,errorFlags:error=>({session_error:isSessionError(error)}),
  receive:region==='queue'?state=>{
   const current=state as {filters:unknown,pending:Record<string,boolean>}
   if(JSON.stringify(filters.value)!==JSON.stringify(current.filters))filters.value=current.filters
   if(JSON.stringify(pending.value)!==JSON.stringify(current.pending))pending.value=current.pending
  }:undefined,
  failed:()=>{failed.value=true},
 })
}
onMounted(()=>{
 if(pool.value)hardware=mount(pool.value,'pool')
 if(queue.value)tasks=mount(queue.value,'queue')
})
watch(()=>[props.tasks,props.nodes,props.reservations,props.connected,props.demo,props.busy,
 props.setupError,props.cursor,props.selected,props.deleteTask,props.locale],()=>{
 hardware?.dispatch({type:'context'})
 tasks?.dispatch({type:'context'})
})
watch([filters,pending],()=>hardware?.dispatch({type:'context'}))
onUnmounted(()=>{hardware?.dispose();tasks?.dispose()})
defineExpose({action:(action:BrowserTaskAction)=>tasks?.dispatch(action),pendingTask:(id:string)=>pending.value?.[id]===true})
</script>

<template>
 <p v-if="failed" class="error" role="alert">{{t('加载失败')}}</p>
 <div ref="pool" class="resource-pool" />
 <slot/>
 <div ref="queue" class="resource-queue" />
</template>

<style scoped>
.resource-queue :deep(.table-toolbar){flex-wrap:wrap}
.resource-queue :deep(.table-toolbar .search){flex:1;min-width:220px}
.resource-queue :deep(.task-list-footer){display:flex;align-items:center;gap:14px;flex-wrap:wrap}
.resource-queue :deep(.task-list-footer>span){flex:1;min-width:180px}
</style>
