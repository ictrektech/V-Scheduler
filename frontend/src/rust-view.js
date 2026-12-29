import {readingPosition} from './reading-position.js';
import { browserOperation, loadBrowserRust } from './gateway/playground-stream.js';
// Number inputs expose no selectionStart. Keep the live editor and its
// ancestor chain connected, including the modal, while updating dependent UI.
function patchEditor(host, html, editor, typing) {
    const key = editor.dataset.focus;
    if (!key || (!typing && editor.type !== 'number') || editor !== document.activeElement ||
        !(editor instanceof HTMLInputElement || editor instanceof HTMLTextAreaElement)) return false;
    const template = document.createElement('template');
    template.innerHTML = html;
    const matches = Array.from(template.content.querySelectorAll('[data-focus]'))
        .filter(node => node.dataset.focus === key && node.dataset.action === editor.dataset.action
            && node.dataset.operation === editor.dataset.operation && node.type === editor.type);
    if (matches.length !== 1) return false;
    let fresh = matches[0];
    // A reference/variant request can finish between two keystrokes.
    // Preserve the editor for unrelated replies, but respect deliberate
    // value changes such as clearing a search or selecting another card.
    if (!typing && fresh.value !== editor.value &&
        !(editor.type === 'number' && fresh.valueAsNumber === editor.valueAsNumber))
        return false;
    const path = [];
    for (let live = editor; live !== host; live = live.parentNode) {
        if (!fresh || live.nodeName !== fresh.nodeName) return false;
        path.push([live, fresh]);
        fresh = fresh.parentNode;
    }
    if (fresh !== template.content) return false;
    for (const [live, next] of path) {
        for (const attr of live.getAttributeNames()) {
            if (!next.hasAttribute(attr) && attr !== 'open' && attr !== 'value')
                live.removeAttribute(attr);
        }
        for (const attr of next.attributes) {
            if (attr.name !== 'value' && live.getAttribute(attr.name) !== attr.value)
                live.setAttribute(attr.name, attr.value);
        }
        // Leave identical siblings in place (file controls, scroll and undo).
        for (const before of [true, false]) {
            const side = before ? 'previousSibling' : 'nextSibling';
            let cursor = live[side];
            let incoming = next[side];
            let edge = live;
            while (incoming) {
                const following = incoming[side];
                if (cursor && cursor.isEqualNode(incoming)) {
                    edge = cursor;
                    cursor = cursor[side];
                } else {
                    if (before) edge.before(incoming);
                    else edge.after(incoming);
                    edge = incoming;
                }
                incoming = following;
            }
            while (cursor) {
                const following = cursor[side];
                cursor.remove();
                cursor = following;
            }
        }
    }
    return true;
}

