<script setup lang="ts">
import {computed,onBeforeUnmount,onMounted,ref,watch} from 'vue'
import {mountRustView} from './rust-view'
import EmbeddedImageHub from './EmbeddedImageHub.vue'
import EmbeddedInferenceView from './EmbeddedInferenceView.vue'
import {isRuntimeAuthError} from './vos-auth'

const props=defineProps<{
 kind:'inference'|'image-hub'
 images?:boolean
 sessionRecovering?:boolean
 locale:string
 request:(path:string)=>Promise<unknown>
 t:(value:string)=>string
}>()
const emit=defineEmits<{weights:[];nodes:[];images:[];runtime:[]}>()
type RuntimeState={health:'loading'|'ready'|'session'|'unavailable',started:boolean,route:string}
const host=ref<HTMLElement>()
const registry=ref<InstanceType<typeof EmbeddedImageHub>>()
const inference=ref<InstanceType<typeof EmbeddedInferenceView>>()
const state=ref<RuntimeState>()
const failed=ref(false)
const requestedRoute=()=>new URLSearchParams(location.search).get('view')||''
let view:ReturnType<typeof mountRustView>|undefined
function rustOperation(route?:string){
 if(route==='/settings')return 'inference_settings'
 if(route==='/cards')return 'inference_cards'
 if(route==='/plaza')return 'inference_plaza'
 if(route?.startsWith('/runs/'))return 'inference_detail'
 if(route==='/nodes'||route?.startsWith('/nodes/'))return 'inference_nodes'
 return 'inference_deployments'
}
const inferenceId=computed(()=>{
 const route=state.value?.route
 const prefix=route?.startsWith('/runs/')?'/runs/':route?.startsWith('/nodes/')?'/nodes/':''
 if(!route||!prefix)return undefined
 try{return decodeURIComponent(route.slice(prefix.length))}catch{return undefined}
})
const inferenceOperation=computed(()=>rustOperation(state.value?.route))
async function request(path:string){
 try{return await props.request(path)}
 catch(error){
  if(isRuntimeAuthError(error))throw {session:true}
  throw error
 }
}
function notify(name:string,value:unknown){
 switch(name){
  case 'nodes':emit('nodes');break
  case 'images':emit('images');break
  case 'runtime':emit('runtime');break
  case 'navigate':
   if(typeof value==='string'){
    const url=new URL(location.href)
    url.searchParams.set('view',value)
    if(url.href!==location.href)history.pushState(history.state,'',url)
   }
   break
  case 'session-restored':registry.value?.refresh();inference.value?.refresh();break
 }
}
function restoreRoute(){
 if(props.kind==='inference')view?.dispatch({type:'frame-route',value:requestedRoute()})
}
function start(){
 if(!host.value)return
 view?.dispose()
 failed.value=false
 view=mountRustView(host.value,'runtime_workspace',{
  request,notify,detailErrors:true,pollMs:5000,
  translate:props.t,
  context:()=>({kind:props.kind,images:props.images,recovering:props.sessionRecovering,route:requestedRoute()}),
  receive:value=>{state.value=value as RuntimeState},
  failed:()=>{failed.value=true},
 })
}
onMounted(()=>{start();window.addEventListener('popstate',restoreRoute)})
onBeforeUnmount(()=>{view?.dispose();window.removeEventListener('popstate',restoreRoute)})
watch(()=>[props.sessionRecovering,props.images],()=>view?.dispatch({type:'context'}))
watch(()=>props.locale,()=>view?.localize())
</script>

<template>
 <section class="runtime-workspace">
  <p v-if="failed" role="alert">{{t('加载失败')}} <button class="quiet" type="button" @click="start">{{t('重试')}}</button></p>
  <div ref="host"/>
  <slot v-if="images" name="images"/>
  <EmbeddedImageHub v-if="kind==='image-hub'&&state?.started" ref="registry"
    v-show="state.health==='ready'||state.health==='session'"
    :locale="locale" :t="t" @authentication="view?.dispatch({type:'authentication'})"/>
  <EmbeddedInferenceView v-if="kind==='inference'&&state?.started" :key="inferenceOperation+inferenceId" ref="inference"
    v-show="!images&&(state.health==='ready'||state.health==='session')"
    :operation="inferenceOperation" :id="inferenceId" :locale="locale" :t="t" @authentication="view?.dispatch({type:'authentication'})"
    @navigate="view?.dispatch({type:'open',value:$event})" @weights="emit('weights')" @nodes="emit('nodes')"/>
 </section>
</template>

<style scoped>
.runtime-workspace {min-width:0}
.runtime-workspace :deep(.documentation-tabs) {margin-bottom:16px;flex-wrap:wrap}
</style>
