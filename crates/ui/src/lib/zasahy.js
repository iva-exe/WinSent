// Názvy zásahů, jak je zapisuje služba (core-types/src/action.rs).
// Sdílí je Historie a dlaždice na Home.
const NAZVY = {
	startup_toggle: 'přepnutí po spuštění',
	kill: 'ukončení procesu',
	delete: 'přesun do koše',
	delete_files: 'přesun do koše',
	uninstall: 'odinstalace',
	purge_ghost: 'odstranění zbytku po programu'
};

export const nazevZasahu = (a) => NAZVY[a] ?? a;
