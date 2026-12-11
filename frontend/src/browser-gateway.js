import {browserOperation} from './gateway/playground-stream.js'
import {mountGateway} from './gateway/runtime.js'
import {getVOSBearerToken,clearCachedVOSBearerToken} from './vos-auth.js'
import {request as weightRequest} from './modelhub/client.js'
const logo=new URL('../../assets/icon.png',import.meta.url).href
import {apiBases} from './http-client.js'

export function mountGatewayWorkspace(host,env,browserRust){
 const element=document.createElement('div')
 host.append(element)
 const root=element.attachShadow({mode:'open'})
 const {markup,css}=browserOperation(browserRust,'gateway_layout')('{}')
 root.innerHTML=`<style>${css}</style>${markup.replaceAll('__GATEWAY_ICON__',logo)}`
 const legacyAbout=root.querySelector('button[onclick="app.openAbout()"]')
 if(legacyAbout)legacyAbout.style.display='none'
 const footer=root.querySelector('.side-footer')
 if(footer)root.querySelector('.top-actions')?.prepend(footer)
 async function unavailableServices(){
  const services=await weightRequest('/api/v1/inference-services')
  const results=await Promise.all(services.filter(item=>item.kind&&item.kind!=='ollama').map(async item=>{
   try{
    const detail=await weightRequest('/api/v1/inference-services/'+encodeURIComponent(item.service_id))
    return detail.healthy===false?{id:item.service_id,name:item.name||item.service_id}:null
   }catch{return null}
  }))
  return results.filter(item=>item!==null)
 }
 const workspace=mountGateway(root,{
  apiBase:apiBases(location.pathname).gateway,browserRust,unavailableServices,
  configuredNodes:env.nodes,openService:env.openService,
  manageKey:(upstream,model)=>window.dispatchEvent(new CustomEvent('vscheduler:model-key',{detail:upstream+'/'+model})),
  token:getVOSBearerToken,clearToken:clearCachedVOSBearerToken,locale:env.locale,visible:env.gatewayVisible,
  administrator:()=>env.connected()&&!env.demo()&&env.nodes().length>0,select:env.setPage,
 })
 return {...workspace,dispose(){workspace.dispose();element.remove()}}
}
