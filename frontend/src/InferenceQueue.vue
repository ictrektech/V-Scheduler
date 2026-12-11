<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,recordDiagnostic} from './diagnostics.js'
import {gatewayRequest} from './gateway-client'
import {mountRustView} from './rust-view'

const props=defineProps<{t:(text:string)=>string,locale:string,enabled:boolean}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined

async function request(path:string,body?:unknown,method?:string){
 try{return await gatewayRequest(path,body,method)}
 catch(error){
  if(isSessionError(error)){
   recordDiagnostic('AUTH_REQUEST_REJECTED','inference_queue')
   throw {session:true}
  }
  throw error
 }
}
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'inference_queue',{
  request,
  translate:props.t,
  context:()=>({enabled:props.enabled}),
  pollMs:2500,
  failed:()=>{failed.value=true},
 })
})
onUnmounted(()=>view?.dispose())
watch(()=>props.locale,()=>view?.localize())
watch(()=>props.enabled,()=>view?.refresh())
</script>
<template>
 <p v-if="failed" role="alert">{{t('加载失败')}}</p>
 <div ref="host"/>
</template>
<style scoped>:deep(p),:deep(small){font-size:12px;color:#64748b}:deep(small){display:block}:deep(td){overflow-wrap:anywhere}</style>
