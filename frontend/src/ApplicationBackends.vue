<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,recordDiagnostic,userErrorMessage} from './diagnostics.js'
import {isTemporaryReadFailure} from './http-client.js'
import {mountRustView} from './rust-view'

const props=defineProps<{
 request:(path:string,body?:unknown,method?:string)=>Promise<unknown>
 t:(text:string)=>string
 locale:string
}>()
const emit=defineEmits<{api:[]}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'application_backends',{
  request:props.request,translate:props.t,pollMs:4500,
  context:event=>event.type==='new'?{request_key:crypto.randomUUID?.()??
   Array.from(crypto.getRandomValues(new Uint8Array(16)),byte=>byte.toString(16).padStart(2,'0')).join('')}:undefined,
  errorMessage:userErrorMessage,errorFlags:error=>({session_error:isSessionError(error),temporary:isTemporaryReadFailure(error)}),
  notify(name){
   if(name==='api')emit('api')
   else if(name==='session')recordDiagnostic('AUTH_REQUEST_REJECTED','application_backends')
  },
  failed:()=>{failed.value=true},
 })
})
watch(()=>props.locale,()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <div class="application-backend-view">
  <p v-if="failed" role="alert">{{t('加载失败')}}</p>
  <div ref="host"/>
 </div>
</template>

<style scoped>
.application-backend-view :deep(.application-backends){display:grid;gap:18px}.application-backend-view :deep(.backend-targets){display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,215px),1fr));gap:12px}.application-backend-view :deep(.backend-targets>article){padding:12px;border:1px solid #e6edf3;border-radius:8px;min-width:0}.application-backend-view :deep(.backend-targets small),.application-backend-view :deep(.backend-records small),.application-backend-view :deep(.backend-form small){display:block;margin-top:4px;color:#586e82;overflow-wrap:anywhere}.application-backend-view :deep(.profile-tags),.application-backend-view :deep(.buttons){display:flex;align-items:center;flex-wrap:wrap;gap:8px;margin-top:6px}.application-backend-view :deep(.profile-tags code){padding:3px 7px;background:#eff5f6;border-radius:6px;color:#13616a}.application-backend-view :deep(.backend-records article){display:flex;justify-content:space-between;align-items:flex-start;gap:16px;flex-wrap:wrap;padding:12px 0;border-top:1px solid #e6edf3}.application-backend-view :deep(.backend-records article>div:first-child){min-width:0}.application-backend-view :deep(.backend-form){display:grid;gap:12px;padding:14px;margin:10px 0;border:1px solid #e6edf3;border-radius:8px}.application-backend-view :deep(.backend-form>label),.application-backend-view :deep(.backend-limits>label){display:grid;gap:5px}.application-backend-view :deep(.backend-limits){display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:12px}.application-backend-view :deep(.backend-parameters){margin-top:8px}.application-backend-view :deep(.backend-parameters pre){max-width:100%;overflow:auto}.application-backend-view :deep(.backend-form input:not([type=checkbox])),.application-backend-view :deep(.backend-form textarea),.application-backend-view :deep(.backend-form select){width:100%}.application-backend-view :deep(.backend-form fieldset){min-width:0;border:0;padding:0;margin:0}.application-backend-view :deep(.backend-form legend){margin:0 0 8px}.application-backend-view :deep(.deployment-running){color:#087866!important}

</style>
