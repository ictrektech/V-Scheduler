<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {jsonResponse,retryReadFetch} from './http-client.js'
import {mountRustView} from './rust-view'
import guide from '../../docs/model-weight-transfer.md?url'

const props=defineProps<{
 locale:string,t:(text:string)=>string,base:string,active:boolean,transfer:boolean,
 operation:string,operationEpoch:number,
}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
async function request(path:string){
 return jsonResponse(await retryReadFetch(props.base+path,{cache:'no-store'}))
}
function wake(){if(props.active)view?.dispatch({type:'poll'})}
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'scheduler_docs',{
  request,translate:props.t,pollMs:4000,
  context:()=>({active:props.active,transfer:props.transfer,base:props.base,locale:props.locale,
   origin:location.origin,guide,operation:props.operation,operation_revision:props.operationEpoch}),
  failed:()=>{failed.value=true},
 })
 window.addEventListener('online',wake)
})
watch(()=>[props.active,props.transfer,props.locale,props.operation,props.operationEpoch],()=>view?.localize())
onUnmounted(()=>{window.removeEventListener('online',wake);view?.dispose()})
</script>

<template>
 <div v-show="active" class="scheduler-docs">
  <p v-if="failed" role="alert">{{t('文档加载失败')}}</p>
  <div ref="host"/>
 </div>
</template>
