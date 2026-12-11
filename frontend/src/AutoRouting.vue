<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {userErrorMessage} from './diagnostics.js'
import {gatewayRequest} from './gateway-client'
import {apiBases,authenticatedFetch,jsonResponse} from './http-client.js'
import {getVOSBearerToken,clearCachedVOSBearerToken} from './vos-auth'
import {mountRustView} from './rust-view'

const props=defineProps<{t:(text:string)=>string,locale:string}>()
const host=ref<HTMLElement>()
const failed=ref(false)
const auth={token:async()=>await getVOSBearerToken()||localStorage.getItem('v-router-key')||null,
 clearToken:clearCachedVOSBearerToken}
type Run={actual:boolean,stream:boolean,path:string,headers:Record<string,string>,body:unknown}
let view:ReturnType<typeof mountRustView>|undefined
let abort:AbortController|undefined

async function request(path:string,body?:unknown,method?:string){
 try{return await gatewayRequest(path,body,method)}
 catch(error){throw new Error(userErrorMessage(error))}
}
async function run(spec:Run){
 abort=new AbortController()
 const request=abort
 try{
  const base=apiBases(location.pathname).gateway
  const response=await authenticatedFetch(base+spec.path,{method:'POST',headers:spec.headers,
   body:JSON.stringify(spec.body),signal:request.signal},auth)
  if(!response.ok)await jsonResponse(response)
  if(!spec.actual){
   view?.dispatch({type:'decision',value:await jsonResponse(response)})
   return
  }
  view?.dispatch({type:'actual-start',value:response.headers.get('x-vscheduler-auto-model')||''})
  if(spec.stream&&response.body){
   const reader=response.body.getReader()
   const decoder=new TextDecoder()
   try{
    for(;;){
     const next=await reader.read()
     if(next.done)break
     view?.dispatch({type:'actual-fragment',value:decoder.decode(next.value,{stream:true})})
    }
    view?.dispatch({type:'actual-fragment',value:decoder.decode()})
   }finally{reader.releaseLock()}
  }else{
   view?.dispatch({type:'actual-fragment',value:JSON.stringify(await jsonResponse(response),null,2)})
  }
 }catch(error){
  view?.dispatch({type:'run-failed',value:userErrorMessage(error)})
 }finally{
  if(abort===request){
   abort=undefined
   view?.dispatch({type:'run-end'})
  }
 }
}
function notify(name:string,value:unknown){
 if(name==='abort')abort?.abort()
 if(name==='model-key')window.dispatchEvent(new CustomEvent('vscheduler:model-key',{detail:value}))
 if(name==='run')void run(value as Run)
}
function start(){
 if(!host.value)return
 view?.dispose()
 failed.value=false
 view=mountRustView(host.value,'auto_routing',{request,notify,detailErrors:true,translate:props.t,
  failed:()=>{failed.value=true}})
}
onMounted(start)
onUnmounted(()=>{view?.dispose();abort?.abort()})
watch(()=>props.locale,()=>view?.localize())
</script>
<template>
 <p v-if="failed" class="error" role="alert">{{t('加载失败')}} <button class="quiet" type="button" @click="start">{{t('重试')}}</button></p>
 <div ref="host"/>
</template>
<style scoped>:deep(.auto-routing){display:grid;grid-template-columns:minmax(0,1fr);min-width:0;gap:20px}:deep(.auto-section){padding:24px;min-width:0}:deep(.auto-section h2){margin:0 0 12px}:deep(.auto-section p){color:#64748b;line-height:1.6}:deep(.auto-settings),:deep(.profile-fields){display:flex;flex-wrap:wrap;gap:16px;margin:18px 0}:deep(.auto-routing label){display:flex;flex-direction:column;gap:7px;font-size:13px}:deep(.auto-routing .check){flex-direction:row;align-items:center}:deep(.check input){width:16px;height:16px;flex:none}:deep(.auto-routing input),:deep(.auto-routing select),:deep(.auto-routing textarea){max-width:100%;box-sizing:border-box}:deep(.profile-fields label){flex:1 1 170px;min-width:0}:deep(.profile-fields input){width:100%}:deep(.candidate-list){display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,300px),1fr));gap:10px;max-height:340px;overflow:auto;margin:16px 0}:deep(.candidate){padding:12px;border:1px solid #e2e8f0;border-radius:10px;overflow-wrap:anywhere}:deep(.candidate small){display:block;margin-top:5px;color:#64748b}:deep(.candidate-profile){border-top:1px solid #e2e8f0;padding:16px 0}:deep(.profile-title),:deep(.auto-actions){display:flex;align-items:center;gap:12px;flex-wrap:wrap}:deep(.profile-title strong){overflow-wrap:anywhere}:deep(.profile-title button){margin-left:auto}:deep(.profile-title code){font-size:11px}:deep(.auto-actions){margin-top:16px}:deep(.auto-actions span){color:#64748b;font-size:13px}:deep(.auto-routing textarea),:deep(.actual-output){width:100%;font-family:ui-monospace,monospace;font-size:13px}:deep(.actual-output){box-sizing:border-box;padding:16px;background:#f1f5f9;white-space:pre-wrap;overflow-wrap:anywhere;max-height:600px;overflow:auto}:deep(.routing-result){margin-top:24px;min-width:0}:deep(.auto-routing .table-wrap){max-width:100%;overflow-x:auto}:deep(.routing-result p){overflow-wrap:anywhere}:deep(.auto-section .section-head){align-items:flex-start}@media(max-width:600px){:deep(.auto-section){padding:16px}:deep(.auto-settings>label){width:100%}:deep(.profile-title code){width:100%;overflow-wrap:anywhere}}
</style>
