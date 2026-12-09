/**
 * 镜像上传/下载命令生成（纯函数，便于单测）。
 *
 * 设计要点（见 OpenSpec D-IH-03）：registry 中仓库名保留上游完整名称
 * （如 `docker.io/foo/bar`），拉取后用 `socat` + `127.0.0.1` 免 HTTPS 访问，
 * 再 retag 还原上游名称，保证分发后镜像 tag 与名称与上游一致。
 */

/**
 * 命令步骤：命令本体语言中立，标题以 i18n key + 插值参数表达，由组件层翻译。
 */
export interface CommandStep {
  /** 步骤标题 i18n key（`commands.*`） */
  titleKey: string;
  /** 标题插值参数（如 `{ ip, port }`） */
  titleParams?: Record<string, string | number>;
  command: string;
}

/** Format the registry host and port for URLs, Docker and socat. */
export function registryAddress(ip: string, port: number): string {
  const host = ip.includes(':') && !ip.startsWith('[') ? `[${ip}]` : ip;
  return `${host}:${port}`;
}

function quote(value: string): string {
  return /^[a-zA-Z0-9_./:@=-]+$/.test(value) ? value : "'" + value.replaceAll("'", "'\\''") + "'";
}

export function isDirectRegistry(ip: string): boolean {
  return /^127(?:\.\d{1,3}){3}$/.test(ip);
}

function relayPort(port: number): number {
  return port === 43113 ? 43114 : 43113;
}

export function socatForward(ip: string, port: number): string {
  const listen = `TCP-LISTEN:${relayPort(port)},bind=127.0.0.1,fork,reuseaddr`;
  return `socat ${listen} ${quote(`TCP:${registryAddress(ip, port)}`)} & IH_SOCAT_PID=$!; sleep 0.3; kill -0 "$IH_SOCAT_PID"`;
}

export function socatStop(): string {
  return 'kill "${IH_SOCAT_PID:?}" 2>/dev/null || true';
}

/**
 * 从页面地址推导 `image-hub.sh` 的下载 URL（纯函数，便于单测）。
 *
 * 应用经 VOS 子路径 iframe 托管（如 `http://host/app/com.ictrek.image-hub/#/images`），
 * 脚本随前端 dist 位于同一目录（`<url-base>/image-hub.sh`）。hash 路由下基于 pathname 解析。
 */
export function scriptUrlFrom(locationHref: string): string {
  return new URL('image-hub.sh', locationHref).href;
}

export type OneLinerMode = 'pull' | 'push';

/**
 * 脚本拉取命令前缀：管理面经 Traefik 以**自签名证书**提供 HTTPS，故默认带 `-k`
 * （跳过证书校验）；对 http 地址无副作用。
 */
export const CURL_FETCH = 'curl -k -fsSL';

/** 下载脚本到本地（不执行） */
export function buildScriptDownload(scriptUrl: string, dest = 'image-hub.sh'): string {
  return `${CURL_FETCH} ${quote(scriptUrl)} -o ${quote(dest)}`;
}

/**
 * 一键执行命令（推荐）：经 `image-hub.sh` 拉取/上传。
 *
 * 形如 `curl -k -fsSL <script-url> | bash -s -- --ih-addr <ip:port> <pull|push> <IMAGE:TAG>`；
 * 脚本内部自动建立并清理 socat，无需用户手工分步执行。
 */
export function buildOneLiner(
  scriptUrl: string,
  ihAddr: string,
  mode: OneLinerMode,
  upstream: string,
): string {
  const pipeline = `${CURL_FETCH} ${quote(scriptUrl)} | bash -s -- --ih-addr ${quote(ihAddr)} ${mode} ${quote(upstream)}`;
  return `bash -o pipefail -c ${quote(pipeline)}`;
}

/** 「先下载再执行」的等价命令（下载 → 赋可执行权限 → 运行） */
export function buildDownloadAndRun(
  scriptUrl: string,
  ihAddr: string,
  mode: OneLinerMode,
  upstream: string,
  dest = 'image-hub.sh',
): string {
  return `${buildScriptDownload(scriptUrl, dest)} && chmod +x ${quote(dest)} && ${quote(`./${dest}`)} --ih-addr ${quote(ihAddr)} ${mode} ${quote(upstream)}`;
}

/** 中转仓库中的本地拉取名（经 127.0.0.1 免 HTTPS） */
export function localRef(port: number, repository: string, tag: string): string {
  return `127.0.0.1:${port}/${repository}:${tag}`;
}

/** 上游完整镜像名 */
export function upstreamRef(repository: string, tag: string): string {
  return `${repository}:${tag}`;
}

function buildManualCommands(
  mode: OneLinerMode,
  ip: string,
  port: number,
  repository: string,
  tag: string,
): CommandStep[] {
  const direct = isDirectRegistry(ip);
  const local = direct
    ? `${registryAddress(ip, port)}/${repository}:${tag}`
    : localRef(relayPort(port), repository, tag);
  const upstream = upstreamRef(repository, tag);
  const prefix = `commands.${mode}`;
  const steps: CommandStep[] = [];
  if (!direct) {
    steps.push({
      titleKey: `${prefix}.socat`,
      titleParams: { ip, port, localPort: relayPort(port) },
      command: socatForward(ip, port),
    });
  }
  const tagCommand = mode === 'push'
    ? `docker tag ${quote(upstream)} ${quote(local)}`
    : `docker tag ${quote(local)} ${quote(upstream)}`;
  const tagStep = { titleKey: `${prefix}.tag`, command: tagCommand };
  const transferStep = { titleKey: `${prefix}.${mode}`, command: `docker ${mode} ${quote(local)}` };
  steps.push(...(mode === 'push' ? [tagStep, transferStep] : [transferStep, tagStep]));
  steps.push({ titleKey: 'commands.pull.rmi', command: `docker image rm ${quote(local)}` });
  if (!direct) steps.push({ titleKey: `${prefix}.stop`, command: socatStop() });
  return steps;
}

export function buildPullCommands(ip: string, port: number, repository: string, tag: string): CommandStep[] {
  return buildManualCommands('pull', ip, port, repository, tag);
}

export function buildPushCommands(ip: string, port: number, repository: string, tag: string): CommandStep[] {
  return buildManualCommands('push', ip, port, repository, tag);
}

/** 步骤标题翻译（`translate` 由调用方传入 i18n 的 `t`，保持本模块零依赖） */
export function commandStepTitle(
  step: CommandStep,
  translate: (key: string, params?: Record<string, unknown>) => string,
): string {
  return translate(step.titleKey, step.titleParams);
}

/**
 * 将命令步骤拼成可复制的纯文本（含注释标题）。
 *
 * @param steps 命令步骤
 * @param translate i18n 翻译函数（组件层传入 `useI18n().t`）
 */
export function buildPlainText(
  steps: CommandStep[],
  translate: (key: string, params?: Record<string, unknown>) => string,
): string {
  const commands = steps
    .map((s) => `# ${commandStepTitle(s, translate)}\n${s.command}`)
    .join('\n\n');
  const cleanup = steps.some((step) => step.titleKey.endsWith('.stop'))
    ? 'trap \'if [ -n "${IH_SOCAT_PID:-}" ]; then kill "$IH_SOCAT_PID" 2>/dev/null || true; fi\' EXIT\n'
    : '';
  return `bash -e -c ${quote(cleanup + commands)}`;
}