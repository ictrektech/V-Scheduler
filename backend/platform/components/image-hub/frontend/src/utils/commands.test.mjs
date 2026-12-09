// utils/commands.ts 纯函数单测（node:test + Node 24 原生 TS strip）
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  buildDownloadAndRun,
  buildPullCommands,
  buildPushCommands,
  buildOneLiner,
  buildScriptDownload,
  registryAddress,
  scriptUrlFrom,
  socatForward,
  socatStop,
  localRef,
  buildPlainText,
} from './commands.ts';

test('remote relay binds only to loopback and never listens on the upstream port', () => {
  assert.equal(registryAddress('2001:db8::12', 36113), '[2001:db8::12]:36113');
  assert.match(socatForward('192.0.2.10', 36113), /TCP-LISTEN:43113,bind=127[.]0[.]0[.]1.*TCP:192[.]0[.]2[.]10:36113/);
  assert.match(socatForward('192.0.2.10', 43113), /TCP-LISTEN:43114/);
  assert.match(socatStop(), /IH_SOCAT_PID/);
});

test('remote commands preserve the full upstream name and clean up the local relay tag', () => {
  const push = buildPushCommands('192.0.2.10', 36113, 'example.org/team/vllm_server', '20261209');
  assert.equal(push[1].command, 'docker tag example.org/team/vllm_server:20261209 127.0.0.1:43113/example.org/team/vllm_server:20261209');
  assert.equal(push[2].command, 'docker push 127.0.0.1:43113/example.org/team/vllm_server:20261209');
  assert.match(push[3].command, /^docker image rm 127[.]0[.]0[.]1:43113/);
  assert.equal(push[4].command, socatStop());
  const pull = buildPullCommands('192.0.2.10', 36113, 'example.org/team/vllm_server', '20261209');
  assert.match(pull[1].command, /^docker pull 127[.]0[.]0[.]1:43113/);
  assert.equal(pull[2].command, 'docker tag 127.0.0.1:43113/example.org/team/vllm_server:20261209 example.org/team/vllm_server:20261209');
});

test('loopback commands use the actual published port and skip socat', () => {
  const pull = buildPullCommands('127.0.0.1', 36113, 'docker.io/library/alpine', '3');
  const push = buildPushCommands('127.0.0.1', 36113, 'docker.io/library/alpine', '3');
  assert.equal(pull[0].command, 'docker pull 127.0.0.1:36113/docker.io/library/alpine:3');
  assert.equal(push[1].command, 'docker push 127.0.0.1:36113/docker.io/library/alpine:3');
  assert.ok([...pull, ...push].every((step) => !step.command.includes('socat')));
  assert.equal(localRef(36113, 'docker.io/library/alpine', '3'), '127.0.0.1:36113/docker.io/library/alpine:3');
});

test('scriptUrlFrom：hash 路由下解析到 <url-base>/image-hub.sh', () => {
  assert.equal(
    scriptUrlFrom('https://192.168.8.69:1180/app/com.ictrek.image-hub/#/images'),
    'https://192.168.8.69:1180/app/com.ictrek.image-hub/image-hub.sh',
  );
  assert.equal(
    scriptUrlFrom('http://localhost:5189/#/images'),
    'http://localhost:5189/image-hub.sh',
  );
  assert.equal(
    scriptUrlFrom('https://host/app/com.ictrek.image-hub/#/image?repository=docker.io%2Ffoo'),
    'https://host/app/com.ictrek.image-hub/image-hub.sh',
  );
});

test('buildOneLiner：含脚本 URL、地址、子命令与上游镜像名，curl 带 -k', () => {
  assert.equal(
    buildOneLiner(
      'https://192.168.8.69:1180/app/com.ictrek.image-hub/image-hub.sh',
      '10.10.11.90:19913',
      'pull',
      'docker.io/library/alpine:3',
    ),
    "bash -o pipefail -c 'curl -k -fsSL https://192.168.8.69:1180/app/com.ictrek.image-hub/image-hub.sh | bash -s -- --ih-addr 10.10.11.90:19913 pull docker.io/library/alpine:3'",
  );
  assert.ok(
    buildOneLiner('https://h/image-hub.sh', 'a:1', 'push', 'docker.io/x/y:1').includes(
      'push docker.io/x/y:1',
    ),
  );
});

test('buildScriptDownload / buildDownloadAndRun：curl 带 -k，下载后赋权执行', () => {
  assert.equal(
    buildScriptDownload('https://h/image-hub.sh'),
    'curl -k -fsSL https://h/image-hub.sh -o image-hub.sh',
  );
  assert.equal(
    buildDownloadAndRun('https://h/image-hub.sh', '10.0.0.1:19913', 'pull', 'docker.io/x/y:1'),
    'curl -k -fsSL https://h/image-hub.sh -o image-hub.sh && chmod +x image-hub.sh && ./image-hub.sh --ih-addr 10.0.0.1:19913 pull docker.io/x/y:1',
  );
});

test('buildPlainText 使用翻译函数保留步骤标题（命令本体不变）', () => {
  const translate = (key) => key;
  const text = buildPlainText(
    buildPushCommands('10.0.0.1', 19913, 'docker.io/foo/bar', 'tag'),
    translate,
  );
  assert.ok(text.includes('# commands.push.socat'));
  assert.ok(text.includes('docker push'));
});