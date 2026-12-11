<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import type {Task} from './task-experience'
import {mountRustView} from './rust-view'

const props=defineProps<{
 task:Task,actionBusy:boolean,request:(path:string)=>Promise<any>,demo:boolean,
 t:(text:string)=>string,nodes:unknown[],locale:string
}>()
const emit=defineEmits<{close:[],cancel:[task:Task],retry:[task:Task],delete:[task:Task]}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
async function request(path:string){
 const value=await props.request(path)
 const entries=Array.isArray(value)?value:Array.isArray(value?.items)?value.items:[value]
 const times:Record<string,number>={}
 for(const entry of entries){
  for(const stamp of [entry?.created_at,entry?.stopped_at]){
   if(typeof stamp==='string')times[stamp]=Date.parse(stamp)
  }
 }
 return {value,times}
}
function escape(event:KeyboardEvent){if(event.key==='Escape')view?.dispatch({type:'close'})}
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'task_detail',{
  request,translate:props.t,pollMs:2500,
  context:()=>({task:props.task,nodes:props.nodes,demo:props.demo,busy:props.actionBusy,now:Date.now(),
   times:{[props.task.created_at]:Date.parse(props.task.created_at)}}),
  dateLocale:()=>props.locale,dateFormat:{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',second:'2-digit'},
  notify(name,value){
   if(name==='close')emit('close')
   else if(name==='cancel')emit('cancel',value as Task)
   else if(name==='retry')emit('retry',value as Task)
   else if(name==='delete')emit('delete',value as Task)
  },
  failed:()=>{failed.value=true},
 })
 window.addEventListener('keydown',escape)
})
watch(()=>props.task.version,()=>view?.dispatch({type:'changed'}))
watch(()=>[props.actionBusy,props.nodes,props.locale],()=>view?.localize())
onUnmounted(()=>{window.removeEventListener('keydown',escape);view?.dispose()})
</script>

<template>
 <div class="task-detail-view">
  <p v-if="failed" role="alert">{{t('加载失败')}}</p>
  <div ref="host"/>
 </div>
</template>

<style scoped>
.task-detail-view :deep(.task-details){width:520px}.task-detail-view :deep(.task-details .drawer-title h2){overflow-wrap:anywhere;min-width:0;flex:1}.task-detail-view :deep(.detail-refresh){display:block;margin-top:6px;font-size:11px;color:#73869a}.task-detail-view :deep(.detail-tabs){flex-wrap:wrap}.task-detail-view :deep(.wait-guidance){background:#f7fafc;border:1px solid #e4ebf1;border-radius:8px;padding:16px;margin:18px 0}.task-detail-view :deep(.wait-guidance h3){font-size:14px;margin:0 0 12px}.task-detail-view :deep(.wait-guidance article+article){margin-top:14px}.task-detail-view :deep(.wait-guidance strong){font-size:13px}.task-detail-view :deep(.wait-guidance p),.task-detail-view :deep(.detail-note){font-size:12px;color:#62798d;line-height:1.7}.task-detail-view :deep(.wait-guidance small){font-size:11px;color:#73869a}.task-detail-view :deep(.task-details dd){overflow-wrap:anywhere}.task-detail-view :deep(.task-timeline article){border-left:2px solid #dce8ed;padding:4px 0 18px 18px;margin-left:4px}.task-detail-view :deep(.task-timeline time){display:block;font-size:11px;color:#73869a;margin-bottom:8px}.task-detail-view :deep(.task-timeline small){font-size:11px;color:#73869a;margin-left:10px}.task-detail-view :deep(.task-timeline p){font-size:12px;line-height:1.7;overflow-wrap:anywhere}.task-detail-view :deep(.task-details pre){overflow:auto;max-height:260px;font-size:11px}.task-detail-view :deep(.detail-error){color:#a44545;font-size:12px;line-height:1.7;background:#fff5f3;padding:12px;border-radius:7px}.task-detail-view :deep(.task-details .drawer-actions){position:sticky;bottom:0;background:#fff;padding:16px 0 4px;border-top:1px solid #e4ebf1}

</style>