export function mountRustView(host, name, options) {
    let disposed = false;
    let update;
    let keys = [];
    let state;
    let markup = '';
    const files = new Map();
    const timeouts = new Set();
    let stream;
    // Polling continues during editing. Only defer the DOM replacement, never
    // replay effects or let an older response repaint after a user action.
    let deferred;
    let quietUntil = 0;
    let composing = false;
    function interacting() {
        quietUntil = performance.now() + 1200;
    }
    function composition(event) {
        composing = event.type === 'compositionstart';
        interacting();
        if (!composing)
            change(event);
    }
    function busy() {
        const selection = window.getSelection();
        const active = document.activeElement;
        // A closed range picker keeps focus after selection. Do not freeze
        // the charts until the user happens to click somewhere else.
        const rangeClosed = active?.dataset.action === 'metric_range'
            && CSS.supports('selector(select:open)') && !active.matches(':open');
        return performance.now() < quietUntil || host.matches(':active')
            || (selection && !selection.isCollapsed && host.contains(selection.anchorNode))
            || (!rangeClosed && host.contains(active) && active.matches('input:not([type=checkbox]):not([type=radio]):not([type=button]), textarea, select, [contenteditable]'));
    }
    function present(reply, background, editor) {
        if (disposed) return;
        if (reply.html !== markup && (composing || (background && busy()))) {
            deferred = window.setTimeout(() => present(reply, background), 350);
            return;
        }
        const restore = background && reply.html !== markup ? readingPosition(host) : null;
        if (reply.html !== markup) {
            const previous = host.contains(document.activeElement) ? document.activeElement : undefined;
            const focus = previous?.dataset.focus;
            const range = previous instanceof HTMLInputElement || previous instanceof HTMLTextAreaElement
                ? [previous.selectionStart, previous.selectionEnd, previous.selectionDirection]
                : null;
            const scrollTop = previous?.scrollTop;
            const scrollLeft = previous?.scrollLeft;
            const scroll = new Map(Array.from(host.querySelectorAll('[data-scroll]'))
                .map(element => [element.dataset.scroll, [element.scrollTop, element.scrollLeft, element.hasAttribute("data-follow") && element.scrollHeight - element.scrollTop - element.clientHeight < 4]]));
            const disclosures = new Map(Array.from(host.querySelectorAll('details[data-disclosure]'))
                .map(element => [element.dataset.disclosure, element.open]));
            const kept = previous && patchEditor(host, reply.html, previous, editor === previous);
            if (!kept) host.innerHTML = reply.html;
            markup = reply.html;
            host.querySelectorAll('[data-private-field]').forEach(input => {
                if (!kept || input !== previous) input.value = reply.privateFields?.[input.dataset.privateField ?? ''] ?? '';
            });
            host.querySelectorAll('dialog[data-modal]').forEach(dialog => dialog.showModal());
            host.querySelectorAll('input[type=file][data-file]').forEach(input => {
                const selected = files.get(input.dataset.file ?? '');
                if (selected) {
                    const transfer = new DataTransfer();
                    transfer.items.add(selected);
                    input.files = transfer.files;
                }
            });
            host.querySelectorAll('details[data-disclosure]').forEach(element => {
                if (disclosures.has(element.dataset.disclosure))
                    element.open = disclosures.get(element.dataset.disclosure);
            });
            options.receive?.(state);
            host.querySelectorAll('[data-scroll]').forEach(element => {
                const position = scroll.get(element.dataset.scroll);
                if (position?.[2] || (!position && element.hasAttribute("data-follow")))
                    element.scrollTo(position?.[1] ?? 0, element.scrollHeight);
                else if (position)
                    element.scrollTo(position[1], position[0]);
            });
            if (focus && !kept) {
                const next = Array.from(host.querySelectorAll('[data-focus]'))
                    .find(element => element.dataset.focus === focus);
                next?.focus({ preventScroll: true });
                if (range && range[0] !== null && range[1] !== null && (next instanceof HTMLInputElement || next instanceof HTMLTextAreaElement)) {
                    next.setSelectionRange(range[0], range[1], range[2] ?? undefined);
                }
                if (next && scrollTop !== undefined)
                    next.scrollTop = scrollTop;
                if (next && scrollLeft !== undefined && next.value === previous.value)
                    next.scrollLeft = scrollLeft;
            }
        }
        else
            options.receive?.(state);
        if (options.dateLocale) {
            const formatter = new Intl.DateTimeFormat(options.dateLocale(), options.dateFormat ?? { dateStyle: 'short', timeStyle: 'short' });
            const times = host.querySelectorAll('time[data-unix]');
            if (times.length) {
                const clock = new Intl.DateTimeFormat(options.dateLocale(), {
                    month:'2-digit', day:'2-digit', hour:'2-digit', minute:'2-digit', second:'2-digit', hourCycle:'h23'
                });
                for (const time of times) {
                    const instant = new Date(Number(time.dataset.unix) * 1000);
                    if (!Number.isFinite(instant.getTime())) continue;
                    time.dateTime = instant.toISOString();
                    time.textContent = clock.format(instant);
                }
            }
            host.querySelectorAll('time[data-local-date]').forEach(element => {
                const instant = new Date(element.dateTime);
                if (Number.isFinite(instant.getTime()))
                    element.textContent = formatter.format(instant);
            });
        }
        restore?.();
    }
    function dispatch(event, background = event.type === 'poll', editor) {
        if (disposed || !update)
            return;
        try {
            const labels = Object.fromEntries(keys.map(key => [key, options.translate(key)]));
            const reply = update(JSON.stringify({ state, event, labels, context: options.context?.(event) }));
            state = reply.state;
            window.clearTimeout(deferred);
            present(reply, background, editor);
            for (const effect of reply.effects)
                void perform(effect, background);
        }
        catch {
            options.failed();
        }
    }
    async function perform(effect, background) {
        if (effect.kind === 'stop_stream') {
            stream?.abort();
            stream = undefined;
            return;
        }
        if (effect.kind === 'stream') {
            stream?.abort();
            const active = new AbortController();
            stream = active;
            try {
                if (!options.stream)
                    throw new Error('Stream transport unavailable');
                await options.stream(effect.path, active.signal, chunk => {
                    if (stream === active)
                        dispatch({ ...effect.event, value: chunk, ok: true });
                });
                if (stream === active)
                    dispatch({ ...effect.event, done: true, ok: true });
            }
            catch (error) {
                if (stream === active)
                    dispatch({ ...effect.event, done: true, ok: false, value: error instanceof Error ? error.message : String(error) });
            }
            finally {
                if (stream === active)
                    stream = undefined;
            }
            return;
        }
        if (effect.kind === 'delay') {
            const timer = window.setTimeout(() => {
                timeouts.delete(timer);
                const pattern = effect.form ? '#' + CSS.escape(effect.form) : undefined;
                const ok = !pattern || host.querySelector(pattern)?.checkValidity() === true;
                dispatch({ ...effect.event, ok }, background);
            }, effect.milliseconds);
            timeouts.add(timer);
            return;
        }
        if (effect.kind === 'notify') {
            options.notify?.(effect.name, effect.value);
            return;
        }
        if (effect.kind === 'download') {
            const url = URL.createObjectURL(new Blob([effect.text], { type: effect.mime }));
            const link = document.createElement('a');
            link.href = url;
            link.download = effect.filename;
            link.click();
            window.setTimeout(() => URL.revokeObjectURL(url), 1000);
            return;
        }
        if (effect.kind === 'clear_file') {
            files.delete(effect.slot);
            host.querySelectorAll('input[type=file][data-file]').forEach(input => {
                if (input.dataset.file === effect.slot)
                    input.value = '';
            });
            return;
        }
        try {
            let value;
            let ok = true;
            if (effect.kind === 'request' && options.request)
                value = await options.request(effect.path, effect.body, effect.method, effect.headers);
            else if (effect.kind === 'request')
                throw new Error('Missing request transport');
            else if (effect.kind === 'requests') {
                const request = options.request;
                if (!request)
                    throw new Error('Missing request transport');
                value = await Promise.all(effect.requests.map(async ({ path, optional }) => {
                    try {
                        return await request(path);
                    }
                    catch (error) {
                        if (!optional || error?.status === 401)
                            throw error;
                        return null;
                    }
                }));
            }
            else if (effect.kind === 'upload') {
                const file = files.get(effect.slot);
                if (!file || !options.request)
                    throw new Error('Missing upload input');
                const body = new FormData();
                body.set(effect.field, file);
                for (const [name, value] of Object.entries(effect.fields))
                    body.set(name, value);
                value = options.upload
                    ? await options.upload(effect.path, body, percent => {
                        if (effect.progress_event)
                            dispatch({ ...effect.progress_event, value: percent });
                    })
                    : await options.request(effect.path, body, 'POST');
            }
            else if (effect.kind === 'copy')
                await navigator.clipboard.writeText(effect.text);
            else if (effect.kind === 'confirm')
                ok = window.confirm(effect.text);
            else if (effect.kind === 'focus') {
                const target = host.querySelector('#' + CSS.escape(effect.target));
                target?.focus({ preventScroll: true });
                target?.scrollIntoView({ block: effect.block ?? 'start' });
            }
            dispatch({ ...effect.event, ...{ ok, value } }, background);
        }
        catch (error) {
            const failure = error;
            const result = { ok: false, code: failure?.code, status: failure?.status, session: failure?.session, request_id: failure?.requestId,
                message: options.errorMessage?.(error) ?? (options.detailErrors ? failure?.message : undefined), data: options.detailErrors ? failure?.data : undefined };
            dispatch({ ...effect.event, ...result, ...options.errorFlags?.(error) }, background);
        }
    }
    function click(event) {
        const target = event.target instanceof Element ? event.target.closest('button[data-action],a[data-action],[data-self][data-action]') : null;
        if (!target || !host.contains(target) || (target instanceof HTMLButtonElement && target.disabled)
            || (target.hasAttribute('data-self') && event.target !== target))
            return;
        if (target instanceof HTMLAnchorElement) {
            if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey)
                return;
            event.preventDefault();
        }
        dispatch({ type: target.dataset.action ?? '', value: target.dataset.value, image: target.dataset.image, action: target.dataset.operation });
    }
    function change(event) {
        if (composing || event.isComposing) return;
        const target = event.target;
        if (!(target instanceof HTMLSelectElement || target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement))
            return;
        if (!target.dataset.action || (target.dataset.event || 'change') !== (event.type === 'compositionend' ? 'input' : event.type))
            return;
        if (target instanceof HTMLInputElement && target.type === 'file' && target.dataset.file) {
            const file = target.files?.[0];
            if (file)
                files.set(target.dataset.file, file);
            else
                files.delete(target.dataset.file);
            dispatch({ type: target.dataset.action, value: file ? { name: file.name, size: file.size } : null });
            return;
        }
        const checkbox = target instanceof HTMLInputElement && target.type === 'checkbox';
        const number = target instanceof HTMLInputElement && target.type === 'number';
        const value = target instanceof HTMLSelectElement && target.multiple ? Array.from(target.selectedOptions, option => option.value)
            : checkbox && target.dataset.value === undefined ? target.checked
                : number ? (target.value === '' ? null : target.valueAsNumber)
                    : target.dataset.value ?? target.value;
        dispatch({ type: target.dataset.action, value, image: target.dataset.image, action: target.dataset.operation },
            false, event.type === 'change' ? undefined : target);
    }
    function submit(event) {
        const form = event.target;
        if (!(form instanceof HTMLFormElement) || !form.dataset.submit)
            return;
        event.preventDefault();
        dispatch({ type: form.dataset.submit });
    }
    function cancel(event) {
        const dialog = event.target;
        if (!(dialog instanceof HTMLDialogElement) || !dialog.dataset.cancel)
            return;
        event.preventDefault();
        dispatch({ type: dialog.dataset.cancel });
    }
    host.addEventListener('compositionstart', composition);
    host.addEventListener('compositionend', composition);
    host.addEventListener('pointerdown', interacting);
    host.addEventListener('scroll', interacting, true);
    host.addEventListener('click', click);
    host.addEventListener('change', change);
    host.addEventListener('input', change);
    host.addEventListener('submit', submit);
    host.addEventListener('cancel', cancel, true);
    const timer = options.pollMs ? window.setInterval(() => dispatch({ type: 'poll' }), options.pollMs) : undefined;
    void loadBrowserRust().then(instance => {
        if (disposed)
            return;
        update = browserOperation(instance, name);
        keys = update(JSON.stringify({ event: { type: 'labels' } }));
        dispatch({ type: 'load' });
    }).catch(() => { if (!disposed)
        options.failed(); });
    return {
        dispatch,
        localize: () => dispatch({ type: 'localize' }),
        refresh: () => dispatch({ type: 'refresh' }),
        dispose() {
            disposed = true;
            window.clearTimeout(deferred);
            host.removeEventListener('compositionstart', composition);
            host.removeEventListener('compositionend', composition);
            host.removeEventListener('pointerdown', interacting);
            host.removeEventListener('scroll', interacting, true);
            host.removeEventListener('click', click);
            host.removeEventListener('change', change);
            host.removeEventListener('input', change);
            host.removeEventListener('submit', submit);
            host.removeEventListener('cancel', cancel, true);
            stream?.abort();
            timeouts.forEach(timer => window.clearTimeout(timer));
            files.clear();
            window.clearInterval(timer);
        },
    };
}
