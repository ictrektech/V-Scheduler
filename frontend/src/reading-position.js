// Sample immediately before a background paint, never when a request starts.
// A response must not undo a scroll or a navigation made while it was in flight.
export function readingPosition(host) {
    const page = document.scrollingElement;
    if (!page || !host.isConnected || (!page.scrollTop && !page.scrollLeft)) return;
    const {scrollTop, scrollLeft} = page;
    const scope = host.closest?.('.runtime-workspace') || host;
    const anchors = '[data-reading-anchor]';
    let key, top;
    for (const element of scope.querySelectorAll(anchors)) {
        const rect = element.getBoundingClientRect();
        if (rect.height && rect.top <= 8 && rect.bottom > 0) {
            key = element.dataset.readingAnchor;
            top = rect.top;
        }
    }
    return () => {
        if (!host.isConnected) return;
        const marker = key && scope.querySelector('[data-reading-anchor="' + CSS.escape(key) + '"]');
        const y = marker?.getClientRects().length
            ? page.scrollTop + marker.getBoundingClientRect().top - top : scrollTop;
        if (Math.abs(page.scrollTop - y) > 0.5 || page.scrollLeft !== scrollLeft)
            page.scrollTo({top: y, left: scrollLeft, behavior: 'instant'});
    };
}
