const quote = value => "'" + String(value).replaceAll("'", "'\\''") + "'";

export function shareExamples(s) {
  const url = 'http://' + s.host + ':' + s.port + s.base_url;
  const json = {
    '/v1/chat/completions': {messages:[{role:'user',content:'Hello'}]},
    '/v1/responses': {input:'Hello'},
    '/v1/messages': {max_tokens:64,messages:[{role:'user',content:'Hello'}]},
    '/v1/embeddings': {input:'Hello'},
    '/v1/rerank': {query:'Hello',documents:['Hello','World']},
    '/v1/images/generations': {prompt:'A blue sky'},
    '/v1/videos/generations': {prompt:'A blue sky'},
    '/v1/audio/speech': {input:'Hello',voice:'alloy'}
  };
  return ['/v1/models', ...s.paths].map(path => {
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
      'VOS_PROXY=https://proxy.ictrek.com:443',
      'read -rs -p "Console PAT: " CONSOLE_PAT </dev/tty; echo',
      'read -rs -p "Service Key: " SERVICE_KEY </dev/tty; echo',
      'test -n "$CONSOLE_PAT" && test -n "$SERVICE_KEY" || exit 1',
      'curl -sS --noproxy "" --proxy "$VOS_PROXY" \\',
      '  --proxy-header @<(echo "Proxy-Authorization: Bearer $CONSOLE_PAT") \\',
      '  -H @<(echo "Authorization: Bearer $SERVICE_KEY") \\',
      '  '+quote(url+path)+(args?' '+args:''),
      'echo',
      'VOS_CALL'
    ].join('\n');
    return {path, file, command};
  });
}
