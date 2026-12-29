const quote = value => "'" + String(value).replaceAll("'", "'\\''") + "'";

const meshProtocols = {
  '/v1/chat/completions':'openai.chat', '/v1/responses':'openai.responses',
  '/v1/messages':'anthropic.messages', '/v1/embeddings':'openai.embeddings',
  '/v1/rerank':'rerank', '/v1/images/generations':'openai.images', '/v1/images/edits':'openai.images',
};

export function meshExamples(s) {
  const [device,uuid] = (s.service_id || '').toLowerCase().split(':');
  if (!device || !uuid || !s.model) return [];
  const paths = s.paths.filter(path => meshProtocols[path] && s.protocols?.includes(meshProtocols[path]));
  const model = 'vos:' + device + ':' + uuid.slice(0,8) + ':' + s.model;
  return commands({...s,model}, paths, true);
}

export function shareExamples(s) {
  return commands(s, ['/v1/models', ...s.paths], false);
}

function commands(s, paths, mesh) {
  const url = mesh ? 'https://token.ictrek.com' : 'http://' + s.host + ':' + s.port + s.base_url;
  const json = {
    '/v1/chat/completions': {messages:[{role:'user',content:'Hello'}],max_tokens:1024},
    '/v1/responses': {input:'Hello'},
    '/v1/messages': {max_tokens:64,messages:[{role:'user',content:'Hello'}]},
    '/v1/embeddings': {input:'Hello'},
    '/v1/rerank': {query:'Hello',documents:['Hello','World']},
    '/v1/images/generations': {prompt:'A blue sky'},
    '/v1/videos/generations': {prompt:'A blue sky'},
    '/v1/audio/speech': {input:'Hello',voice:'alloy'}
  };
  return paths.map(path => {
    let file = '', args = '';
    if (path === '/v1/images/edits' || ['/v1/audio/transcriptions','/v1/audio/translations'].includes(path)) {
      const image = path === '/v1/images/edits';
      file = image ? 'image.png' : 'audio.wav';
      args = '--form-string ' + quote('model=' + s.model) + (image ? ' -F image=@image.png -F prompt=Sunset' : ' -F file=@audio.wav');
    } else if (path !== '/v1/models') {
      const data = json[path];
      if (!data) file = 'request.json';
      args = "-H 'Content-Type: application/json' " + (data ? '-d ' + quote(JSON.stringify({model:s.model,...data})) : '--data-binary @request.json');
      if (path === '/v1/audio/speech') args += ' -o audio.mp3';
    }
    const command = [
      "bash <<'VOS_CALL'",
      'set -eu',
      ...(file ? ['test -r '+file+' || { echo "Missing '+file+'" >&2; exit 1; }'] : []),
      ...(mesh ? [
        'read -rs -p "Token Mesh API Key: " MESH_KEY </dev/tty; echo',
        'test -n "$MESH_KEY" || exit 1',
        'curl -sS \\',
        '  -H @<(echo "Authorization: Bearer $MESH_KEY") \\',
      ] : [
        'VOS_PROXY=https://proxy.ictrek.com:443',
        'read -rs -p "Console PAT: " CONSOLE_PAT </dev/tty; echo',
        'read -rs -p "Service Key: " SERVICE_KEY </dev/tty; echo',
        'test -n "$CONSOLE_PAT" && test -n "$SERVICE_KEY" || exit 1',
        'curl -sS --noproxy "" --proxy "$VOS_PROXY" \\',
        '  --proxy-header @<(echo "Proxy-Authorization: Bearer $CONSOLE_PAT") \\',
        '  -H @<(echo "Authorization: Bearer $SERVICE_KEY") \\',
      ]),
      '  '+quote(url+path)+(args?' '+args:''),
      'echo',
      'VOS_CALL'
    ].join('\n');
    return {path, file, command, model:s.model};
  });
}
