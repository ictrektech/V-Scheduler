<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,recordDiagnostic} from './diagnostics.js'
import {isTemporaryReadFailure} from './http-client.js'
import {mountRustView} from './rust-view'

const props=defineProps<{
 request:(path:string,body?:unknown,method?:string)=>Promise<unknown>
 locale:string
 visible?:boolean
}>()
const emit=defineEmits<{deploy:[node:{id:string,name:string}]}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'managed_nodes',{
  request:props.request,translate:key=>key,pollMs:2500,
  context:()=>({visible:props.visible!==false,locale:props.locale,now:Date.now()}),
  errorFlags:error=>({session_error:isSessionError(error),temporary:isTemporaryReadFailure(error)}),
  notify(name,value){
   if(name==='session')recordDiagnostic('AUTH_REQUEST_REJECTED','managed_nodes')
   else if(name==='deploy')emit('deploy',value as {id:string,name:string})
  },
  failed:()=>{failed.value=true},
 })
})
watch(()=>[props.locale,props.visible],()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <div class="managed-node-view">
  <p v-if="failed" role="alert">{{locale.startsWith('zh')?'无法加载 SSH 节点管理。':'Could not load SSH node management.'}}</p>
  <div ref="host"/>
 </div>
</template>

<style scoped>
.managed-node-view :deep(.compute-nodes) { margin-bottom: 20px; }
.managed-node-view :deep(.node-form) { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(100%, 215px),1fr)); gap: 12px; padding: 14px 0; }
.managed-node-view :deep(.node-form label) { display: grid; align-content: start; gap: 6px; }
.managed-node-view :deep(.node-form input), .managed-node-view :deep(.node-form textarea), .managed-node-view :deep(.node-form select) { width: 100%; }
.managed-node-view :deep(.node-actions) { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
.managed-node-view :deep(.compute-node) { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 12px; padding: 12px 0; border-top: 1px solid #e6edf3; }
.managed-node-view :deep(.compute-node small) { display: block; margin-top: 3px; }
</style>
