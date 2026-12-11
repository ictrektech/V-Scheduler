<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {request} from './modelhub/client'
import {mountRustView} from './rust-view'

const props=defineProps<{locale:string,t:(value:string)=>string}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined

function start(){
 if(!host.value)return
 view?.dispose()
 failed.value=false
 view=mountRustView(host.value,'integration_guide',{
  request,
  translate:props.t,
  context:()=>({host:location.hostname}),
  failed:()=>{failed.value=true},
 })
}
onMounted(start)
onUnmounted(()=>view?.dispose())
watch(()=>props.locale,()=>view?.localize())
</script>

<template>
 <p v-if="failed" class="error" role="alert">{{t('加载失败')}} <button class="quiet" type="button" @click="start">{{t('重试')}}</button></p>
 <div ref="host"/>
</template>

<style scoped>
:deep(.endpoint-table){overflow:auto}
:deep(.integration-guide){padding:24px;line-height:1.8}
:deep(.integration-guide h3){margin-top:24px}
:deep(.integration-guide table){margin:18px 0}
:deep(.integration-guide a){color:#265cc2}
:deep(.integration-guide code){overflow-wrap:anywhere}
:deep(.guide-contents ul){display:flex;flex-wrap:wrap;gap:6px;list-style:none;padding:0;margin:8px 0}
:deep(.integration-guide [id]){scroll-margin-top:24px}
</style>
