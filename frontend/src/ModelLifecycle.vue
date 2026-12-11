<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {userErrorMessage} from './diagnostics.js'
import {gatewayRequest} from './gateway-client'
import {apiBases} from './http-client.js'
import {executionLocation,lastModelTest,modelTestScope,resultLabels} from './gateway/model-test.js'
import {mountRustView} from './rust-view'

const props=defineProps<{t:(text:string)=>string,locale:string}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined

type Model = {upstream_id:string,native_model:string}
type Upstream = {id:string,source?:string,base_url?:string}
let models:Model[]=[]
let upstreams:Upstream[]=[]
let scope:string|undefined
function context(event:{type:string,ok?:boolean,value?:unknown}){
 if(event.type==='loaded'&&event.ok&&Array.isArray(event.value)){
  const [lifecycle,,sources,identity]=event.value
  models=[...(lifecycle.upstream_models??[]),...(lifecycle.items??[]).flatMap((item:{deployments?:Model[]})=>item.deployments??[])]
  upstreams=sources.upstreams??[]
  scope=modelTestScope(apiBases(window.location.pathname).gateway,identity)
 }
 const locations=Object.fromEntries(upstreams.map(source=>[source.id,executionLocation(source,window.location.hostname)]))
 const tests=Object.fromEntries(models.flatMap(({upstream_id,native_model})=>{
  const result=lastModelTest(scope,upstream_id,native_model) as {outcome:keyof typeof resultLabels,at:string,host:string}|undefined
  return result?[[JSON.stringify([upstream_id,native_model]),{
   label:resultLabels[result.outcome],time:new Date(result.at).toLocaleString(),host:result.host,
  }]]:[]
 }))
 return {locations,tests}
}
const updateTests=()=>view?.dispatch({type:'evidence'})
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'model_lifecycle',{
  request:(path,body,method)=>gatewayRequest(path,body,method),context,translate:props.t,pollMs:5000,errorMessage:userErrorMessage,
  failed:()=>{failed.value=true},
 })
 window.addEventListener('vscheduler:model-test',updateTests)
})
onUnmounted(()=>{
 view?.dispose()
 window.removeEventListener('vscheduler:model-test',updateTests)
})
watch(()=>props.locale,()=>view?.localize())
</script>

<template>
 <p v-if="failed" role="alert">{{t('加载失败')}}</p>
 <div ref="host"/>
</template>

<style scoped>
:deep(.lifecycle){padding:22px;margin-bottom:18px}
:deep(.lifecycle article){padding:15px 0;border-bottom:1px solid #e2e8f0}
:deep(.lifecycle p){font-size:13px;color:#64748b;line-height:1.7}
:deep(.lifecycle code){overflow-wrap:anywhere}
:deep(.lifecycle form){display:flex;align-items:center;gap:12px;flex-wrap:wrap}
:deep(.lifecycle input){width:90px;padding:8px;border:1px solid #d6e0eb;border-radius:8px}
</style>
