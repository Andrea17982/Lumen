// The page's main content for Moli observations: the one visible `main` (or `[role=main]`), else
// the one visible `article`, else the body without navigation, footers and its top header.
// Visible dialogs, alerts and live regions anywhere on the page are always kept, so the agent
// sees what a control it can click will confirm. Returns { node, scope }: a detached copy and
// which root it came from (incremental diffs compare only like with like), or null when nothing
// readable is left.
function moliMainContent() {
    if (!document.body) return null;

    // Moli computes no layout for new nodes, so visibility comes from attributes and styles.
    const shown = element => {
        if (element.closest('[hidden],[aria-hidden="true"],[inert]')) return false;
        for (let e = element; e; e = e.parentElement) {
            const style = getComputedStyle(e);
            if (style.display === 'none' || style.visibility === 'hidden') return false;
        }
        return true;
    };
    const readable = element => element.textContent.trim() ||
        element.querySelector('input, button, select, textarea');
    const only = selector => {
        const found = Array.from(document.querySelectorAll(selector)).filter(e => shown(e) && readable(e));
        return found.length === 1 ? found[0] : null;
    };
    const original = only('main, [role="main"]') || only('article') || document.body;
    const scope = original === document.body ? 'body' : original.tagName.toLowerCase();
    const copy = original.cloneNode(true);
    copy.querySelectorAll('script, style, noscript, template, nav, footer, [role="navigation"], [role="contentinfo"]')
        .forEach(element => element.remove());
    if (original === document.body) {
        copy.querySelectorAll(':scope > header, [role="banner"]').forEach(element => element.remove());
    }
    const urgent = Array.from(document.querySelectorAll(
        'dialog[open], [role="dialog"], [role="alertdialog"], [role="alert"], [aria-live]'));
    for (const element of urgent) {
        if (original.contains(element) || urgent.some(other => other !== element && other.contains(element))) continue;
        if (!shown(element) || !element.textContent.trim()) continue;
        const kept = element.cloneNode(true);
        kept.querySelectorAll('script, style, noscript, template').forEach(e => e.remove());
        copy.append(kept);
    }

    const links = new Set();
    for (const link of copy.querySelectorAll('a[href]')) {
        if (links.has(link.href) || links.size >= 100) {
            link.removeAttribute('href');
        } else {
            links.add(link.href);
        }
    }
    return readable(copy) ? { node: copy, scope } : null;
}
