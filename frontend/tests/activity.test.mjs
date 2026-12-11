import {test} from 'node:test'
import assert from 'node:assert/strict'
import {readFile} from 'node:fs/promises'
import {activityRenderer} from '../src/activity.ts'
const wasm = await readFile(new URL('../src/gateway/playground-stream.wasm', import.meta.url))
const {instance} = await WebAssembly.instantiate(wasm)
const {occupancyMs,duration,permitBudget,rows} = activityRenderer(instance)
const start='2026-10-14T00:00:00Z',now=Date.parse('2026-10-14T00:02:00Z')
test('old releases have unknown duration, even when the lease is in the future',()=>{
 const old={state:'released',created_at:start,lease_until:'2026-10-14T12:00:00Z'}
 assert.equal(occupancyMs(old,now),null)
 assert.equal(duration(occupancyMs(old,now)),'—')
 assert.equal(occupancyMs({...old,released_at:'2026-10-14T00:00:05Z'},now),5000)
})
test('suspect work remains occupied until confirmed stop; invalid clocks stay unknown',()=>{
 assert.equal(occupancyMs({state:'suspect',created_at:start},now),120000)
 assert.equal(occupancyMs({state:'active',created_at:'invalid'},now),null)
 assert.equal(occupancyMs({state:'released',created_at:start,released_at:'2026-10-13T00:00:00Z'},now),null)
 assert.equal(duration(Infinity),'—')
})

test('multi-node history aggregates all four budgets without changing the stored head budget',()=>{
 const resources={cpu_millicores:500,memory_mib:1024,gpu_slots:1,gpu_memory_mib:4096}
 const permit={resources,placements:[2,3,4].map(i=>({node_id:'spark-'+i,resources}))}
 assert.deepEqual(permitBudget(permit),{cpu_millicores:2000,memory_mib:4096,gpu_slots:4,gpu_memory_mib:16384})
 assert.equal(resources.cpu_millicores,500)
 assert.deepEqual(permitBudget({resources}),resources)
})

test('batched display preserves parent budgets and browser rounding at duration boundaries',()=>{
 const resources={cpu_millicores:500,memory_mib:1024,gpu_slots:1,gpu_memory_mib:4096}
 const delegated_resources={...resources,cpu_millicores:100}
 const permit={resources,parent_task_id:'parent',delegated_resources,state:'released',created_at:start,released_at:'2026-10-14T00:00:01.250Z'}
 assert.deepEqual(rows([permit],now),[{budget:delegated_resources,duration:'1.3 s'}])
 assert.equal(duration(2550),(2550/1000).toFixed(1)+' s')
 assert.equal(duration(10500),'11 s')
})
