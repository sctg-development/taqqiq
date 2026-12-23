<?php
/**
 * Prepares a Dolibarr instance to receive the Solune data. Can be run again safely.
 *
 * Usage, inside the container: php setup.php
 *
 * Nothing already configured is overwritten, except the modules, which are enabled.
 */
define('NOSESSION', 1);
define('NOREQUIREMENU', 1);
chdir('/var/www/dolidock/html');
require 'master.inc.php';
require_once DOL_DOCUMENT_ROOT.'/core/lib/admin.lib.php';
require_once DOL_DOCUMENT_ROOT.'/core/class/extrafields.class.php';

/** Modules needed by the data. The order matters: some of them check that others are on. */
const MODULES = ['modSociete', 'modProduct', 'modStock', 'modProductBatch', 'modFournisseur', 'modCommande',
	'modExpedition', 'modReception', 'modBanque', 'modFacture', 'modPropale', 'modBom', 'modMrp', 'modWorkstation',
	'modResource', 'modAgenda', 'modCategorie', 'modApi', 'modImport', 'modExport'];

/** Payment modes missing from Dolibarr. Keeping them apart preserves what Solune recorded. */
const PAYMENT_MODES = ['LCRA' => 'LCR acceptée', 'BOR' => 'Billet à ordre', 'AUTRE' => 'Autre', 'NC' => 'Non précisé'];

/** Purchase units meaning "a hundred" and "a thousand pieces", unknown to Dolibarr. */
const UNITS = ['HU' => ['centaine', 'hU', 2], 'KU' => ['millier', 'kU', 3]];

/** Real dates and costs of a work order, for which Dolibarr has no field. */
const WORK_ORDER_FIELDS = [
	'solune_lancement' => ['Lancement', 'date'], 'solune_debut' => ['Début réel', 'date'], 'solune_fin' => ['Fin réelle', 'date'],
	'solune_achats' => ['Coût achats', 'double'], 'solune_stock' => ['Coût stock', 'double'],
	'solune_main_oeuvre' => ['Coût main-d\'œuvre', 'double'], 'solune_duree' => ['Durée totale (h)', 'double'],
];

/**
 * Sets a constant unless the administrator already chose a value.
 *
 * @param string $name Constant
 * @param string $value Default value
 */
function default_const(string $name, string $value): void
{
	global $db, $conf;
	if (getDolGlobalString($name) === '') {
		dolibarr_set_const($db, $name, $value, 'chaine', 0, '', $conf->entity);
	}
}

/**
 * Adds a row to a dictionary, or activates it when it exists.
 *
 * @param string $table Dictionary, without prefix
 * @param string $code Code of the entry
 * @param array<string,mixed> $values Other columns
 */
function dictionary(string $table, string $code, array $values): void
{
	global $db;
	$where = " WHERE code = '".$db->escape($code)."'";
	$found = $db->num_rows($db->query('SELECT code FROM '.MAIN_DB_PREFIX.$table.$where));
	$quoted = array_map(static fn($value) => "'".$db->escape((string) $value)."'", ['code' => $code] + $values);
	$ok = $db->query($found ? 'UPDATE '.MAIN_DB_PREFIX.$table.' SET active = 1'.$where
		: 'INSERT INTO '.MAIN_DB_PREFIX.$table.' ('.implode(',', array_keys($quoted)).') VALUES ('.implode(',', $quoted).')');
	if (!$ok) {
		throw new RuntimeException($db->lasterror());
	}
}

$user->fetch(1);
$user->loadRights();

// E-mail is cut first: modules enabled below are able to notify customers.
default_const('MAIN_DISABLE_ALL_MAILS', '1');
default_const('MAIN_INFO_SOCIETE_NOM', 'Innov Analysis Systems');
default_const('MAIN_INFO_SOCIETE_COUNTRY', '1:FR:France');
default_const('MAIN_MONNAIE', 'EUR');
// Tubes are bought in metres, screws by the hundred: quantities mean nothing without units.
default_const('PRODUCT_USE_UNITS', '1');
$conf->setValues($db);
$mysoc->setMysoc($conf);

foreach (MODULES as $module) {
	// Enabling a module twice is harmless but slow, hence the test.
	if (!isModEnabled(strtolower(substr($module, 3)))) {
		$result = activateModule($module);
		echo $module, empty($result['errors']) ? " enabled\n" : ' FAILED '.json_encode($result['errors'])."\n";
	}
}

dictionary('c_paiement', 'LCR', []);
foreach (PAYMENT_MODES as $code => $label) {
	dictionary('c_paiement', $code, ['libelle' => $label, 'type' => 2, 'active' => 1]);
}
foreach (UNITS as $code => [$label, $short, $scale]) {
	dictionary('c_units', $code, ['label' => $label, 'short_label' => $short, 'unit_type' => 'qty', 'scale' => $scale, 'active' => 1]);
}

$extra = new ExtraFields($db);
// One free-text field per kind of line receives the Solune values without a Dolibarr column.
// It is not printed on documents: these texts are internal.
foreach (['propaldet', 'commandedet', 'facturedet', 'commande_fournisseurdet', 'facture_fourn_det'] as $lines) {
	$extra->addExtraField('solune', 'Solune', 'text', 100, '2000', $lines, 0, 0, '', '', 1, '', '1');
}
$position = 100;
foreach (WORK_ORDER_FIELDS as $name => [$label, $type]) {
	$extra->addExtraField($name, $label, $type, $position++, $type === 'double' ? '24,8' : '', 'mrp_mo', 0, 0, '', '', 1, '', '1');
}
echo "setup done\n";
