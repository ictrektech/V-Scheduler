<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {isSessionError,userErrorMessage} from '../diagnostics.js'
import {mountRustView} from '../rust-view'
import {request,schedulerRequest} from './client'

const props=defineProps<{t:(text:string)=>string,locale:string,enabled:boolean}>()
const emit=defineEmits<{
 tab:[tab:'pull'|'import'|'tasks'|'lifecycle']
 append:[model:{source:string,model_id:string,name:string}]
}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'model_inventory',{
  request:(path,body,method)=>path.startsWith('scheduler:')
   ?schedulerRequest(path.slice('scheduler:'.length),body,method)
   :request(path,body,method),
  translate:props.t,context:()=>({enabled:props.enabled}),
  errorMessage:userErrorMessage,errorFlags:error=>({session_error:isSessionError(error)}),
  notify(name,value){
   if(name==='tab')emit('tab',value as 'pull'|'import'|'tasks'|'lifecycle')
   if(name==='append')emit('append',value as {source:string,model_id:string,name:string})
  },
  failed:()=>{failed.value=true},
 })
})
watch(()=>props.enabled,()=>view?.refresh())
watch(()=>props.locale,()=>view?.localize())
onUnmounted(()=>view?.dispose())
</script>

<template>
 <div v-show="enabled" class="model-inventory">
  <p v-if="failed" role="alert">{{t('加载失败')}}</p>
  <div ref="host"/>
 </div>
</template>
