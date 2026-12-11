<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,userErrorMessage} from './diagnostics.js'
import {mountRustView} from './rust-view'

const props=defineProps<{
 request:(path:string,body?:unknown,method?:string)=>Promise<unknown>
 t:(text:string)=>string
 locale:string
 modelHubTarget?:{id:string,name:string}
}>()
const emit=defineEmits<{models:[];api:[];returnToNode:[]}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'remote_ollama',{
  request:props.request,translate:props.t,context:()=>({original:props.modelHubTarget}),pollMs:6500,
  errorMessage:userErrorMessage,errorFlags:error=>({session_error:isSessionError(error)}),
  notify(name){
   if(name==='api')emit('api')
   else if(name==='models')emit('models')
   else if(name==='return')emit('returnToNode')
  },
  failed:()=>{failed.value=true},
 })
})
watch(()=>props.locale,()=>view?.localize())
watch(()=>props.modelHubTarget,()=>view?.dispatch({type:'context'}))
onUnmounted(()=>view?.dispose())
</script>

<template>
 <div class="remote-ollama-view">
  <p v-if="failed" role="alert">{{t('加载失败')}}</p>
  <div ref="host"/>
 </div>
</template>

<style scoped>
.remote-ollama-view :deep(.ollama-nodes){display:grid;gap:1rem}.remote-ollama-view :deep(.toolbar),.remote-ollama-view :deep(.controls),.remote-ollama-view :deep(.row-actions){display:flex;align-items:end;flex-wrap:wrap;gap:.65rem}.remote-ollama-view :deep(.toolbar h2),.remote-ollama-view :deep(.toolbar h3){margin:0;margin-inline-end:auto}.remote-ollama-view :deep(label){display:grid;gap:.35rem}.remote-ollama-view :deep(.controls input),.remote-ollama-view :deep(.controls select){max-width:100%;min-width:10rem}.remote-ollama-view :deep(.notes),.remote-ollama-view :deep(.empty),.remote-ollama-view :deep(small){color:#607188}.remote-ollama-view :deep(small){display:block}.remote-ollama-view :deep(.failure){color:#a0232a}.remote-ollama-view :deep(.remote-node-heading){margin-top:.5rem}.remote-ollama-view :deep(.remote-node-list){display:grid;grid-template-columns:minmax(0,1fr);gap:.65rem}.remote-ollama-view :deep(.remote-node-tabs){display:flex;flex-wrap:wrap;gap:.65rem}.remote-ollama-view :deep(.remote-node-progress){display:flex;align-items:center;gap:.65rem;flex-wrap:wrap}.remote-ollama-view :deep(progress){vertical-align:middle;max-width:100%;accent-color:#087f86}.remote-ollama-view :deep(.remote-node-toggle){display:flex;align-items:center;gap:.7rem;max-width:100%;padding:.7rem .85rem;border:1px solid #d5dfec;border-radius:.6rem;background:#f6f8fb;color:inherit;text-align:start}.remote-ollama-view :deep(.remote-node-toggle:hover),.remote-ollama-view :deep(.remote-node-toggle[aria-expanded="true"]){background:#eaf0f7}.remote-ollama-view :deep(.remote-node-name){flex:1;min-width:0;overflow-wrap:anywhere}.remote-ollama-view :deep(.remote-node-status){text-align:end}.remote-ollama-view :deep(.remote-node-chevron){font-size:1.35rem;line-height:1}.remote-ollama-view :deep(.remote-node-toggle[aria-expanded="true"] .remote-node-chevron){transform:rotate(90deg)}.remote-ollama-view :deep(.remote-node-details){min-width:0;padding:.45rem 1rem 1rem;border:1px solid #d5dfec;border-radius:.6rem}.remote-ollama-view :deep(.remote-node-details .remote-node-heading){justify-content:end}.remote-ollama-view :deep(.remote-node-details .notes){margin-inline-end:auto}.remote-ollama-view :deep(.remote-node-section){overflow-x:auto;margin-top:.75rem;border-top:1px solid #d5dfec}.remote-ollama-view :deep(.remote-node-section summary){cursor:pointer;padding:.7rem 0;font-weight:600}.remote-ollama-view :deep(.remote-node-section summary small){display:inline;margin-inline-start:.4rem;font-weight:400}.remote-ollama-view :deep(.runtime){display:grid;gap:.3rem;padding:.75rem;border:1px solid #d5dfec;border-radius:.5rem}.remote-ollama-view :deep(.runtime li){margin:.25rem 0}.remote-ollama-view :deep(.runtime li button){margin-inline-start:.75rem}.remote-ollama-view :deep(code){overflow-wrap:anywhere}.remote-ollama-view :deep(.data){width:100%;text-align:left}.remote-ollama-view :deep(dialog form),.remote-ollama-view :deep(.toolbar){margin-top:.35rem}

</style>
