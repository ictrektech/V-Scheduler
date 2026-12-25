import {test,assert} from './browser-test-support.mjs';
import {apiBases,lanBaseURL,apiError,jsonResponse,authenticatedFetch,isTemporaryReadFailure} from '../src/http-client.js';
test('all service bases use the same VOS namespace',()=>{
 for(const path of ['/app/com.ictrek.v-scheduler/','/api/com.ictrek.v-scheduler/'])assert.deepEqual(apiBases(path),{gateway:'/api/com.ictrek.v-scheduler',scheduler:'/api/com.ictrek.v-scheduler/scheduler/api/v1/',models:'/api/com.ictrek.v-scheduler/model-hub'});
 assert.equal(apiBases('/').scheduler,'/scheduler/api/v1/');
});
test('all legacy error formats preserve machine reason and request correlation',()=>{
 for(const body of [{code:'WAIT_STOP_CONFIRMATION',msg:'wait',request_id:'trace'},{code:'WAIT_STOP_CONFIRMATION',detail:'wait',request_id:'trace'},{code:'WAIT_STOP_CONFIRMATION',error:{message:'wait'},request_id:'trace'}]){
  const e=apiError(body,429);assert.equal(e.code,'WAIT_STOP_CONFIRMATION');assert.equal(e.requestId,'trace');assert.match(e.message,/wait.*WAIT_STOP_CONFIRMATION.*trace/);
 }
});
test('success shapes and empty DELETE responses stay compatible',async()=>{
 for(const body of [[{id:'model'}],{category:'v-scheduler',name:'legacy metadata'},{code:'OK',category:'v-scheduler',data:{items:[]}}])assert.deepEqual(await jsonResponse(new Response(JSON.stringify(body))),body);
 assert.equal(await jsonResponse(new Response(null,{status:204})),null);
 await assert.rejects(jsonResponse(new Response('bad')),{code:'INVALID_RESPONSE'});
 await assert.rejects(jsonResponse(new Response('{"code":"FORBIDDEN","category":"v-scheduler"}')),{code:'FORBIDDEN'});
});
test('requests retry a 401 only with a different credential',async()=>{
 let token='old';const calls=[];const auth={token:async()=>token,clearToken:old=>{assert.equal(old,'old');token='new'},fetch:async(url,init)=>{calls.push(init.headers.get('Authorization'));return new Response('{}',{status:calls.length===1?401:200})}};
 const response=await authenticatedFetch('/api',{},auth);assert.equal(response.status,200);assert.deepEqual(calls,['Bearer old','Bearer new']);
 let count=0;await authenticatedFetch('/api',{}, {...auth,clearToken:()=>{},fetch:async()=>{count++;return new Response('{}',{status:401})}});assert.equal(count,1);
});
test('permission errors do not renew credentials or replay mutations',async()=>{
 let calls=0;const response=await authenticatedFetch('/api',{method:'POST',body:'{}'},{token:async()=>'',clearToken:()=>assert.fail('403 renewal'),fetch:async()=>{calls++;return new Response('{}',{status:403})}});assert.equal(response.status,403);assert.equal(calls,1);
});

test('an upstream service identity failure does not renew a browser identity',async()=>{
 let calls=0;const response=await authenticatedFetch('/v1/chat/completions',{method:'POST',body:'{}'},{token:async()=>'caller',clearToken:()=>assert.fail('service identity is not browser identity'),fetch:async()=>{calls++;return new Response('{"code":"UNAUTHENTICATED","category":"v-scheduler"}',{status:503})}});assert.equal(response.status,503);assert.equal(calls,1);
});

test('a provider credential failure does not trigger a browser token refresh',async()=>{
 let calls=0;const response=await authenticatedFetch('/v1/chat/completions',{method:'POST',body:'{}'},{token:async()=>'browser-token',clearToken:()=>assert.fail('provider key is separate'),fetch:async()=>{calls++;return new Response('{"category":"v-scheduler","error":{"code":"PROVIDER_AUTH_REQUIRED","type":"authentication_error"}}',{status:401})}});assert.equal(response.status,401);assert.equal(calls,1);
 const err=apiError({error:{type:'authentication_error',message:'provider credentials invalid'}},401);assert.equal(err.sessionError,false);
});

