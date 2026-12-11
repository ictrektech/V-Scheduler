import { apiBases, authenticatedFetch, jsonResponse } from './http-client.js';
import { getVOSBearerToken, clearCachedVOSBearerToken } from './vos-auth.js';
export async function gatewayRequest(path, body, method, vosOnly = false) {
    const response = await authenticatedFetch(apiBases(location.pathname).gateway + path, {
        method: method || (body === undefined ? 'GET' : 'POST'),
        headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body)
    }, { token: async () => await getVOSBearerToken() || (vosOnly ? null : localStorage.getItem('v-router-key')), clearToken: clearCachedVOSBearerToken });
    return jsonResponse(response);
}
