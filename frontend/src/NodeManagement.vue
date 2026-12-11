<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,userErrorMessage} from './diagnostics.js'
import {isTemporaryReadFailure} from './http-client.js'
import {mountRustView} from './rust-view'
import ApplicationIntegrations from './ApplicationIntegrations.vue'

type TelemetryNode = {
 heartbeat?:string|null
 report?:{observed_at?:string,executor_health?:Record<string,{observed_at?:string}>}
 vos_metrics?:{observed_at?:string}
 modelinfer_source?:{node?:{host_resources?:{observed_at?:string}}}
}
const props=defineProps<{
 request:(path:string,body?:unknown,method?:string)=>Promise<unknown>
 nodes:TelemetryNode[]
 t:(value:string)=>string
 locale:string
}>()
const emit=defineEmits<{refresh:[];select:[page:'inference']}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
function context(){
 const stamps=new Set<string>()
 for(const node of props.nodes){
  for(const stamp of [node.heartbeat,node.report?.observed_at,node.vos_metrics?.observed_at,
   node.modelinfer_source?.node?.host_resources?.observed_at,
   ...Object.values(node.report?.executor_health??{}).map(probe=>probe.observed_at)]){
   if(stamp)stamps.add(stamp)
  }
 }
 return {nodes:props.nodes,now:Date.now(),
  timestamps:Object.fromEntries(Array.from(stamps,stamp=>[stamp,Date.parse(stamp)])),
  times:Object.fromEntries(Array.from(stamps,stamp=>[stamp,new Date(stamp).toLocaleString()])),
 }
}
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'node_management',{
  request:props.request,translate:props.t,context,pollMs:5000,dateLocale:()=>props.locale,
  errorMessage:userErrorMessage,errorFlags:error=>({session_error:isSessionError(error),temporary:isTemporaryReadFailure(error)}),
  notify(name){if(name==='refresh')emit('refresh');else if(name==='inference')emit('select','inference')},
  failed:()=>{failed.value=true},
 })
})
watch(()=>props.nodes,()=>view?.dispatch({type:'context'}))
watch(()=>props.locale,()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <ApplicationIntegrations :request="request" :t="t" :locale="locale"/>
 <div class="controller-node-view">
  <p v-if="failed" role="alert">{{t('加载失败')}}</p>
  <div ref="host"/>
 </div>
</template>

<style scoped>
.controller-node-view :deep(.discovery-notice){padding:14px 18px;border:1px solid #e9d7ae;background:#fff9eb;color:#7b6338;border-radius:8px;line-height:1.8;margin-bottom:20px}.controller-node-view :deep(.placement-entry){border:1px solid #dde8ee;background:#fafcfd;border-radius:8px;padding:12px 16px;margin:12px 0}.controller-node-view :deep(.source-ready){border-color:#b7dcd5;background:#f0faf7;color:#386d65}.controller-node-view :deep(.discovered-node){padding:16px 0;border-top:1px solid #e6edf3;margin-top:12px}.controller-node-view :deep(.discovered-node-heading){display:flex;align-items:center;gap:18px;flex-wrap:wrap}.controller-node-view :deep(.discovered-node-heading>div){min-width:120px}.controller-node-view :deep(.discovered-node-heading>p){flex:1}.controller-node-view :deep(.discovered-node-heading small){display:block;margin-top:5px;color:#657b94}.controller-node-view :deep(.management-intro){padding:23px;display:flex;justify-content:space-between;align-items:center;gap:20px}.controller-node-view :deep(.management-intro h2){margin:0 0 9px}.controller-node-view :deep(.management-intro p),.controller-node-view :deep(.section-head p),.controller-node-view :deep(.discovered-nodes p),.controller-node-view :deep(.enrollment-list p){color:#657b94;font-size:13px;line-height:1.7;margin:4px 0}.controller-node-view :deep(.management-tabs){display:flex;gap:8px;align-items:center;margin:22px 0}.controller-node-view :deep(.management-tabs>button){background:transparent;color:#526d88;border:1px solid transparent}.controller-node-view :deep(.management-tabs>button.current){color:#087f8a;background:#e6f4f3;border-color:#bcdeda}.controller-node-view :deep(.management-tabs>button:last-child){margin-left:auto}.controller-node-view :deep(.pending-count){background:#fff0cf;border-radius:12px;padding:2px 7px;color:#92620b;font-size:11px}.controller-node-view :deep(.management-actions){display:flex;gap:8px;flex-wrap:wrap;min-width:200px}.controller-node-view :deep(.node-management td small){display:block;margin-top:6px;color:#70859b;overflow-wrap:anywhere}.controller-node-view :deep(.node-management td strong){font-size:13px}.controller-node-view :deep(.discovered-nodes),.controller-node-view :deep(.enrollment-list){margin-top:24px;padding-top:18px;border-top:1px solid #e6edf3}.controller-node-view :deep(.enrollment-list>div){display:flex;align-items:center;gap:18px;padding:12px 0;flex-wrap:wrap}.controller-node-view :deep(.enrollment-list>div>strong){min-width:120px}.controller-node-view :deep(.enrollment-list>div>span){flex:1;color:#70849b;font-size:12px}.controller-node-view :deep(.management-backdrop){position:fixed;inset:0;background:#10213d69;z-index:50;display:grid;place-items:center;padding:24px}.controller-node-view :deep(.management-dialog){position:relative;background:#fff;border:1px solid #dce6ed;border-radius:12px;box-shadow:0 24px 80px #10213d33;padding:30px;width:min(680px,100%);max-height:calc(100dvh - 48px);overflow:auto}.controller-node-view :deep(.management-dialog h2){margin:0 45px 16px 0;font-size:20px}.controller-node-view :deep(.management-dialog h3){font-size:13px;margin:20px 0 12px}.controller-node-view :deep(.management-dialog p){color:#60768e;line-height:1.8}.controller-node-view :deep(.dialog-close){position:absolute;right:18px;top:18px}.controller-node-view :deep(.management-dialog label){display:flex;flex-direction:column;gap:8px;color:#435d77;font-size:12px;margin:13px 0}.controller-node-view :deep(.management-dialog input),.controller-node-view :deep(.management-dialog select),.controller-node-view :deep(.management-dialog textarea){border:1px solid #cbd9e5;border-radius:6px;padding:10px;background:#fff;color:#17344e;min-width:0;width:100%}.controller-node-view :deep(.management-dialog input:read-only){background:#f3f6fa;color:#657b94}.controller-node-view :deep(.management-dialog select[multiple]){min-height:90px}.controller-node-view :deep(.budget-grid){display:grid;grid-template-columns:1fr 1fr;gap:0 20px}.controller-node-view :deep(.budget-group){border-top:1px solid #e5edf3;margin-top:20px}.controller-node-view :deep(.dialog-actions){display:flex;justify-content:flex-end;gap:10px;flex-wrap:wrap;border-top:1px solid #e5edf3;margin-top:24px;padding-top:18px}.controller-node-view :deep(.management-dialog .form-note){font-size:12px}.controller-node-view :deep(.management-dialog pre){background:#f3f7fa;border:1px solid #dce6ed;border-radius:8px;overflow:auto;max-height:300px;padding:18px;font-size:12px;line-height:1.7}.controller-node-view :deep(.management-dialog>code){display:block;overflow-wrap:anywhere;font-size:12px}.controller-node-view :deep(.secret-warning){background:#fff6e3;border:1px solid #f0d9a3;border-radius:7px;padding:12px;color:#7d622f!important}@media(max-width:720px){.controller-node-view :deep(.management-intro){align-items:flex-start;flex-direction:column}.controller-node-view :deep(.management-tabs){gap:3px;flex-wrap:wrap}.controller-node-view :deep(.management-tabs>button){padding:9px}.controller-node-view :deep(.management-backdrop){padding:12px}.controller-node-view :deep(.management-dialog){padding:22px;max-height:calc(100dvh - 24px)}.controller-node-view :deep(.budget-grid){grid-template-columns:1fr}.controller-node-view :deep(.management-actions){min-width:150px}}

</style>
