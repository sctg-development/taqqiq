<?php
/**
 * Translation rules from Solune to Dolibarr which do not depend on the database.
 *
 * They are kept apart from the loader so that a business user can review them.
 */

/** Payment mode, from the digit that starts the Solune label. */
const MODES = ['1' => 'VIR', '2' => 'CHQ', '3' => 'PRE', '4' => 'LCR', '5' => 'LCRA', '6' => 'BOR',
	'7' => 'LIQ', '8' => 'CB', '9' => 'AUTRE'];

/** Unit codes. "L" is the litre: only liquids and activated carbon use it. */
const UNIT_CODES = ['U' => 'P', 'm' => 'M', 'mm' => 'MM', 'g' => 'G', 'kg' => 'KG', 'L' => 'L', 'm²' => 'M2', 'hU' => 'HU', 'kU' => 'KU'];

/**
 * Payment terms with an exact equivalent. The original text is always kept in
 * the note, because Solune's due date, not the term, decides when to pay.
 */
const TERMS = [
	'a réception de facture' => 'RECEP', 'a reception de facture' => 'RECEP', 'a réception de tacture' => 'RECEP',
	'date of invoice' => 'RECEP', 'date de facture' => 'RECEP', 'cash at receipt of invoice' => 'RECEP',
	'14 jours date de facture' => '14D', '30 jours date de facture' => '30D', '30 jours nets' => '30D',
	'30 days net' => '30D', '30 days nett' => '30D', '30 days' => '30D', '30 days date of invoice' => '30D',
	'30 days invoice date' => '30D', '30 days from invoice date' => '30D', '30 jours fin de mois' => '30DENDMONTH',
	'30 days end of month' => '30DENDMONTH', '45 jours date de facture' => '45D', '45 jours fin de mois' => '45DENDMONTH',
	'60 jours date de facture' => '60D', '60 days net' => '60D', '60 days date of invoice' => '60D',
	'60 days from invoice date.' => '60D', '60 jours fin de mois' => '60DENDMONTH', 'a la commande' => 'PT_ORDER',
];

/**
 * Countries were typed by hand, in two languages. A text missing from this list
 * is not a country (often a piece of the address): it is then added to the address.
 */
const COUNTRIES = [
	'france' => 'FR', 'algerie' => 'DZ', 'austria' => 'AT', 'australia' => 'AU', 'allemagne' => 'DE', 'germany' => 'DE',
	'deutschland' => 'DE', 'azerbaijan' => 'AZ', 'belgique' => 'BE', 'belgium' => 'BE', 'canada' => 'CA', 'china' => 'CN',
	'pr of china' => 'CN', 'czech republic' => 'CZ', "côte d'ivoire" => 'CI', 'denmark' => 'DK', 'egypt' => 'EG',
	'england' => 'GB', 'united kingdom' => 'GB', 'espana' => 'ES', 'spain' => 'ES', 'iran' => 'IR', 'israel' => 'IL',
	'israël' => 'IL', 'italia' => 'IT', 'italy' => 'IT', 'k. of saudi arabia' => 'SA', 'saudi arabia' => 'SA',
	'kazakhstan' => 'KZ', 'republic of kazakhst' => 'KZ', 'libya' => 'LY', 'lithuania' => 'LT', 'malaysia' => 'MY',
	'mexico' => 'MX', 'myanmar' => 'MM', 'union of myanmar' => 'MM', 'norway' => 'NO', 'poland' => 'PL', 'romania' => 'RO',
	'russia' => 'RU', 'république du gabon' => 'GA', 'singapore' => 'SG', 'slovakia' => 'SK', 'suisse' => 'CH',
	'switzerland' => 'CH', 'taiwan' => 'TW', 'taiwan, r.o.c.' => 'TW', 'thailand' => 'TH', 'the netherlands' => 'NL',
	'u.a.e.' => 'AE', 'uae' => 'AE', 'u.s.a.' => 'US', 'usa' => 'US',
];

/** Main warehouse: Solune's general store, which also receives stock without a location. */
const MAIN_STORE = 'Dépôt principal';

/**
 * Tells whether an order line is a billing step ("01S02": second instalment of line 01).
 *
 * Steps repeat the price of the goods: in the order they would count it twice,
 * so they only go to the invoices.
 *
 * @param string $number Solune line number
 * @return bool
 */
function is_billing_step(string $number): bool
{
	return (bool) preg_match('/S\d/', $number);
}

/**
 * Names each unit of a machine sold under one reference.
 *
 * Solune has no serial number; the reference often lists the units:
 * "A2001-0017-03-04-05-06" is four machines, "A2001-0042-01-07" is a range of
 * seven. When the reference does not say as many units as were sold, "#1", "#2"
 * is added rather than guessing which number is which.
 *
 * @param string $reference Product reference
 * @param int $count Units sold in all orders
 * @return string[] One name per unit
 */
function unit_names(string $reference, int $count): array
{
	if ($count <= 1) {
		return [$reference];
	}
	if (preg_match('/^(A\d{4}-\d{4})((?:-\d{2})+)$/', $reference, $parts)) {
		$numbers = explode('-', substr($parts[2], 1));
		if (count($numbers) === 2 && (int) $numbers[1] - (int) $numbers[0] + 1 === $count) {
			$numbers = array_map(static fn($n) => sprintf('%02d', $n), range((int) $numbers[0], (int) $numbers[1]));
		}
		if (count($numbers) === $count) {
			return array_map(static fn($n) => $parts[1].'-'.$n, $numbers);
		}
	}
	return array_map(static fn($n) => $reference.'#'.$n, range(1, $count));
}

/**
 * Combines the line discount with the early-payment discount of the invoice.
 *
 * Dolibarr has no invoice-wide discount of this kind. The product of both rates
 * gives the exact net amount; both original rates stay readable in the notes.
 *
 * @param mixed $line Line discount, in percent
 * @param mixed $invoice Invoice discount, in percent
 * @return float
 */
function discount($line, $invoice = 0): float
{
	return round(100 * (1 - (1 - (float) $line / 100) * (1 - (float) $invoice / 100)), 6);
}

/**
 * Name of the lot of a manufactured item: Solune identified it by its work order.
 *
 * @param mixed $workOrder Work order number, sometimes missing
 * @return string "OF?" is how Solune itself displayed a missing number
 */
function product_lot_name($workOrder): string
{
	return 'OF'.(filled($workOrder) ? plain($workOrder) : '?');
}
