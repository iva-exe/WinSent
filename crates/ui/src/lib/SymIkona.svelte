<script>
	// Ikona ze sady Symbols (lib/symboly.js). Jen <img> — SVG se nikdy
	// nevkládá do stránky, takže z něj nic nespustí. `mezera` = odstup
	// vpravo, když ikona stojí přímo před textem (třeba v buňce tabulky).
	let { src, size = 16, title = undefined, mezera = false } = $props();
</script>

<img class="sym" class:mezera {src} {title} alt="" width={size} height={size} draggable="false" />

<style>
	.sym {
		flex: none;
		display: inline-block;
		object-fit: contain;
		vertical-align: middle;
	}
	.mezera {
		margin-right: 6px;
	}
</style>
