import {test,assert} from './browser-test-support.mjs';
import {meshExamples,shareExamples} from '../src/gateway/share-examples.js';
test('share commands use independent authenticated proxy calls',()=>{
  const s={host:'a.b.svc.vos.internal',port:22888,base_url:'/vos-model',model:"voice'$(id)",paths:['/v1/audio/transcriptions','/v1/audio/translations','/v1/chat/completions']};
  const rows=shareExamples(s);
  assert.deepEqual(rows.map(r=>r.file),['','audio.wav','audio.wav','']);
  for(const {command,path} of rows){
    assert.ok(command.includes('https://proxy.ictrek.com:443'));
    assert.ok(command.includes('http://a.b.svc.vos.internal:22888/vos-model'+path));
    assert.ok(command.includes('Proxy-Authorization: Bearer $CONSOLE_PAT'));
    assert.ok(command.includes('Authorization: Bearer $SERVICE_KEY'));
    assert.ok(!command.includes(s.model));
    assert.equal(command.match(/curl -sS/g).length,1);
  }
  assert.match(rows[1].command,/--form-string .* -F file=@audio.wav/);
});

test('device calls use the canonical id, platform credential and supported routes only',()=>{
  const s={service_id:'0F44A2:01A2BF4E-1540-7942-ac98-62040ab183a8',model:"q'$(id)",protocols:['openai.chat','openai.audio'],paths:['/v1/chat/completions','/v1/audio/speech','/v1/messages']};
  const rows=meshExamples(s);
  assert.equal(rows.length,1);
  assert.equal(rows[0].model,"vos:0f44a2:01a2bf4e:q'$(id)");
  assert.ok(rows[0].command.includes('https://token.ictrek.com/v1/chat/completions'));
  assert.ok(rows[0].command.includes('Bearer $MESH_KEY'));
  assert.ok(!/CONSOLE_PAT|SERVICE_KEY|--proxy/.test(rows[0].command));
  assert.ok(!rows[0].command.includes(s.model));
  assert.deepEqual(meshExamples({...s,protocols:['openai.audio']}),[]);
  assert.deepEqual(meshExamples({...s,service_id:''}),[]);
});
