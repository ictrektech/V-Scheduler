import {test,assert,readFile} from './browser-test-support.mjs';
import {catalogNodes, modelCatalog} from '../src/gateway/model-catalog.js';
const wasm=await readFile(new URL('../src/gateway/playground-stream.wasm',import.meta.url));
const {instance}=await WebAssembly.instantiate(wasm);
const {groupCatalog,catalogNodeNames}=modelCatalog(instance);
const catalogNodeName=(model,upstream,context,placement)=>catalogNodeNames([{model,upstream,placement}],context)[0];
const upstreams=[{id:'a',source:'api',name:'Remote',base_url:'https://example.invalid/v1'},{id:'b',source:'v-voice',name:'Voice',base_url:'http://v-voice:7070/v1'},{id:'empty',source:'api',name:'Needs configuration'}];
const models=[{id:'chat',qualified:'remote/chat',upstream_id:'a',capabilities:['vision']},{id:'voice',upstream_id:'b',capabilities:['tts']},{id:'orphan',upstream_id:'not-listed',upstream_url:'http://standalone:8080/v1'}];
test('grouping preserves empty upstreams, model identity and orphan model addresses',()=>{
 const grouped=groupCatalog(upstreams,models);
 assert.equal(grouped.length,4);assert.equal(grouped.reduce((n,g)=>n+g.count,0),3);
 assert.equal(grouped.find(g=>g.key==='upstream:a').upstreams[0].catalogModels[0],models[0]);
 assert.equal(grouped.find(g=>g.key==='upstream:not-listed').upstreams[0].base_url,'http://standalone:8080/v1');
 assert.equal(upstreams[0].catalogModels,undefined);
});
test('application grouping and search do not silently discard configuration-only sources',()=>{
 const byApp=groupCatalog(upstreams,models,'application');
 assert.equal(byApp.find(g=>g.key==='application:api').upstreams.length,2);
 assert.equal(groupCatalog(upstreams,models,'upstream','example.invalid')[0].count,1);
 assert.equal(groupCatalog(upstreams,models,'upstream','vision')[0].count,1);
 assert.equal(groupCatalog(upstreams,models,'upstream','needs')[0].count,0);
 assert.deepEqual(groupCatalog(upstreams,models,'upstream','no match'),[]);
});

test('capability and source searches match both IDs and visible localized labels',()=>{
 const sources=[{id:'cloud',name:'Vendor',source:'api',base_url:'https://example.invalid'}];
 const models=[{id:'vision-model',upstream_id:'cloud',capabilities:['vision','chat']}];
 assert.equal(groupCatalog(sources,models,'upstream','图片')[0].count,1);
 const translate=text=>({'图片理解':'Image understanding','外部上游':'External providers'})[text]||text;
 assert.equal(groupCatalog(sources,models,'upstream','image',translate)[0].count,1);
 assert.equal(groupCatalog(sources,models,'upstream','external',translate)[0].count,1);
});

test('Auto has its own virtual group and never inherits missing-upstream health',()=>{
 const auto={id:'auto',qualified:'auto',virtual:true,upstream_source:'auto',upstream_name:'Auto'};
 const groups=groupCatalog([], [auto,{id:'shortcut',qualified:'shortcut'}]);
 const source=groups.find(g=>g.key==='upstream:virtual:auto').upstreams[0];
 assert.equal(source.virtual,true);assert.equal(source.source,'auto');
 assert.deepEqual(source.catalogModels,[auto]);
 assert.equal(groups.length,2);
});

test('the Ollama and V-Lens cards group sources without merging their routing identities', () => {
  const roles = ['qa', 'embedding', 'rerank'];
  const sources = [
    ...roles.map(role => ({id: `v-scheduler/ollama-${role}`, source: 'v-scheduler'})),
    ...roles.map(role => ({id: `ollama-node-test-${role}`, source: 'ollama-node', name: `232 · Ollama ${role}`})),
    {id: 'main-ocr', source: 'api', name: 'v-lens-ocr'},
    {id: 'old-ocr', source: 'api', name: 'v-lens-ocr-Jetson-Orin-NX-192'},
    {id: 'managed-ocr', source: 'api', name: 'v-lens-managed-ocr'},
    {id: 'external-ollama', source: 'api', name: 'External Ollama'},
  ];
  const items = sources.map(({id}) => ({id: 'model', qualified: `${id}/model`, upstream_id: id}));
  for (const mode of ['upstream', 'application']) {
    const groups = groupCatalog(sources, items, mode);
    assert.deepEqual(groups.map(({count}) => count), [6, 3, 1]);
    assert.deepEqual(groups[0].upstreams.map(u => u.catalogModels[0]), items.slice(0, 6));
    assert.deepEqual(groups[1].upstreams.map(u => u.catalogModels[0]), items.slice(6, 9));
    assert.equal(groupCatalog(sources, items, mode, 'V-Lens OCR')[0].count, 3);
    assert.equal(groupCatalog(sources, items, mode, '232')[0].count, 3);
  }
});

