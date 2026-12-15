import {test,assert,readFile} from './browser-test-support.mjs';
import {taskRenderer,waitLabel,waitReasons} from './task-adapter.mjs'

const wasm = await readFile(new URL('../src/gateway/playground-stream.wasm', import.meta.url))
const {instance} = await WebAssembly.instantiate(wasm)
const {board,timeline} = taskRenderer(instance)

test('the task board filters business IDs and sorts inferred-node lanes by priority and age',()=>{
 const now=Date.parse('2026-10-21T12:00:00Z')
 const nodes=[{id:'node-1',executors:[{id:'image.generate'}]}]
 const task=(id,priority,wait)=>({task_id:id,app_task_id:'Image-Report-2048',app_id:'fixture',
   executor_id:'image.generate',node_id:null,status:'queued',created_at:new Date(now-wait).toISOString(),
   scheduling:{priority}})
 const tasks=[task('high','high',0),task('background','background',1000),task('aged','background',90000)]
 const filters={query:' REPORT-2048 ',app:'fixture',node:'node-1',status:'all'}
 assert.deepEqual(board(tasks,nodes,filters,now),{
  counts:{queued:3},shown:[0,1,2],nodes:{high:'node-1',background:'node-1',aged:'node-1'},
  lanes:{'node-1':{current:[],waiting:[2,0,1],recent:[]}},
 })
 const failed=board(tasks,nodes,{...filters,status:'failed'},now)
 assert.deepEqual(failed.shown,[])
 assert.deepEqual(failed.counts,{queued:3})
 assert.deepEqual(board(tasks,nodes,{...filters,query:' IMAGE.GENERATE '},now).shown,[0,1,2])
 assert.deepEqual(board(tasks,nodes,{...filters,app:'another-app'},now).shown,[])
 assert.deepEqual(board(tasks,nodes,{...filters,node:'node-2'},now).shown,[])
})

test('overlapping timeline refreshes preserve older pages and immutable event identity',()=>{
 const older=[{cursor:7,progress:{stage:'decode'}},{cursor:4,progress:{}}]
 const fresh=[{cursor:9,progress:{stage:'done'}},{cursor:7,progress:{stage:'decode'}}]
 const {items,gap}=timeline(older,fresh,true)
 assert.equal(gap,false)
 assert.deepEqual(items.map(event=>event.cursor),[9,7,4])
 assert.deepEqual(timeline(items,fresh,true).items,items)
 assert.equal(items[1].progress.stage,'decode')
 assert.deepEqual(timeline(items,[{cursor:80}],true),{gap:true,items:[{cursor:80}]})
})
test('Chinese waiting reasons are readable and unknown future codes remain inspectable',()=>{
 assert.equal(waitLabel('WAIT_CAPACITY',text=>text),'预约容量已满')
 assert.equal(waitLabel('FUTURE_WAIT_REASON',text=>text),'FUTURE_WAIT_REASON')
 assert(waitReasons.WAIT_PRIOR_EXECUTION[1].includes('核验'))
})
