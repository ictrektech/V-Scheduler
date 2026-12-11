import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {recordDiagnostic,diagnosticSnapshot,clearDiagnostics,userErrorMessage} from '../src/diagnostics.js';
import {browserOperation} from '../src/gateway/playground-stream.js';
test('diagnostics are bounded, coalesced and contain only whitelisted structured fields',()=>{
 clearDiagnostics();recordDiagnostic('VOS_JWT_EXPIRED','oauth_authorize');recordDiagnostic('VOS_JWT_EXPIRED','oauth_authorize');
 assert.equal(diagnosticSnapshot()[0].count,2);recordDiagnostic('Bearer private-key','oauth_authorize');assert.equal(diagnosticSnapshot().length,1);
 for(let i=0;i<230;i++)recordDiagnostic('TEST_EVENT_'+i,'test');assert.equal(diagnosticSnapshot().length,200);
 assert.deepEqual(Object.keys(diagnosticSnapshot()[0]).sort(),['at','code','count','level','stage']);
});
test('session expiry is quiet while permission and provider configuration failures stay actionable',()=>{
 assert.equal(userErrorMessage(Object.assign(new Error('ExpiredSignature private-token'),{status:401,code:'UNAUTHENTICATED'})),'');
 assert.equal(userErrorMessage(Object.assign(new Error('no access'),{status:403,code:'FORBIDDEN'})),'no access');
 assert.equal(userErrorMessage(Object.assign(new Error('provider key invalid'),{status:401,code:'PROVIDER_AUTH_REQUIRED',sessionError:false})),'provider key invalid');
 assert.ok(!JSON.stringify(diagnosticSnapshot()).includes('private-token'));
});

test('Rust renders diagnostic controls and escapes localized table values', async () => {
 const wasm = await readFile(new URL('../src/gateway/playground-stream.wasm', import.meta.url));
 const {instance} = await WebAssembly.instantiate(wasm);
 const render = browserOperation(instance, 'diagnostic_view');
 const labels = {heading:'诊断日志',copy:'复制日志',clear:'清空日志',empty:'暂无诊断事件'};
 const panel = render(JSON.stringify({view:'panel',labels}));
 assert.match(panel, /data-diagnostic-copy>复制日志/);
 assert.match(panel, /data-diagnostic-clear>清空日志/);
 assert.equal(render(JSON.stringify({labels,rows:[]})), '<p class="empty">暂无诊断事件</p>');
 const rows = [{time:'now',event:'登录 <recovered>',code:'AUTH',stage:'test',count:2}];
 const body = render(JSON.stringify({labels,rows}));
 assert.match(body, /登录 &lt;recovered&gt;<small>AUTH<\/small>/);
 assert.match(body, /<code>test<\/code><\/td><td>2<\/td>/);
});
