import { apiBases, jsonResponse, retryReadFetch } from './http-client.js';
import { isRuntimeAuthError, withRuntimeToken } from './vos-auth.js';
export function runtimeTransport(kind, authentication) {
    const root = apiBases(location.pathname).scheduler + kind + '/runtime/';
    let activeUpload;
    function checkResponse(envelope, path) {
        const payload = envelope;
        if (payload?.code !== 0 && !(path === 'service-health' && payload?.code === 'OK'))
            throw Object.assign(new Error(payload?.msg || payload?.category || 'Service request failed'), { code: payload?.code, data: payload?.data });
        return payload.data;
    }
    async function request(path, body, method = 'GET') {
        try {
            return await withRuntimeToken(async (token) => {
                const headers = new Headers({ Authorization: 'Bearer ' + token });
                if (body !== undefined)
                    headers.set('Content-Type', 'application/json');
                const response = await retryReadFetch(root + path, {
                    method, headers, body: body === undefined ? undefined : JSON.stringify(body), cache: 'no-store',
                });
                return checkResponse(await jsonResponse(response), path);
            }, method === 'GET');
        }
        catch (error) {
            if (isRuntimeAuthError(error))
                authentication();
            throw error;
        }
    }
    async function upload(path, body, progress) {
        try {
            return await withRuntimeToken(token => new Promise((resolve, reject) => {
                const xhr = new XMLHttpRequest();
                activeUpload = xhr;
                xhr.open('POST', root + path);
                xhr.setRequestHeader('Authorization', 'Bearer ' + token);
                xhr.responseType = 'json';
                xhr.upload.onprogress = event => {
                    if (event.lengthComputable && event.total > 0)
                        progress(Math.round(event.loaded * 100 / event.total));
                };
                xhr.onload = () => {
                    if (xhr.status < 200 || xhr.status >= 300) {
                        reject(Object.assign(new Error(xhr.response?.msg || 'HTTP ' + xhr.status), { status: xhr.status, code: xhr.response?.code }));
                        return;
                    }
                    try {
                        resolve(checkResponse(xhr.response, path));
                    }
                    catch (error) {
                        reject(error);
                    }
                };
                xhr.onerror = () => reject(new Error('Archive upload failed'));
                xhr.onabort = () => reject(new Error('Archive upload canceled'));
                xhr.onloadend = () => { if (activeUpload === xhr)
                    activeUpload = undefined; };
                xhr.send(body);
            }), false);
        }
        catch (error) {
            if (isRuntimeAuthError(error))
                authentication();
            throw error;
        }
    }
    async function stream(path, signal, onChunk) {
        const response = await withRuntimeToken(async (token) => {
            const response = await fetch(root + path, { headers: { Authorization: 'Bearer ' + token, Accept: 'text/event-stream' }, signal, cache: 'no-store' });
            if (!response.ok)
                await jsonResponse(response);
            return response;
        }, true);
        const reader = response.body?.getReader();
        if (!reader)
            throw new Error('Stream response has no body');
        const decoder = new TextDecoder();
        try {
            for (;;) {
                const { done, value } = await reader.read();
                const chunk = done ? decoder.decode() : decoder.decode(value, { stream: true });
                if (chunk)
                    onChunk(chunk);
                if (done)
                    break;
            }
        }
        finally {
            await reader.cancel().catch(() => { });
        }
    }
    return { request, upload, stream, dispose: () => activeUpload?.abort() };
}
