// Posuvné zvýraznění vybrané položky: místo přebarvení dvou tlačítek
// přejede jedno pozadí z předchozí položky na novou.
//
//   <div class="seg" use:posuvne>                     přepínač
//   <ul class="list" use:posuvne={{ vyber: '.row.active', druh: 'radek' }}>
//
// Vybranou položku dál určuje třída, kterou dává stránka; akce ji jen
// sleduje. Vzhled je v app.css (.posuvne-*).
const VYBER = '.active, .on';

export function posuvne(obal, { vyber = VYBER, druh = 'seg' } = {}) {
	const pruh = document.createElement('div');
	pruh.className = `posuvne posuvne-${druh}`;
	pruh.setAttribute('aria-hidden', 'true');
	obal.classList.add('posuvne-obal');
	obal.appendChild(pruh);

	let vybrana = null;
	let naposled = '';

	function srovnej() {
		const el = obal.querySelector(vyber);
		const jina = el !== vybrana;
		if (jina) {
			vybrana?.removeAttribute('data-vybrano');
			el?.setAttribute('data-vybrano', '');
		}
		// Animuje se jen přechod mezi dvěma položkami. První výběr,
		// přeřazený seznam a změna velikosti skočí rovnou na místo.
		const animovat = jina && !!vybrana?.isConnected && !!el;
		vybrana = el;
		if (ro && jina) {
			ro.disconnect();
			ro.observe(obal);
			if (el) ro.observe(el);
		}
		if (!el) {
			pruh.style.opacity = '0';
			naposled = '';
			return;
		}
		const o = obal.getBoundingClientRect();
		const r = el.getBoundingClientRect();
		const x = r.left - o.left - obal.clientLeft + obal.scrollLeft;
		const y = r.top - o.top - obal.clientTop + obal.scrollTop;
		// Na stejném místě se nesahá na nic. ResizeObserver se po novém
		// pozorování ozve vždycky, hned v témže snímku — vypnutí přechodu
		// by tu rozjetou animaci zrušilo a pozadí by skočilo.
		const misto = [x, y, r.width, r.height].map(Math.round).join();
		if (misto === naposled) return;
		naposled = misto;
		pruh.style.transition = animovat ? '' : 'none';
		pruh.style.opacity = '1';
		pruh.style.borderRadius = getComputedStyle(el).borderRadius;
		pruh.style.width = `${r.width}px`;
		pruh.style.height = `${r.height}px`;
		pruh.style.transform = `translate(${x}px, ${y}px)`;
	}

	const ro = new ResizeObserver(() => srovnej());
	// Třída = jiný výběr, childList = přeřazený nebo sbalený seznam.
	// Vlastní atribut data-vybrano se schválně nesleduje.
	const mo = new MutationObserver(srovnej);
	mo.observe(obal, {
		subtree: true,
		childList: true,
		attributes: true,
		attributeFilter: ['class']
	});
	ro.observe(obal);
	srovnej();

	return {
		destroy() {
			mo.disconnect();
			ro.disconnect();
			pruh.remove();
		}
	};
}
