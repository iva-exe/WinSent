<script>
	// Dev tools → Projekty. Seznam místních projektů (hledá je hostitel
	// v indexu souborů služby — žádné procházení disku) a detail: stav
	// gitu, strom souborů se značkami změn a graf historie. Všechno jen
	// čte; git se nikdy nefetchuje, „napřed/pozadu" je proto vůči stavu
	// z posledního fetch, který udělal sám uživatel.
	import { onMount, untrack } from 'svelte';
	import { invoke } from '@tauri-apps/api/core';
	import { FolderGit2, Folder, RefreshCw, GitBranch, FolderSearch } from 'lucide-svelte';
	import DevIkona from '$lib/DevIkona.svelte';
	import DevStrom from '$lib/DevStrom.svelte';
	import DevGitGraf from '$lib/DevGitGraf.svelte';
	import { openMenu, akceKopirovat, akceOtevritUmisteni, oddelovac } from '$lib/itemmenu.svelte.js';
	import {
		projekty,
		nacistProjekty,
		nacistDetail,
		kdyzViditelne,
		STACKY,
		STAV_BARVA,
		STAV_POPIS,
		pocet,
		fmtPred,
		fmtDatum
	} from '$lib/devdata.svelte.js';

	let skupiny = $derived.by(() => {
		const f = projekty.filter.trim().toLowerCase();
		const list = (projekty.dto?.projects ?? []).filter(
			(p) =>
				!f ||
				p.name.toLowerCase().includes(f) ||
				p.path.toLowerCase().includes(f) ||
				p.stacks.some((s) => (STACKY[s]?.label ?? s).toLowerCase().includes(f))
		);
		return [
			{ id: 'git', label: 'Git repozitáře', items: list.filter((p) => p.git) },
			{ id: 'bez', label: 'Bez gitu', items: list.filter((p) => !p.git) }
		].filter((g) => g.items.length);
	});

	let vybrany = $derived((projekty.dto?.projects ?? []).find((p) => p.id === projekty.vybrany) ?? null);
	let detail = $derived(vybrany ? (projekty.detaily.get(vybrany.id) ?? null) : null);
	let nacitaTenhle = $derived(!!vybrany && projekty.nacitaDetail === vybrany.id);

	// Detail se čte při výběru projektu (a jen jednou — pak z paměti).
	$effect(() => {
		const id = vybrany?.id;
		if (id) untrack(() => nacistDetail(id));
	});

	onMount(() => kdyzViditelne(() => nacistProjekty(false)));

	function zmenyText(s) {
		if (!s?.dirty) return '';
		const c = [];
		if (s.staged) c.push(`${s.staged} připraveno`);
		if (s.modified) c.push(`${s.modified} změněno`);
		if (s.untracked) c.push(`${s.untracked} nesledováno`);
		if (s.conflicts) c.push(`${pocet(s.conflicts, 'konflikt', 'konflikty', 'konfliktů')}`);
		return c.join(' · ');
	}

	function vetev(g) {
		if (!g) return '';
		if (g.detached) return g.oid ? `odpojená HEAD ${g.oid.slice(0, 7)}` : 'odpojená HEAD';
		return g.branch ?? '';
	}

	function menuProjektu(e, p) {
		openMenu(e, {
			title: p.name,
			subtitle: p.path,
			hledat: [p.name],
			items: [akceOtevritUmisteni(p.path), oddelovac, akceKopirovat(p.path, 'Kopírovat cestu')]
		});
	}

	async function otevrit(path) {
		try {
			await invoke('open_path', { path });
		} catch {
			/* složka mezitím zmizela */
		}
	}
</script>

