import {test} from 'node:test';
import assert from 'node:assert/strict';
import {shareExamples} from '../src/gateway/share-examples.js';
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
