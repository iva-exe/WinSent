// Časová osa grafu — přiblížení a posun.
//
// Samostatný objekt, aby ji mohlo sdílet víc grafů pod sebou (Přehled
// v Tasks) i pruh sekcí pod grafem: posun v jednom posune všechny.
export class Osa {
	/** Šířka okna v sekundách. */
	span = $state(180);
	/** Pravý okraj okna (unix); null = živě, drží se přítomnosti. */
	konec = $state(null);
	/** Kde v komponentě grafu leží kreslicí plocha (px) — pro překryvy. */
	levo = $state(0);
	sirka = $state(0);

	constructor(span = 180) {
		this.vychozi = span;
		this.span = span;
	}
}
