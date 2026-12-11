<script setup lang="ts">
import {onMounted,onUnmounted,ref,watch} from 'vue'
import {mountRustView} from './rust-view'

const props=defineProps<{t:(text:string)=>string,locale:string}>()
const host=ref<HTMLElement>()
const failed=ref(false)
let view:ReturnType<typeof mountRustView>|undefined
onMounted(()=>{
 if(!host.value)return
 view=mountRustView(host.value,'registry_api_docs',{
  translate:props.t,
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
<style scoped>:deep(.registry-api-docs p){margin-top:.65rem;overflow-wrap:anywhere}:deep(.registry-api-docs table){table-layout:fixed;margin-top:1rem}:deep(.registry-api-docs th),:deep(.registry-api-docs td){white-space:normal;overflow-wrap:anywhere}:deep(.registry-api-docs th:first-child){width:44%}
</style>
