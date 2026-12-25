import {test,assert,readFile,nextTick,base64,base64url} from './browser-test-support.mjs';

const webcrypto = globalThis.crypto;
const sha256 = async value => base64url(await webcrypto.subtle.digest('SHA-256',new TextEncoder().encode(value)));
const source = await readFile(new URL('../src/vos-auth.js', import.meta.url), 'utf8');
const asModule=source=>'data:text/javascript;base64,'+base64(source);
const runtimeSource=await readFile(new URL('../src/gateway/playground-stream.js',import.meta.url),'utf8');
const wasm=await readFile(new URL('../src/gateway/playground-stream.wasm',import.meta.url));
const browserRuntime=asModule(runtimeSource.replace("new URL('./playground-stream.wasm', import.meta.url)",
  JSON.stringify('data:application/wasm;base64,'+base64(wasm))));
const pkceSource=await readFile(new URL('../src/pkce.js',import.meta.url),'utf8');
const pkceModule=asModule(pkceSource.replace("'./gateway/playground-stream.js'",JSON.stringify(browserRuntime)));
const remoteSource = await readFile(new URL('../src/remote-vos-oauth.js', import.meta.url), 'utf8');
const remoteModule=asModule(remoteSource.replace(/(['"])\.\/pkce\.js\1/g,JSON.stringify(pkceModule)));
let sequence=0;
const jwt=exp=>`header.${base64url(JSON.stringify({exp}))}.signature`;
async function fixture() {
  const handlers=new Map();
  const values=new Map();
  globalThis.localStorage={getItem:k=>values.get(k)||null,removeItem:k=>values.delete(k),key:i=>[...values.keys()][i],get length(){return values.size}};
  globalThis.sessionStorage={removeItem(){}};
  let authorizations=0;
  globalThis.window={setInterval,clearInterval,addEventListener:(name,fn)=>handlers.set(name,fn),vos_platform:{api:{v1000:{oauth2:{
    async authorize(params){authorizations++;return {code:'test-code',state:params.state}},
    async token(){return {access_token:'renewed-oauth-token',expires_in:3600}},
  }}}}};
  window.parent=window;
  const output=source
    .replace(/(['"])\.\/pkce\.js\1/g,JSON.stringify(pkceModule))
    .replace(/(['"])\.\/(diagnostics|vos-path)\.js\1/g,(_match,_quote,module)=>JSON.stringify(new URL('../src/'+module+'.js',import.meta.url).href));
  const resolved = output.replace(/['"]\.\/remote-vos-oauth\.js['"]/, JSON.stringify(remoteModule));
  const auth=await import(`data:text/javascript;base64,${base64(resolved)}#${sequence++}`);
  return {auth,values,authorizations:()=>authorizations,storage:event=>handlers.get("storage")?.(event)};
}
test('polling follows platform token rotation without reloading the iframe',async()=>{
 const {auth,values,authorizations}=await fixture();
 window.__VOS_ACCESS_TOKEN__='old-injected-token';
 values.set('core-access',JSON.stringify({accessToken:'initial-platform-token'}));
 assert.equal(await auth.getVOSBearerToken(),'initial-platform-token');
 values.set('core-access',JSON.stringify({accessToken:'rotated-platform-token'}));
 assert.equal(await auth.getVOSBearerToken(),'rotated-platform-token');
 assert.equal(authorizations(),0);
});
test('expired injected JWT is skipped and concurrent renewal is shared',async()=>{
 const {auth,authorizations}=await fixture();
 window.__VOS_ACCESS_TOKEN__=jwt(Math.floor(Date.now()/1000)-1);
 assert.deepEqual(await Promise.all([auth.getVOSBearerToken(),auth.getVOSBearerToken()]),['renewed-oauth-token','renewed-oauth-token']);
 assert.equal(authorizations(),1);
});
test('a failed old request cannot erase a newly rotated credential',async()=>{
 const {auth,values,authorizations}=await fixture();
 values.set('core-access',JSON.stringify({accessToken:'old'}));
 assert.equal(await auth.getVOSBearerToken(),'old');
 values.set('core-access',JSON.stringify({accessToken:'new'}));
 assert.equal(await auth.getVOSBearerToken(),'new');
 auth.clearCachedVOSBearerToken('old');
 assert.equal(auth.getCachedVOSBearerToken(),'new');
 assert.equal(await auth.getVOSBearerToken(),'new');
 assert.equal(authorizations(),0);
});
test('server-rejected injection is not reused after the former bypass cooldown',async()=>{
 const {auth}=await fixture();
 window.__VOS_ACCESS_TOKEN__='rejected';
 assert.equal(await auth.getVOSBearerToken(),'rejected');
 auth.clearCachedVOSBearerToken('rejected');
 assert.equal(await auth.getVOSBearerToken(),'renewed-oauth-token');
 const now=Date.now;Date.now=()=>now()+61_000;
 try{assert.equal(await auth.getVOSBearerToken(),'renewed-oauth-token')}finally{Date.now=now}
});

test('PKCE remains S256 when the VOS HTTP origin has no Web Crypto subtle API', async()=>{
 const saved=Object.getOwnPropertyDescriptor(globalThis,'crypto');
 Object.defineProperty(globalThis,'crypto',{configurable:true,value:{getRandomValues:webcrypto.getRandomValues.bind(webcrypto)}});
 try {
  const {auth,authorizations}=await fixture();
  assert.equal(await auth.sha256Base64url('RFC7636-verifier'),await sha256('RFC7636-verifier'));
  assert.equal(await auth.getVOSBearerToken(),'renewed-oauth-token');
  assert.equal(authorizations(),1);
 } finally { if(saved)Object.defineProperty(globalThis,'crypto',saved);else delete globalThis.crypto; }
});

test('application refresh token renews an idle session without calling authorize/confirm again',async()=>{
 const {auth,values,authorizations}=await fixture();window.parent={};const grants=[];
 values.set('core-access',JSON.stringify({accessToken:jwt(Math.floor(Date.now()/1000)+3600)}));
 window.vos_platform.api.v1000.oauth2.token=async input=>{grants.push(input.grant_type);return {access_token:'app-'+grants.length,refresh_token:'private-refresh',expires_in:60}};
 await auth.getVOSBearerToken();await new Promise(nextTick);
 const now=Date.now;Date.now=()=>now()+2*3600_000;
 try {
  assert.deepEqual(await Promise.all([auth.getVOSBearerToken(),auth.getVOSBearerToken()]),['app-2','app-2']);
  assert.deepEqual(grants,['authorization_code','refresh_token']);assert.equal(authorizations(),1);
 }finally{Date.now=now;}
});
test('ExpiredSignature is logged safely and a rotated platform token recovers without an exception',async()=>{
 const {auth,values}=await fixture();const diagnostics=await import('../src/diagnostics.js');diagnostics.clearDiagnostics();
 window.vos_platform.api.v1000.oauth2.authorize=async()=>{setTimeout(()=>values.set('core-access',JSON.stringify({accessToken:'rotated-after-expiry'})),10);throw Error('authorize/confirm code=10001 RS256 JWT ExpiredSignature Bearer private-fixture-token');};
 assert.equal(await auth.getVOSBearerToken(),'rotated-after-expiry');
 const log=diagnostics.diagnosticSnapshot();assert.ok(log.some(row=>row.code==='VOS_JWT_EXPIRED'));assert.ok(!JSON.stringify(log).includes('private-fixture-token'));assert.ok(!JSON.stringify(log).includes('authorize/confirm'));
});
test('platform logout fences a pending application grant and prevents stale-token reuse',async()=>{
 const {auth,values,storage}=await fixture();window.parent={};let finish;
 const pending=new Promise(resolve=>finish=resolve);
 values.set('core-access',JSON.stringify({accessToken:'platform-before-logout'}));
 window.vos_platform.api.v1000.oauth2.token=async()=>{await pending;return {access_token:'late-user-token',refresh_token:'private-refresh'}};
 await auth.getVOSBearerToken();await new Promise(nextTick);
 values.delete('core-access');storage({key:'core-access',newValue:null});finish();await new Promise(nextTick);
 assert.equal(auth.getCachedVOSBearerToken(),null);assert.equal(await auth.getVOSBearerToken(),null);
});

test('remote authorization preserves the mounted path and validates PKCE, state and user', async () => {
 const {remoteVosOAuth} = await import(remoteModule);
 const origin = 'https://vos.example.test', prefix = '/devices/example';
 const clientId = 'com.ictrek.v-scheduler';
 const token = 'header.' + base64url(JSON.stringify({sub: 'test-user'})) + '.signature';
 let user = {sub: 'test-user'};
 let parameters, mismatch = true;
 const originalFetch = globalThis.fetch;
 const originalLocation = Object.getOwnPropertyDescriptor(globalThis,'location');
 const popup = {
  closed: false,
  location: {href: 'about:blank', replace(value) {
   const url = new URL(value);
   assert.equal(url.pathname, prefix + '/');
   parameters = new URLSearchParams(url.hash.split('?')[1]);
   const callback = new URL(parameters.get('redirect_uri'));
   assert.equal(callback.pathname, prefix + '/app/' + clientId + '/oauth-callback.html');
   callback.searchParams.set('code', 'callback-code');
   callback.searchParams.set('state', mismatch ? 'unexpected' : parameters.get('state'));
   this.href = callback.href;
  }},
  history: {replaceState() {}},
  close() { this.closed = true; },
 };
 Object.defineProperty(globalThis,'location',{configurable:true,value:{origin}});
 const storage = new Map();
 globalThis.sessionStorage = {getItem: k => storage.get(k), setItem: (k,v) => storage.set(k,v), removeItem: k => storage.delete(k)};
 globalThis.window = {open() { popup.closed = false; return popup; }};
 let requests = 0;
 globalThis.fetch = async (url, request) => {
  requests++;
  assert.equal(url, prefix + '/api/' + clientId + '/api/v1/browser-session');
  assert.equal(request.credentials, 'same-origin');
  const body = JSON.parse(request.body);
  assert.equal(body.prefix, prefix);
  if (body.subject !== 'test-user') return new Response(null,{status:401});
  if (body.code) {
   assert.equal(body.code, 'callback-code');
   assert.equal(await sha256(body.code_verifier), parameters.get('code_challenge'));
  }
  return Response.json({access_token: token, expires_in: 120});
 };
 try {
  const oauth = remoteVosOAuth(prefix, clientId, async () => user);
  await assert.rejects(oauth.authorize(), /Invalid VOS OAuth callback/);
  assert.equal(requests, 0);
  mismatch = false;
  assert.equal(await oauth.authorize(), token);
  const newFrame = remoteVosOAuth(prefix, clientId, async () => undefined);
  assert.equal(await newFrame.readToken(), null);
  assert.equal(storage.size, 1);
  assert.equal(await remoteVosOAuth(prefix, clientId, async () => user).readToken(), token);
  storage.clear();
  assert.equal(await remoteVosOAuth(prefix, clientId, async () => user).readToken(), token);
  assert.equal(requests, 2);
  user = {sub: 'other-user'};
  assert.equal(await oauth.readToken(), null);
  assert.equal(storage.size, 0);
 } finally {
  globalThis.fetch = originalFetch;
  if (originalLocation) Object.defineProperty(globalThis,'location',originalLocation);
  else delete globalThis.location;
 }
});

test('not-yet-valid VOS tokens are diagnosed separately and never accepted',async()=>{
 const {auth}=await fixture()
 const diagnostics=await import('../src/diagnostics.js')
 diagnostics.clearDiagnostics()
 window.vos_platform.api.v1000.oauth2.authorize=async()=>{throw Error('RS256 JWT ImmatureSignature private-fixture-token')}
 assert.equal(await auth.getVOSBearerToken(),null)
 assert.ok(diagnostics.diagnosticSnapshot().some(row=>row.code==='VOS_JWT_NOT_YET_VALID'))
 assert.ok(!JSON.stringify(diagnostics.diagnosticSnapshot()).includes('private-fixture-token'))
})

test('a rotated host session bypasses an outstanding grant without a reload',async()=>{
 const {auth,values}=await fixture();
 let finish;
 window.vos_platform.api.v1000.oauth2.authorize=params=>new Promise(resolve=>{finish=()=>resolve({state:params.state,code:'fixture'})});
 const pending=auth.getVOSBearerToken();
 await new Promise(nextTick);
 values.set('core-access',JSON.stringify({accessToken:'rotated-host'}));
 try{
  const rotated=await Promise.race([auth.getVOSBearerToken(),new Promise(resolve=>setTimeout(()=>resolve('timeout'),500))]);
  assert.equal(rotated,'rotated-host');
 }finally{finish();await pending;}
});
test('an expired refresh grant falls back to authorization, without replaying writes',async()=>{
 const {auth,authorizations}=await fixture();
 let count=0;
 window.vos_platform.api.v1000.oauth2.token=async input=>{
  if(input.grant_type==='refresh_token')throw new Error('token 端点失败: HTTP 401 Unauthorized');
  return {access_token:'app-'+authorizations(),refresh_token:'fixture',expires_in:3600};
 };
 await assert.rejects(auth.withRuntimeToken(async()=>{count++;throw Object.assign(new Error('denied'),{status:401})},false),/denied/);
 assert.equal(count,1);
 const now=Date.now;Date.now=()=>now()+60000;
 try{assert.equal(await auth.getVOSBearerToken(),'app-2')}finally{Date.now=now}
});

test('encrypted VOS storage rotation keeps the grant, fences logout and recovers on login', async () => {
 const {auth,storage,authorizations,values}=await fixture();
 let user={sub:'first'};
 window.vos_platform.platform={getUser:async()=>user};
 const rotate=()=>{
  values.set('vos-core-access','encrypted');
  storage({key:'vos-core-access',newValue:'encrypted'});
 };
 assert.equal(await auth.getVOSBearerToken(),'renewed-oauth-token');
 rotate();rotate();
 assert.deepEqual(await Promise.all([auth.getVOSBearerToken(),auth.getVOSBearerToken()]),['renewed-oauth-token','renewed-oauth-token']);
 assert.equal(authorizations(),1);
 user=null;rotate();
 assert.equal(await auth.getVOSBearerToken(),null);
 assert.equal(auth.getCachedVOSBearerToken(),null);
 user={sub:'second'};
 window.vos_platform.api.v1000.oauth2.token=async()=>({access_token:'second-grant'});
 assert.equal(await auth.getVOSBearerToken(),'second-grant');
 assert.equal(authorizations(),2);
 user={sub:'third'};rotate();
 window.vos_platform.api.v1000.oauth2.token=async()=>({access_token:'third-grant'});
 assert.equal(await auth.getVOSBearerToken(),'third-grant');
});
test('a delayed SDK snapshot cannot undo logout or resurrect a pending OAuth grant',async()=>{
 const {auth,storage}=await fixture();
 let resolveUser,finish;
 const grant=new Promise(resolve=>finish=resolve);
 window.vos_platform.getState=()=>new Promise(resolve=>resolveUser=resolve);
 window.vos_platform.api.v1000.oauth2.token=()=>grant;
 const request=auth.getVOSBearerToken();
 await new Promise(nextTick);
 storage({key:'core-access',newValue:'opaque'});
 await new Promise(nextTick);
 storage({key:'core-access',newValue:null});
 resolveUser({user:{sub:'old'}});
 finish({access_token:'old-token'});
 assert.equal(await request,null);
 assert.equal(await auth.getVOSBearerToken(),null);
});

test('slow human consent keeps one authorization and exchanges the late code',async()=>{
 const {auth}=await fixture();
 let finish,calls=0;
 const original=globalThis.setTimeout;
 globalThis.setTimeout=(fn,delay,...args)=>original(fn,delay===30000?1:delay,...args);
 try{
  window.vos_platform.api.v1000.oauth2.authorize=params=>new Promise(resolve=>{
   calls++;finish=()=>resolve({state:params.state,code:'fixture'});
  });
  const first=auth.getVOSBearerToken();
  for(let i=0;!finish&&i<100;i++)await new Promise(nextTick);
  await new Promise(resolve=>original(resolve,20));
  const again=auth.getVOSBearerToken();
  finish();
  assert.equal(await first,'renewed-oauth-token');
  assert.equal(await again,'renewed-oauth-token');
  assert.equal(calls,1);
 }finally{globalThis.setTimeout=original;}
});
