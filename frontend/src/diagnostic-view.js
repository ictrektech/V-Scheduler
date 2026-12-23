import { clearDiagnostics, diagnosticSnapshot, subscribeDiagnostics } from './diagnostics.js';
import { browserOperation, loadBrowserRust } from './gateway/playground-stream.js';
const names = {
    VOS_JWT_NOT_YET_VALID: '登录凭据尚未生效，请核对设备时间后重新登录',
    VOS_JWT_EXPIRED: '平台登录凭据已过期，自动恢复',
    VOS_AUTH_REFRESHED: '应用登录凭据已自动刷新',
    VOS_AUTH_RECOVERY_FAILED: '认证恢复暂未完成，将自动重试',
    VOS_OIDC_STATE_MISMATCH: '授权状态不匹配，已拒绝使用该凭据',
    AUTH_REQUEST_RETRY: '认证请求正在自动重试',
    AUTH_REQUEST_REJECTED: '认证尚未恢复，已保留页面内容',
    VOS_PLATFORM_SESSION_CHANGED: '平台登录状态变化，已更新应用身份',
};
export function mountDiagnosticView(host, t, locale) {
    let active = true;
    let dispose;
    let copyTimer;
    void loadBrowserRust().then(instance => {
        if (!active)
            return;
        const render = browserOperation(instance, 'diagnostic_view');
        const labels = {
            heading: t('诊断日志'), copy: t('复制日志'), clear: t('清空日志'),
            description: t('记录当前浏览器会话的认证恢复和请求重试，仅保存时间、阶段和安全错误码，不记录 token、密钥或原始响应。'),
            empty: t('暂无诊断事件'), time: t('时间'), event: t('事件'), stage: t('阶段'), count: t('次数'),
        };
        host.innerHTML = render(JSON.stringify({ view: 'panel', labels }));
        const copy = host.querySelector('[data-diagnostic-copy]');
        const clear = host.querySelector('[data-diagnostic-clear]');
        const body = host.querySelector('[data-diagnostic-rows]');
        copy.onclick = async () => {
            try {
                await navigator.clipboard.writeText(JSON.stringify(diagnosticSnapshot(), null, 2));
                if (!active)
                    return;
                copy.textContent = t('已复制');
                clearTimeout(copyTimer);
                copyTimer = setTimeout(() => copy.textContent = labels.copy, 2000);
            }
            catch {
                copy.textContent = labels.copy;
            }
        };
        clear.onclick = clearDiagnostics;
        dispose = subscribeDiagnostics(rows => {
            const scroll = body.querySelector('.diagnostic-scroll')?.scrollLeft || 0;
            body.innerHTML = render(JSON.stringify({ labels, rows: rows.map(row => ({
                    code: row.code, stage: row.stage, count: row.count,
                    event: t(names[row.code] || row.code), time: new Date(row.at).toLocaleString(locale),
                })) }));
            const table = body.querySelector('.diagnostic-scroll');
            if (table)
                table.scrollLeft = scroll;
        });
    }).catch(() => {
        if (active)
            host.textContent = t('加载失败');
    });
    return () => {
        active = false;
        clearTimeout(copyTimer);
        dispose?.();
        host.replaceChildren();
    };
}
