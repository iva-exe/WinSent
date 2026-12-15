<script>
	import { posuvne } from '$lib/posuvne.js';
	// Dev tools → Systémové knihovny: Visual C++, .NET, DirectX, Vulkan,
	// zvuk a vstup, WebView2… Jen přehled toho, co v systému je a v jaké
	// verzi — z registru a z verzí knihoven v System32 (64bitové)
	// a SysWOW64 (32bitové). Nic se nespouští ani neinstaluje.
	import { onMount } from 'svelte';
	import { Braces, Layers, MonitorCog, Gamepad2, Box, CircleCheck, CircleMinus } from 'lucide-svelte';
	import { systemove, nacistSystemove, kdyzViditelne } from '$lib/devdata.svelte.js';
	import DevSekce from '$lib/DevSekce.svelte';
	import { openMenu, akceKopirovat } from '$lib/itemmenu.svelte.js';

	function menuPolozky(e, it, z = null) {
		const v = z?.version ?? it.entries.find((x) => x.version)?.version ?? null;
		openMenu(e, {
			title: it.name,
			subtitle: z?.arch ? `${z.arch} · ${v ?? 'bez verze'}` : (v ?? ''),
			hledat: [it.name],
			items: [akceKopirovat(it.name), v && akceKopirovat(v, 'Kopírovat verzi')]
		});
	}

	const IKONY = { cpp: Braces, dotnet: Layers, grafika: MonitorCog, zvuk: Gamepad2, ostatni: Box };

	let kategorie = $derived(systemove.dto?.categories ?? []);
	let vybrana = $derived(kategorie.find((k) => k.id === systemove.vybrana) ?? kategorie[0] ?? null);

	const pritomno = (k) => k.items.filter((i) => i.entries.length).length;

	onMount(() => kdyzViditelne(() => nacistSystemove(false)));
</script>

{#if systemove.chyba}
	<p class="empty">Systémové knihovny nejde zjistit: {systemove.chyba}</p>
{:else}
	<div class="cols">
		<ul class="list" use:posuvne={{ vyber: '.row.active', druh: 'radek' }}>
			{#if !kategorie.length}
				<li class="empty-row label-tech">čtu registr a verze knihoven…</li>
			{:else}
				<li class="grp-head label-tech">Kategorie</li>
			{/if}
			{#each kategorie as k (k.id)}
				{@const Ik = IKONY[k.id] ?? Box}
				<li>
					<button
						class="row"
						class:active={vybrana?.id === k.id}
						onclick={() => (systemove.vybrana = k.id)}
					>
						<span class="s-ico"><Ik size={18} /></span>
						<span class="row-main">
							<span class="row-title">{k.name}</span>
							<span class="row-pub">{pritomno(k)} z {k.items.length} v systému</span>
						</span>
					</button>
				</li>
			{/each}
		</ul>

		<section class="detail">
			<div class="d-horni">
				{#if vybrana}
					{@const Ik = IKONY[vybrana.id] ?? Box}
					<div class="d-head">
						<span class="s-ico big"><Ik size={28} /></span>
						<div class="d-title">
							<h2>{vybrana.name}</h2>
						</div>
					</div>
					<p class="s-about">{vybrana.about}</p>
					<DevSekce id="system:{vybrana.id}" title="Součásti" count="{pritomno(vybrana)} z {vybrana.items.length}">
					<ul class="s-items">
						{#each vybrana.items as it, n (n)}
							<li class="s-item" class:missing={!it.entries.length} oncontextmenu={(e) => menuPolozky(e, it)}>
								<span class="s-state">
									{#if it.entries.length}
										<CircleCheck size={15} />
									{:else}
										<CircleMinus size={15} />
									{/if}
								</span>
								<span class="s-main">
									<span class="s-name">{it.name}</span>
									{#if it.about}<span class="s-desc">{it.about}</span>{/if}
								</span>
								<span class="s-ver">
									{#if !it.entries.length}
										<span class="s-none">není</span>
									{:else}
										{#each it.entries as e, j (j)}
											<span class="s-entry" title={e.note ?? ''} oncontextmenu={(ev) => menuPolozky(ev, it, e)} role="note">
												{#if e.arch}<span class="s-arch a-{e.arch}">{e.arch}</span>{/if}
												<span class="mono">{e.version ?? 'bez verze'}</span>
												{#if e.note}<span class="s-note">{e.note}</span>{/if}
											</span>
										{/each}
									{/if}
								</span>
							</li>
						{/each}
					</ul>
					<p class="legend">
						x64 / arm64 = pro 64bitové programy (System32) · x86 = pro 32bitové programy (SysWOW64) —
						i na 64bitových Windows je potřeba obojí · zdroj: registr a verze souborů, nic se nespouští
					</p>
					</DevSekce>
				{:else}
					<div class="d-none-sel"><p>načítám…</p></div>
				{/if}
			</div>
		</section>
	</div>
{/if}

<style>
	.s-ico {
		color: var(--text-dim);
		display: inline-grid;
		place-items: center;
		flex: none;
	}
	.s-ico.big {
		color: var(--text);
	}
	.s-about {
		margin: -4px 0 14px;
		font-size: var(--fs-md);
		color: var(--text-dim);
		line-height: 1.5;
		max-width: 80ch;
	}
	.s-items {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
	}
	.s-item {
		display: flex;
		align-items: flex-start;
		gap: 10px;
		padding: 7px 4px;
		border-bottom: 1px dashed var(--border);
	}
	.s-state {
		color: var(--ok);
		padding-top: 2px;
		flex: none;
	}
	.missing .s-state {
		color: var(--text-faint);
	}
	.s-main {
		display: flex;
		flex-direction: column;
		min-width: 0;
		flex: 1 1 45%;
	}
	.s-name {
		font-size: var(--fs-md);
		color: var(--text);
	}
	.missing .s-name {
		color: var(--text-dim);
	}
	.s-desc {
		font-size: var(--fs-xs);
		color: var(--text-faint);
		line-height: 1.4;
	}
	.s-ver {
		flex: 1 1 55%;
		display: flex;
		flex-wrap: wrap;
		justify-content: flex-end;
		gap: 4px 6px;
		min-width: 0;
	}
	.s-entry {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		font-size: var(--fs-sm);
		color: var(--text-dim);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		padding: 1px 7px;
		background: var(--surface);
		max-width: 100%;
		min-width: 0;
	}
	.s-arch {
		font-family: var(--font-mono);
		font-size: var(--fs-3xs);
		text-transform: uppercase;
		letter-spacing: 0.05em;
		color: var(--net-down);
	}
	.s-arch.a-x86 {
		color: var(--net-up);
	}
	.s-note {
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		min-width: 0;
	}
	.s-none {
		font-size: var(--fs-sm);
		color: var(--text-faint);
	}
</style>
