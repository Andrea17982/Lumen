function moliMainContent() {
    if (!document.body) return null;

    const readable = element => element.textContent.trim() ||
        element.querySelector('input, button, select, textarea');
    const main = Array.from(document.querySelectorAll('main, [role="main"]')).find(readable);
    const articles = document.querySelectorAll('article');
    const original = main || (articles.length === 1 && readable(articles[0])
        ? articles[0] : document.body);
    const copy = original.cloneNode(true);
    const noise = [
        'script', 'style', 'noscript', 'template', 'nav', 'footer',
        '[role="navigation"]', '[role="contentinfo"]', '#cookie-banner',
        '#cookie-notice', '[role="dialog"][aria-label*="cookie" i]',
    ];
    copy.querySelectorAll(noise.join(',')).forEach(element => element.remove());
    if (original === document.body) {
        copy.querySelectorAll(':scope > header, [role="banner"]').forEach(element => element.remove());
    }

    const kept = new Set();
    for (const link of copy.querySelectorAll('a[href]')) {
        if (kept.has(link.href) || kept.size >= 100) {
            link.removeAttribute('href');
        } else {
            kept.add(link.href);
        }
    }
    return readable(copy) ? copy : null;
}
