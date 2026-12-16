// Enables the Pro buttons only when config.js names a clean HTTPS store page.
(() => {
  const raw = String(window.LUMEN_STORE?.purchaseUrl ?? '').trim();
  let url = null;
  try {
    const parsed = new URL(raw);
    if (parsed.protocol === 'https:' && parsed.hostname && !parsed.username && !parsed.password) url = parsed.href;
  } catch {}
  const buttons = document.querySelectorAll('[data-buy]');
  if (!url) return;
  for (const button of buttons) {
    const link = document.createElement('a');
    link.className = button.className;
    link.href = url;
    link.textContent = 'Get Lumen Pro';
    link.rel = 'noopener';
    button.replaceWith(link);
  }
  for (const note of document.querySelectorAll('[data-buy-note]')) {
    note.textContent = 'Opens Polar checkout. 10 €/year or 19 € once, up to 4 PCs. 14-day refund.';
  }
})();