test('managed backends share a group and show configured node names on model rows', () => {
  const context = catalogNodes({primary_node_id: 'main', items: [
    {id: 'main', name: 'Configured primary'}, {id: 'branch-1', name: 'Configured Jetson'},
  ], cluster_nodes: [{id: 'cluster-member', ssh_node_id: 'branch-1', name: 'Cluster fallback'}]}, [
    {endpoint: 'http://example.invalid:42050', state: 'running', app_id: 'com.ictrek.v-voice', target_id: 'branch-1'},
  ], [], [
    {id: 'deploy-1', engine: 'vllm', node_ids: ['main', 'branch-1']},
    {id: 'deploy-2', engine: 'sglang', node_ids: ['branch-1']},
  ]);
  const sources = [
    {id: 'app-v-voice', name: 'Voice primary', source: 'v-voice'},
    {id: 'voice-branch', name: 'Voice worker', source: 'api', base_url: 'http://example.invalid:42050/v1'},
    {id: 'modelinfer-deploy-1', source: 'modelinfer'}, {id: 'registered-modelinfer-deploy-2', source: 'registered'},
  ];
  const items = sources.map(({id}) => ({id: 'model', upstream_id: id}));
  const groups = groupCatalog(sources, items, 'upstream', '', undefined, context);
  assert.deepEqual(groups.map(group => [group.name, group.count]), [['V-Voice', 2], ['modelinfer', 2]]);
  assert.equal(groupCatalog(sources, items, 'application', '', undefined, context).find(g=>g.name==='modelinfer').count, 2);
  const voice = {execution_placement:{node_id:'local'}};
  assert.equal(catalogNodeName(voice, sources[0], context), 'Configured primary（本机主节点）');
  assert.equal(catalogNodeName({id:'glm--primary'}, {name:'v-lens-managed-ocr'}, context), 'Configured primary（本机主节点）');
  assert.equal(catalogNodeName(voice, sources[0], context, {node_id:'branch-1'}), 'Configured Jetson（分节点）');
  assert.equal(catalogNodeNames([{model:voice,upstream:sources[0]}], context, ()=> 'Local primary')[0], 'Configured primary (Local primary)');
  assert.equal(catalogNodeName(voice, sources[0], context, {node_id:'unknown', node_name:'Unverified'}), 'Unverified');
  assert.equal(catalogNodeName(voice, sources[0], context, {node_id:'worker',node_name:'Remote',executor_id:'app-remote-x'}), 'Remote（分节点）');
  assert.equal(groupCatalog(sources, items, 'upstream', '分节点', undefined, context).length, 2);
  assert.equal(catalogNodeName(items[3], sources[3], context), 'Configured Jetson（分节点）');
  assert.equal(catalogNodeName(items[0], sources[0], context), 'Configured primary（本机主节点）');
  assert.equal(catalogNodeName(items[1], sources[1], context), 'Configured Jetson（分节点）');
  assert.equal(catalogNodeName(items[0], sources[0], context, {node_id: 'cluster-member', node_name: 'Old name'}), 'Configured Jetson（分节点）');
  assert.equal(catalogNodeName(items[2], sources[2], context), 'Configured primary（本机主节点） · Configured Jetson（分节点）');
  assert.equal(catalogNodeName({id: 'glm-ocr--branch-1'}, {name: 'v-lens-managed-ocr'}, context), 'Configured Jetson（分节点）');
  assert.equal(catalogNodeName({}, {id: 'ollama-node-branch-1-rerank', source: 'ollama-node'}, context), 'Configured Jetson（分节点）');
  assert.equal(catalogNodeName({}, {kind: 'cloud', source: 'api', base_url: 'https://example.invalid'}, context), '');
  assert.equal(groupCatalog(sources, items, 'upstream', 'configured jetson', undefined, context).length, 2);
});

test('new delegated registrations group by the approved application without losing upstream identity',()=>{
  const sources=['a','b'].map(id=>({id,source:'registered',scheduler:{mode:'delegated',app_id:'com.ictrek.new-worker',executor_id:'app-remote-'+id}}));
  const items=sources.map(({id})=>({upstream_id:id,id:'same',qualified:id+'/same'}));
  for(const mode of ['application','upstream']){
    const groups=groupCatalog(sources,items,mode);
    assert.equal(groups.length,1);
    assert.deepEqual(groups[0].upstreams.map(u=>u.catalogModels[0]),items);
  }
});