test('read requests recover from a gateway restart without reloading', async () => {
 let attempts=0
 const response=await authenticatedFetch('/scheduler/api/v1/openapi.json',{},{
  fetch:async()=>++attempts===1?new Response('Starting',{status:503}):Response.json({openapi:'3.1.0',paths:{}})
 })
 assert.equal(attempts,2)
 assert.equal((await response.json()).openapi,'3.1.0')
})

test('a temporary gateway response does not replay mutations', async () => {
 let attempts=0
 const response=await authenticatedFetch('/backend-deployments',{method:'POST'},{
  fetch:async()=>{attempts++;return new Response('Starting',{status:503})}
 })
 assert.equal(response.status,503)
 assert.equal(attempts,1)
})
test('reads retry a missing gateway route while preserving application 404s', async () => {
 let attempts=0
 const fetch=async()=>++attempts===1?new Response('404 page not found',{status:404}):Response.json({items:[]})
 assert.deepEqual(await jsonResponse(await authenticatedFetch('/managed-nodes',{},{fetch})),{items:[]})
 assert.equal(attempts,2)
 const proxy404=await jsonResponse(new Response('404 page not found',{status:404})).catch(error=>error)
 assert.equal(isTemporaryReadFailure(proxy404),true)

 attempts=0
 const app404=await authenticatedFetch('/nodes/missing',{},{fetch:async()=>{
  attempts++
  return Response.json({code:'NODE_NOT_FOUND',category:'v-scheduler'},{status:404})
 }})
 const error=await jsonResponse(app404).catch(error=>error)
 assert.equal(isTemporaryReadFailure(error),false)
 assert.equal(attempts,1)
})
test('a bare gateway 401 is a recoverable browser session error', async () => {
 const error=await jsonResponse(new Response('Unauthorized',{status:401})).catch(error=>error)
 assert.equal(error.sessionError,true)
})

test('LAN addresses use the configured gateway port and client-facing host',()=>{
 assert.equal(lanBaseURL({lan:'http://<vos-host>:28080/v1'},'vos.example'),'http://vos.example:28080/v1');
 assert.equal(lanBaseURL(undefined,'[fd12::1]'),'http://[fd12::1]:22888/v1');
});
test('read requests wait for a delayed VOS token rotation',async()=>{
 let attempt=0;const sent=[];
 const result=await authenticatedFetch('/api/v1/api-keys',{},{
  token:async()=>['old',null,'fresh'][attempt++]||null,
  clearToken:()=>{},
  fetch:async(url,init)=>{const token=init.headers.get('Authorization');sent.push(token);return new Response('{}',{status:token==='Bearer fresh'?200:401});}
 });
 assert.equal(result.status,200);
 assert.deepEqual(sent,['Bearer old','Bearer fresh']);
});
test('a model key owner failure does not trigger token renewal or mutation replay',async()=>{
 let calls=0;
 const response=await authenticatedFetch('/api/v1/models/access-key',{method:'PUT'},{token:async()=>'current',clearToken:()=>assert.fail('unexpected token invalidation'),fetch:async()=>{
  calls++;
  return new Response(JSON.stringify({code:'UNAUTHENTICATED',category:'v-scheduler',msg:'API key owner is disabled or deleted'}),{status:401});
 }});
 assert.equal(response.status,401);
 assert.equal(calls,1);
});

test('VOS API paths preserve arbitrary access prefixes',()=>{
 for(const prefix of ['/bd40eb','/another-device','/site/another-device']){
  const gateway=prefix+'/api/com.ictrek.v-scheduler';
  const expected={gateway,scheduler:gateway+'/scheduler/api/v1/',models:gateway+'/model-hub'};
  assert.deepEqual(apiBases(prefix+'/app/com.ictrek.v-scheduler/'),expected);
  assert.deepEqual(apiBases(gateway+'/scheduler/api/v1/'),expected);
 }
});
test('a new browser token never replays a rejected POST',async()=>{
 let calls=0,token='first';
 const response=await authenticatedFetch('/api',{method:'POST'},{token:async()=>token,clearToken:()=>{token='second'},fetch:async()=>{calls++;return new Response('{}',{status:401})}});
 assert.equal(response.status,401);assert.equal(calls,1);assert.equal(token,'second');
});
