import {browserOperation} from '../src/gateway/playground-stream.js'

function clock(permit,nowMs){
 const createdMs=Date.parse(permit.created_at)
 const releasedMs=permit.released_at?Date.parse(permit.released_at):null
 return {state:permit.state,createdMs,releasedMs,nowMs}
}

export function activityRenderer(instance){
 const invoke=browserOperation(instance,'activity')
 const calculate=value=>invoke(JSON.stringify(value))
 return {
  permitBudget:permit=>calculate({kind:'budget',permit}),
  occupancyMs:(permit,now)=>calculate({kind:'occupancy',...clock(permit,now)}),
  elapsed:(permit,now)=>calculate({kind:'elapsed',...clock(permit,now)}),
  duration:ms=>calculate({kind:'duration',ms}),
  rows:(permits,now)=>calculate({items:permits.map(permit=>({permit,...clock(permit,now)}))}),
 }
}
