// Chování potvrzovacího dialogu: Esc zavře, fokus zůstane uvnitř
// a po zavření se vrátí, odkud přišel.
//
// Použití: <div class="dlg" role="dialog" use:dialog={zavri}>
// `zavri` smí být null, dokud akce běží a zavřít ji nejde.
export function dialog(node, zavri) {
	const odkud = document.activeElement;
	node.setAttribute('aria-modal', 'true');
	node.tabIndex = -1;
	node.style.outline = 'none';
	// Fokus na dialog, ne na tlačítko: Enter nesmí potvrdit mazání.
	node.focus();

	function klavesa(e) {
		if (e.key === 'Escape') {
			e.stopPropagation();
			e.preventDefault();
			zavri?.();
			return;
		}
		if (e.key !== 'Tab') return;
		const p = [...node.querySelectorAll('button, input, select, textarea, a[href]')].filter(
			(x) => !x.disabled
		);
		if (!p.length) return e.preventDefault();
		const a = document.activeElement;
		if (e.shiftKey ? a === p[0] || a === node : a === p.at(-1)) {
			e.preventDefault();
			p.at(e.shiftKey ? -1 : 0).focus();
		} else if (!node.contains(a)) {
			e.preventDefault();
			p[0].focus();
		}
	}
	// Na okně a v zachytávání: fokus mohl mezitím utéct mimo dialog.
	addEventListener('keydown', klavesa, true);
	return {
		update: (z) => (zavri = z),
		destroy() {
			removeEventListener('keydown', klavesa, true);
			odkud?.focus?.();
		}
	};
}
