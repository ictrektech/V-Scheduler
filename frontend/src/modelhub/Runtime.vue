<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,userErrorMessage} from '../diagnostics.js'
import {gatewayRequest} from '../gateway-client'
import {mountRustView} from '../rust-view'
import {request} from './client'

const props=defineProps<{t:(text:string)=>string,locale:string,enabled:boolean,target?:string}>()
const emit=defineEmits<{focused:[]}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'model_runtime',{
  request:(path,body,method)=>path.startsWith('gateway:')
   ?gatewayRequest(path.slice('gateway:'.length),body,method)
   :request(path,body,method),
  translate:props.t,context:()=>({enabled:props.enabled,target:props.target}),pollMs:3000,
  errorMessage:userErrorMessage,errorFlags:error=>({session_error:isSessionError(error)}),
  notify(name){if(name==='focused')emit('focused')},
  failed:()=>{failed.value=true},
 })
})
watch(()=>[props.enabled,props.target],()=>view?.dispatch({type:'context'}))
watch(()=>props.locale,()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <div v-show="enabled" class="model-runtime">
  <p v-if="failed" role="alert">{{t('加载失败')}}</p>
  <div ref="host"/>
 </div>
</template>

<style scoped>
.model-runtime :deep(.preload){display:flex;align-items:center;gap:8px 12px;flex-wrap:wrap;margin:12px 0}
.model-runtime :deep(.preload label){display:inline-flex;align-items:center;gap:7px}
.model-runtime :deep(.preload p){width:100%;margin:0}
</style>