{#if projekty.chyba}
	<p class="empty">Projekty nejde najít: {projekty.chyba}</p>
{:else}
	<div class="cols">
		<ul class="list">
			{#if !skupiny.length}
				<li class="empty-row label-tech">
					{#if !projekty.dto}
						hledám projekty v indexu souborů…
					{:else if projekty.filter.trim() && projekty.dto.projects.length}
						hledání „{projekty.filter.trim()}" nic nenašlo
					{:else}
						žádný projekt jsem nenašel
					{/if}
				</li>
			{/if}
			{#each skupiny as g (g.id)}
				<li class="grp-head label-tech">{g.label} · {g.items.length}</li>
				{#each g.items as p (p.id)}
					<li>
						<button
							class="row"
							class:active={projekty.vybrany === p.id}
							onclick={() => (projekty.vybrany = p.id)}
							oncontextmenu={(e) => menuProjektu(e, p)}
						>
							<span class="p-ico">
								{#if p.git}<FolderGit2 size={18} />{:else}<Folder size={18} />{/if}
							</span>
							<span class="row-main">
								<span class="row-title">{p.name}</span>
								<span class="row-pub p-path">{p.path}</span>
								{#if p.stacks.length}
									<span class="p-stacks">
										{#each p.stacks as s (s)}
											<span class="stack" title={STACKY[s]?.label ?? s}>
												<DevIkona toolId={STACKY[s]?.tool ?? ''} size={12} />
												{STACKY[s]?.label ?? s}
											</span>
										{/each}
									</span>
								{/if}
							</span>
							{#if p.git}
								<span class="p-git" title={p.git.error ?? zmenyText(p.git) ?? ''}>
									{#if p.git.error}
										<span class="p-err">!</span>
									{:else}
										<span class="mono p-br">{vetev(p.git)}</span>
										{#if p.git.dirty}
											<span class="dirty-dot" title="Neuložené změny: {zmenyText(p.git)}"></span>
										{/if}
									{/if}
								</span>
							{/if}
						</button>
					</li>
				{/each}
			{/each}
		</ul>

		<section class="detail">
			<div class="d-horni">
				{#if !vybrany}
					<div class="d-none-sel">
						<FolderSearch size={30} />
						{#if projekty.dto && !projekty.dto.projects.length}
							<p>
								V indexu souborů jsem nenašel žádný projekt (Cargo.toml, package.json, pom.xml,
								.git…).
							</p>
						{:else}
							<p>Vyber projekt vlevo — uvidíš stav gitu, soubory a historii.</p>
						{/if}
						{#if projekty.dto?.notes?.length}
							{#each projekty.dto.notes as n, i (i)}
								<p class="note">{n}</p>
							{/each}
						{/if}
					</div>
				{:else}
					<div class="d-head">
						<span class="p-ico big">
							{#if vybrany.git}<FolderGit2 size={28} />{:else}<Folder size={28} />{/if}
						</span>
						<div class="d-title">
							<h2>{vybrany.name}</h2>
							<button class="d-meta m-link mono p-dpath" title="Otevřít v Průzkumníku" onclick={() => otevrit(vybrany.path)}>
								{vybrany.path}
							</button>
						</div>
						{#if vybrany.git}
							<button
								class="refresh"
								class:spinning={nacitaTenhle}
								disabled={nacitaTenhle}
								title="Znovu přečíst stav gitu (jen čtení, nic se nestahuje)"
								onclick={() => nacistDetail(vybrany.id, true)}
							>
								<RefreshCw size={15} />
							</button>
						{/if}
					</div>
					{#if vybrany.stacks.length}
						<div class="p-stacks big">
							{#each vybrany.stacks as s (s)}
								<span class="stack">
									<DevIkona toolId={STACKY[s]?.tool ?? ''} size={14} />
									{STACKY[s]?.label ?? s}
								</span>
							{/each}
						</div>
					{/if}

					{#if projekty.chybaDetailu && !detail}
						<p class="p-warn">{projekty.chybaDetailu}</p>
					{/if}

					{#if vybrany.git}
						<h3 class="sec-h label-tech">Git</h3>
						{#if !detail}
							<p class="p-load">čtu stav repozitáře…</p>
						{:else if detail.git}
							{@const g = detail.git}
							{@const s = g.status}
							{#if s.error}
								<p class="p-warn">{s.error}</p>
							{:else}
								<dl class="facts">
									<dt>Větev</dt>
									<dd>
										<span class="mono"><GitBranch size={13} /> {vetev(s) || '—'}</span>
									</dd>
									<dt>Upstream</dt>
									<dd>
										{#if s.upstream}
											<span class="mono">{s.upstream}</span>
											{#if s.ahead != null}
												<span
													class="ab"
													title="Vůči stavu z posledního fetch — WinSent nic nestahuje"
												>
													<span class:hot={s.ahead}>↑{s.ahead}</span>
													<span class:hot={s.behind}>↓{s.behind}</span>
												</span>
											{/if}
										{:else}
											<span class="faint">nenastavený</span>
										{/if}
									</dd>
									<dt>Pracovní složka</dt>
									<dd class="counts">
										{#if !s.dirty}
											<span class="ok">čistá — nic neuloženého</span>
										{:else}
											{#if s.staged}<span class="cnt" style:--c="var(--ok)">{s.staged} připraveno</span>{/if}
											{#if s.modified}<span class="cnt" style:--c="var(--warn)">{s.modified} změněno</span>{/if}
											{#if s.untracked}<span class="cnt" style:--c="var(--net-down)">{s.untracked} nesledováno</span>{/if}
											{#if s.conflicts}<span class="cnt" style:--c="var(--danger)">{pocet(s.conflicts, 'konflikt', 'konflikty', 'konfliktů')}</span>{/if}
										{/if}
									</dd>
									<dt>Poslední commit</dt>
									<dd>
										{#if g.last_commit}
											<span class="lc-subj">{g.last_commit.subject}</span>
											<span class="faint" title={fmtDatum(g.last_commit.ts)}>
												{g.last_commit.author} · {fmtPred(g.last_commit.ts)} ·
												<span class="mono">{g.last_commit.short}</span>
											</span>
										{:else}
											<span class="faint">zatím žádný commit</span>
										{/if}
									</dd>
									<dt>Vzdálené</dt>
									<dd>
										{#if g.remotes.length}
											<ul class="remotes">
												{#each g.remotes as r (r.name)}
													<li
														oncontextmenu={(e) =>
															openMenu(e, {
																title: r.name,
																subtitle: r.url,
																hledat: [r.url],
																items: [akceKopirovat(r.url, 'Kopírovat adresu')]
															})}
													>
														<span class="r-name">{r.name}</span>
														<span class="mono r-url">{r.url}</span>
													</li>
												{/each}
											</ul>
										{:else}
											<span class="faint">žádné — jen místní repozitář</span>
										{/if}
									</dd>
								</dl>
							{/if}
						{/if}
					{/if}

					{#if detail || !vybrany.git}
						<h3 class="sec-h label-tech">Soubory</h3>
						<div class="box tree-box">
							{#key `${vybrany.id}:${detail?.loaded_ts ?? 0}`}
								<DevStrom projektId={vybrany.id} />
							{/key}
						</div>
						{#if vybrany.git}
							<p class="legend">
								{#each Object.keys(STAV_POPIS) as k (k)}
									<span class="lg"><b style:color={STAV_BARVA[k]}>{k}</b> {STAV_POPIS[k]}</span>
								{/each}
								<span class="lg">· tečka u složky = změna uvnitř</span>
							</p>
						{/if}
					{/if}

					{#if detail?.git && !detail.git.status.error}
						{@const g = detail.git}
						<h3 class="sec-h label-tech">
							Historie
							<span class="sec-sub">posledních {g.graph.filter((r) => r.hash).length} commitů ze všech větví</span>
						</h3>
						{#if g.log_error}
							<p class="p-warn">{g.log_error}</p>
						{:else if !g.graph.length}
							<p class="p-load">repozitář zatím nemá žádný commit</p>
						{:else}
							<div class="box graf-box">
								<DevGitGraf rows={g.graph} lanes={g.lanes} head={g.status.oid} zmeny={zmenyText(g.status)} />
							</div>
						{/if}
					{/if}
				{/if}
			</div>
		</section>
	</div>
{/if}

<style>
	.p-ico {
		color: var(--text-dim);
		display: inline-grid;
		place-items: center;
		flex: none;
	}
	.p-ico.big {
		color: var(--text);
	}
	.p-path {
		direction: rtl;
		text-align: left;
	}
	.p-stacks {
		display: flex;
		flex-wrap: wrap;
		gap: 4px;
		margin-top: 3px;
	}
	.p-stacks.big {
		margin: -6px 0 14px;
	}
	.stack {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		font-size: var(--fs-3xs);
		color: var(--text-dim);
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 1px 7px 1px 3px;
		background: var(--surface);
		white-space: nowrap;
	}
	.p-stacks.big .stack {
		font-size: var(--fs-xs);
		padding: 2px 9px 2px 4px;
	}
	.p-git {
		display: flex;
		align-items: center;
		gap: 6px;
		flex: none;
		max-width: 120px;
	}
	.p-br {
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.p-err {
		color: var(--warn);
		font-weight: 700;
	}
	.dirty-dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--warn);
		box-shadow: var(--glow-warn);
		flex: none;
	}
	.p-dpath {
		display: block;
		max-width: 100%;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		direction: rtl;
		text-align: left;
		font-size: var(--fs-sm);
	}
	.note {
		font-size: var(--fs-xs) !important;
		color: var(--text-faint);
	}
	.p-warn {
		margin: 4px 0 10px;
		font-size: var(--fs-sm);
		color: var(--warn);
	}
	.p-load {
		margin: 4px 0 10px;
		font-size: var(--fs-sm);
		color: var(--text-faint);
	}
	.sec-h {
		margin: 16px 0 8px;
		font-size: var(--fs-2xs);
		color: var(--text-faint);
		font-weight: 500;
		display: flex;
		align-items: baseline;
		gap: 8px;
	}
	.sec-sub {
		text-transform: none;
		letter-spacing: 0;
		font-family: var(--font-ui);
	}
	.facts {
		display: grid;
		grid-template-columns: max-content 1fr;
		gap: 6px 16px;
		margin: 0;
		font-size: var(--fs-md);
	}
	.facts dt {
		color: var(--text-faint);
		font-size: var(--fs-sm);
	}
	.facts dd {
		margin: 0;
		min-width: 0;
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 10px;
	}
	.facts dd .mono {
		display: inline-flex;
		align-items: center;
		gap: 5px;
	}
	.faint {
		color: var(--text-faint);
		font-size: var(--fs-sm);
	}
	.ok {
		color: var(--ok);
		font-size: var(--fs-sm);
	}
	.ab {
		font-family: var(--font-mono);
		font-size: var(--fs-xs);
		color: var(--text-faint);
		display: inline-flex;
		gap: 6px;
	}
	.ab .hot {
		color: var(--warn);
	}
	.cnt {
		font-size: var(--fs-xs);
		color: var(--c);
		border: 1px solid color-mix(in srgb, var(--c) 40%, transparent);
		border-radius: 999px;
		padding: 1px 8px;
	}
	.lc-subj {
		color: var(--text);
	}
	.remotes {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
		min-width: 0;
		width: 100%;
	}
	.remotes li {
		display: flex;
		gap: 10px;
		min-width: 0;
	}
	.r-name {
		color: var(--text-dim);
		font-size: var(--fs-sm);
		flex: none;
	}
	.r-url {
		font-size: var(--fs-sm);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.box {
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		background: var(--panel);
	}
	.tree-box {
		max-height: 340px;
		overflow-y: auto;
		padding: 4px 0;
	}
	.graf-box {
		padding: 4px 0 4px 2px;
		overflow: hidden;
	}
	.legend {
		display: flex;
		flex-wrap: wrap;
		gap: 4px 12px;
	}
	.lg b {
		font-family: var(--font-mono);
	}
</style>
