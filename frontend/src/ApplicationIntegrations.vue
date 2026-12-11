<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {userErrorMessage} from './diagnostics.js'
import {isTemporaryReadFailure} from './http-client.js'
import {mountRustView} from './rust-view'

const props=defineProps<{
 request:(path:string,body?:unknown,method?:string)=>Promise<unknown>
 t:(value:string)=>string
 locale:string
}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined

async function request(path:string,body?:unknown,method?:string){
 try{return await props.request(path,body,method)}
 catch(error){
  if(path==='integrations'&&isTemporaryReadFailure(error))throw new Error('')
  throw new Error(userErrorMessage(error))
 }
}
function token(){
 return Array.from(crypto.getRandomValues(new Uint8Array(32)),byte=>byte.toString(16).padStart(2,'0')).join('')
}
function notify(name:string,value:unknown){
 if(name==='start-tokens')view?.dispatch({type:'tokens',value:{target:value,key:token(),execution_token:token()}})
}
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'application_integrations',{
  request,notify,detailErrors:true,translate:props.t,pollMs:5000,
  failed:()=>{failed.value=true},
 })
})
onUnmounted(()=>view?.dispose())
watch(()=>props.locale,()=>view?.localize())
</script>
<template>
 <p v-if="failed" role="alert">{{t('加载失败')}}</p>
 <div ref="host"/>
</template>
<style scoped>:deep(.integrations){padding:24px;margin-top:20px}:deep(.integrations article){border-top:1px solid #dce4ec;margin-top:18px}:deep(.table-scroll){overflow:auto}:deep(.integrations code){overflow-wrap:anywhere}:deep(.control-backdrop){position:fixed;inset:0;z-index:150;background:#10213d66;display:grid;place-items:center;padding:20px}:deep(.control-dialog){background:#fff;max-width:620px;width:100%;padding:24px;border-radius:12px;max-height:90vh;overflow:auto}:deep(.control-dialog label){display:grid;gap:8px;margin:16px 0}:deep(.control-dialog input),:deep(.control-dialog textarea){width:100%;min-width:0}:deep(.control-dialog .section-head){margin-top:20px}</style>
