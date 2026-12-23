<?php
/**
 * Loads the whole Solune database into Dolibarr.
 *
 * Usage, inside the container and after setup.php:
 *     php load.php solune.db report.tsv [limit [step]]
 *
 * The optional limit keeps only the first and last records of each big table,
 * for a quick rehearsal. The loader can be stopped and started again: documents
 * already created are recognised by their "ref_ext", bulk tables are rewritten.
 * Naming a step runs only that one; it is meant for "banks" and "descriptions", which
 * need nothing else.
 *
 * Documents go through Dolibarr's classes, one transaction each, so that a
 * refused document leaves nothing behind. High volumes (movements, work orders)
 * and system dates, which the classes cannot set, are written in SQL.
 */
define('NOSESSION', 1);
define('NOREQUIREMENU', 1);
// Resolved before moving: Dolibarr has to be started from its own directory.
$arguments = [realpath($argv[1]), realpath(dirname($argv[2])).'/'.basename($argv[2]), (int) ($argv[3] ?? 0)];
$here = __DIR__;
chdir('/var/www/dolidock/html');
require 'master.inc.php';
foreach (['societe/class/societe.class.php', 'societe/class/companybankaccount.class.php', 'contact/class/contact.class.php',
	'product/class/product.class.php', 'product/stock/class/entrepot.class.php', 'categories/class/categorie.class.php',
	'bom/class/bom.class.php', 'fourn/class/fournisseur.commande.class.php', 'fourn/class/fournisseur.facture.class.php',
	'fourn/class/paiementfourn.class.php', 'comm/propal/class/propal.class.php', 'commande/class/commande.class.php',
	'expedition/class/expedition.class.php', 'compta/facture/class/facture.class.php', 'compta/paiement/class/paiement.class.php',
	'compta/bank/class/account.class.php', 'workstation/class/workstation.class.php', 'resource/class/dolresource.class.php',
	'comm/action/class/actioncomm.class.php', 'core/lib/images.lib.php', 'core/lib/files.lib.php'] as $file) {
	require_once DOL_DOCUMENT_ROOT.'/'.$file;
}
require $here.'/lib.php';
require $here.'/rules.php';
require $here.'/documents.php';
require $here.'/production.php';

/**
 * Runs the steps in order; each one needs the identifiers created by the previous ones.
 */
class Loader
{
	use Documents;
	use Production;

	/** @var Source Solune archive */
	private Source $solune;
	/** @var Target Dolibarr database */
	private Target $target;
	/** @var Report Every exception to a plain copy */
	private Report $report;
	/** @var DoliDB Dolibarr connection, for transactions */
	private $db;
	/** @var User Author of every record: staff accounts are deliberately not created */
	private $user;
	/** @var int Rehearsal limit, 0 for everything */
	private int $limit;
	/** @var int Records refused by Dolibarr */
	public int $failures = 0;
	/** @var array<string,array<string,string>> Lookup tables, by name */
	private array $ids = [];

	/**
	 * @param DoliDB $db Dolibarr connection
	 * @param User $user Administrator
	 * @param string $source Path of solune.db
	 * @param string $report Path of the report
	 * @param int $limit Rehearsal limit
	 */
	public function __construct($db, $user, string $source, string $report, int $limit)
	{
		$this->db = $db;
		$this->user = $user;
		$this->solune = new Source($source);
		$this->target = new Target($db);
		$this->report = new Report($report);
		$this->limit = $limit;
	}

	/**
	 * Runs the steps, printing the time each one takes.
	 *
	 * @param string $only Name of a single step to run, empty for all
	 */
	public function run(string $only = ''): void
	{
		$this->dictionaries();
		if ($only !== '') {
			$this->resume('company', 'societe', 'Tiers');
			echo $only, ' ', $this->$only(), " records\n";
			return;
		}
		foreach (['warehouses', 'companies', 'contacts', 'banks', 'items', 'categories', 'pictures', 'prices', 'boms', 'descriptions',
			'supplierOrders', 'supplierInvoices', 'quotes', 'orders', 'shipments', 'invoices', 'workOrders', 'lots',
			'movements', 'stock', 'consumption', 'receipts', 'shippedLots', 'resources', 'events', 'leftOut'] as $step) {
			$start = microtime(true);
			$done = $this->$step();
			printf("%s %-18s %6d records %6.1f s, %d failures so far\n", gmdate('H:i:s'), $step, $done, microtime(true) - $start, $this->failures);
			flush();
		}
	}

	/**
	 * Keeps a sample of a list during a rehearsal: both ends, as habits changed in 14 years.
	 *
	 * @param array<mixed> $list Full list
	 * @return array<mixed>
	 */
	private function sample(array $list): array
	{
		if (!$this->limit || count($list) <= 2 * $this->limit) {
			return $list;
		}
		return array_slice($list, 0, $this->limit, true) + array_slice($list, -$this->limit, null, true);
	}

	/**
	 * Creates one record in its own transaction.
	 *
	 * @param string $table Solune table, for the report
	 * @param mixed $key Key of the record
	 * @param callable $create Creates the record; throws when Dolibarr refuses it
	 * @return bool False when it was refused
	 */
	private function attempt(string $table, $key, callable $create): bool
	{
		$this->db->begin();
		try {
			$create();
			$this->db->commit();
			return true;
		} catch (Throwable $error) {
			// A class may have rolled back its own inner transaction already.
			while ($this->db->transaction_opened > 0) {
				$this->db->rollback();
			}
			$this->failures++;
			$this->report->add('failure', $table, $key, $error->getMessage());
			return false;
		}
	}

	/**
	 * Turns the "negative result" convention of Dolibarr into an exception.
	 *
	 * @param mixed $result Result of a class method
	 * @param object $object Object holding the error text
	 * @return int The result, when it is a success
	 */
	private function check($result, object $object): int
	{
		if ($result === false || $result < 0) {
			throw new RuntimeException(get_class($object).': '.implode(' ; ', array_filter(array_merge([$object->error], $object->errors))));
		}
		return (int) $result;
	}

	/**
	 * Identifier of a dictionary entry or of an already created record.
	 *
	 * @param string $map Lookup table
	 * @param mixed $key Key, whatever its case
	 * @return ?int Null when unknown
	 */
	private function id(string $map, $key): ?int
	{
		return isset($this->ids[$map][fold($key)]) ? (int) $this->ids[$map][fold($key)] : null;
	}

	/**
	 * Reads back what an interrupted run already created, from the "solune:table:key" marks.
	 *
	 * @param string $map Lookup table to fill
	 * @param string $table Dolibarr table without prefix
	 * @param string $source Solune table
	 */
	private function resume(string $map, string $table, string $source): void
	{
		$prefix = MARK.':'.$source.':';
		$this->ids[$map] = $this->target->map('SELECT SUBSTRING(ref_ext, '.(mb_strlen($prefix) + 1).'), rowid FROM '.MAIN_DB_PREFIX.$table
			.' WHERE ref_ext LIKE '.$this->target->quote($prefix.'%'));
	}

	/**
	 * Loads Dolibarr's dictionaries once.
	 */
	private function dictionaries(): void
	{
		$prefix = MAIN_DB_PREFIX;
		$this->ids['mode'] = $this->target->map("SELECT code, id FROM {$prefix}c_paiement");
		$this->ids['term'] = $this->target->map("SELECT code, rowid FROM {$prefix}c_payment_term");
		$this->ids['unit'] = $this->target->map("SELECT code, rowid FROM {$prefix}c_units");
		$this->ids['country'] = $this->target->map("SELECT code, rowid FROM {$prefix}c_country");
		$this->ids['contact type'] = $this->target->map("SELECT CONCAT(element, ' ', code), rowid FROM {$prefix}c_type_contact WHERE source = 'external'");
	}

	/**
	 * Identifier of the unit of a Solune record.
	 *
	 * @param mixed $unit Solune unit
	 * @return ?int
	 */
	private function unit($unit): ?int
	{
		return $this->id('unit', UNIT_CODES[plain($unit)] ?? '');
	}

	/**
	 * Identifier of a payment mode; an empty mode gets its own entry instead of a guess.
	 *
	 * @param mixed $mode Solune label
	 * @return int
	 */
	private function mode($mode): int
	{
		return $this->id('mode', MODES[substr(plain($mode), 0, 1)] ?? 'NC');
	}

	/**
	 * Identifier of a payment term, when Dolibarr has the same one.
	 *
	 * @param mixed $term Solune text
	 * @return ?int
	 */
	private function term($term): ?int
	{
		return $this->id('term', TERMS[fold($term)] ?? '');
	}

	/**
	 * Creates the warehouses. The general store becomes the main warehouse and
	 * the other locations are placed under it.
	 *
	 * @return int Number of warehouses
	 */
	private function warehouses(): int
	{
		$read = fn() => $this->ids['store'] = $this->target->map('SELECT ref, rowid FROM '.MAIN_DB_PREFIX."entrepot WHERE import_key = '".MARK."'");
		$read();
		$rows = $this->solune->rows('SELECT * FROM Emplacements ORDER BY "Emplacement" <> \'MG1\', "Recno"');
		foreach ($rows as $row) {
			$name = $row['Emplacement'] === 'MG1' ? MAIN_STORE : $row['Emplacement'];
			if ($this->id('store', $name)) {
				continue;
			}
			$this->attempt('Emplacements', $name, function () use ($row, $name) {
				$store = new Entrepot($this->db);
				$store->label = $name;
				$store->lieu = $row['Emplacement'];
				// "Texte" is a list of the lots it held, recomputed by Solune: the real stock replaces it.
				$store->description = $row['Remarque'];
				$store->statut = Entrepot::STATUS_OPEN_ALL;
				$store->fk_parent = $this->id('store', MAIN_STORE) ?? 0;
				$id = $this->check($store->create($this->user, 1), $store);
				$this->target->update('entrepot', $id, ['import_key' => MARK]);
				$this->ids['store'][fold($name)] = $id;
			});
		}
		// Stock tables use the original codes, and nothing for "not specified".
		$this->ids['store']['mg1'] = $this->ids['store'][''] = $this->id('store', MAIN_STORE);
		return count($rows);
	}

	/**
	 * Creates customers and suppliers. The ten names that are both become one third party.
	 *
	 * @return int Number of third parties
	 */
	private function companies(): int
	{
		$this->resume('company', 'societe', 'Tiers');
		$companies = [];
		foreach (['Clients' => 'Client', 'Fournisseurs' => 'Fournisseur'] as $table => $column) {
			foreach ($this->solune->rows("SELECT * FROM $table ORDER BY Recno") as $row) {
				$companies[fold($row[$column])][$table] = $row;
			}
		}
		$drafts = $this->solune->groups('SELECT * FROM Traites', 'Client');
		foreach ($companies as $key => $roles) {
			if ($this->id('company', $key)) {
				continue;
			}
			$this->attempt(implode('+', array_keys($roles)), $key, function () use ($key, $roles, $drafts) {
				$row = reset($roles);
				$name = $row['Client'] ?? $row['Fournisseur'];
				$company = new Societe($this->db);
				$company->name = $name;
				$company->client = isset($roles['Clients']) ? 1 : 0;
				$company->fournisseur = isset($roles['Fournisseurs']) ? 1 : 0;
				$company->code_client = $company->client ? 'auto' : '';
				$company->code_fournisseur = $company->fournisseur ? 'auto' : '';
				$this->address($company, $row, $name);
				$company->phone = $row['Téléphone'];
				$company->fax = $row['Fax'];
				$company->url = $row['Site web'];
				$company->tva_intra = $row['N° TVA'];
				$company->tva_assuj = 1;
				$company->status = 1;
				$digits = preg_replace('/\s/', '', plain($row['Siren']));
				$mapped = ['Client', 'Fournisseur', 'Adresse', 'Adresse1', 'Adresse2', 'Adresse3', 'Adresse4', 'Code postal',
					'Ville', 'Pays', 'Téléphone', 'Fax', 'Site web', 'N° TVA', 'Date création', 'Mode règl.'];
				if (preg_match('/^\d{9}(\d{5})?$/', $digits)) {
					// A 14-digit number is a SIRET, whose first nine digits are the SIREN.
					$company->idprof1 = substr($digits, 0, 9);
					$company->idprof2 = strlen($digits) === 14 ? $digits : '';
					$mapped[] = 'Siren';
				}
				$notes = [];
				foreach ($roles as $table => $role) {
					// The second role may hold another address or phone: it is then listed in full.
					$text = $this->solune->leftovers($table, $role, $role === $row ? array_merge($mapped, $this->bankColumns()) : $this->bankColumns());
					$notes[] = $text === '' ? '' : "== $table (Solune) ==\n".$text;
				}
				foreach ($drafts[$name] ?? [] as $draft) {
					$notes[] = "== Traite ==\n".$this->solune->leftovers('Traites', $draft, ['Client']);
				}
				if (count($roles) > 1) {
					$this->report->add('merged_company', 'Clients+Fournisseurs', $name, 'customer and supplier, one third party');
				}
				$company->note_private = join_parts("\n\n", ...$notes);
				$id = $this->check($company->create($this->user, 1), $company);
				$values = ['ref_ext' => MARK.':Tiers:'.$key, 'import_key' => MARK, 'datec' => noon($row['Date création'])];
				foreach (['Clients' => '', 'Fournisseurs' => '_supplier'] as $table => $suffix) {
					if (isset($roles[$table])) {
						$values['cond_reglement'.$suffix] = $this->term($roles[$table]['Conditions facture']);
						$values['mode_reglement'.$suffix] = filled($roles[$table]['Mode règl.']) ? $this->mode($roles[$table]['Mode règl.']) : null;
					}
				}
				$this->target->update('societe', $id, $values);
				$this->ids['company'][$key] = $id;
			});
		}
		return count($companies);
	}

	/**
	 * Fills the address of a company or of a contact.
	 *
	 * @param object $object Societe or Contact
	 * @param array<string,mixed> $row Solune record
	 * @param string $key Name, for the report
	 */
	private function address(object $object, array $row, string $key): void
	{
		$lines = join_parts("\n", $row['Adresse1'], $row['Adresse2'], $row['Adresse3'], $row['Adresse4']);
		$country = $this->id('country', COUNTRIES[fold($row['Pays'])] ?? '');
		if (filled($row['Pays']) && !$country) {
			// Not a country: the text belongs to the address, where nobody will miss it.
			$lines = join_parts("\n", $lines, $row['Pays']);
			$this->report->add('unknown_country', get_class($object), $key, $row['Pays'].' moved to the address');
		}
		$object->address = $lines;
		$object->zip = $row['Code postal'];
		$object->town = $row['Ville'];
		$object->country_id = $country;
	}

	/**
	 * Creates the contacts of both kinds of company.
	 *
	 * @return int Number of contacts
	 */
	private function contacts(): int
	{
		$count = 0;
		foreach (['Contacts_clients' => ['Client', 'Contact c.'], 'Contacts_fournisseurs' => ['Fournisseur', 'Contact f.']] as $table => [$owner, $short]) {
			$this->resume($table, 'socpeople', $table);
			foreach ($this->solune->rows("SELECT * FROM $table ORDER BY Recno") as $row) {
				$count++;
				// Documents quote the short name of the contact, unique within its company.
				$key = $row[$owner].'|'.$row[$short];
				if ($this->id($table, $key)) {
					continue;
				}
				$this->attempt($table, $key, function () use ($table, $row, $owner, $short, $key) {
					$contact = new Contact($this->db);
					$contact->socid = $this->id('company', $row[$owner]);
					$contact->lastname = join_parts('', $row['Nom']) ?: $row[$short];
					$contact->firstname = $row['Prénom'];
					$contact->civility_code = ['Mr' => 'MR', 'M.' => 'MR', 'Mme' => 'MME', 'Mlle' => 'MLE'][plain($row['Civ.'])] ?? '';
					$contact->poste = $row['Fonction'];
					$contact->phone_pro = $row['Téléphone'];
					$contact->phone_mobile = $row['Mobile'];
					$contact->fax = $row['Fax'];
					$contact->email = $row['e-mail'];
					$this->address($contact, $row, $key);
					// The class still reads both the old and the new name of this property.
					$contact->status = $contact->statut = $row['Annulé'] ? 0 : 1;
					$contact->note_private = $this->solune->leftovers($table, $row, [$owner, 'Nom', 'Prénom', 'Fonction', 'Téléphone', 'Mobile',
						'Fax', 'e-mail', 'Adresse', 'Adresse1', 'Adresse2', 'Adresse3', 'Adresse4', 'Code postal', 'Ville', 'Pays', 'Annulé']);
					$id = $this->check($contact->create($this->user, 1), $contact);
					$this->target->update('socpeople', $id, ['ref_ext' => MARK.":$table:$key", 'import_key' => MARK]);
					$this->ids[$table][fold($key)] = $id;
				});
			}
		}
		return $count;
	}

	/**
	 * Names the bank columns, for up to three accounts per company.
	 *
	 * @return string[]
	 */
	private function bankColumns(): array
	{
		$columns = [];
		foreach (['', '2', '3'] as $n) {
			array_push($columns, "RIB$n établ.", "RIB$n guichet", "RIB$n compte", "RIB$n clé", "RIB$n domiciliation", "IBAN$n", "BIC$n");
		}
		return $columns;
	}

	/**
	 * Creates the bank accounts of the companies.
	 *
	 * They are rewritten on every run: Dolibarr encrypts the IBAN with a key of
	 * the instance, so after restoring a dump elsewhere this step must run again.
	 *
	 * @return int Number of accounts
	 */
	private function banks(): int
	{
		$this->target->run('DELETE FROM '.MAIN_DB_PREFIX."societe_rib WHERE import_key = '".MARK."'");
		$count = 0;
		foreach (['Clients' => 'Client', 'Fournisseurs' => 'Fournisseur'] as $table => $column) {
			foreach ($this->solune->rows("SELECT * FROM $table ORDER BY Recno") as $row) {
				foreach (['', '2', '3'] as $n) {
					if (join_parts('', $row["RIB$n compte"], $row["IBAN$n"], $row["RIB$n domiciliation"], $row["BIC$n"]) === '') {
						continue;
					}
					$count++;
					$this->attempt($table, $row[$column]." RIB$n", function () use ($row, $column, $n) {
						$bank = new CompanyBankAccount($this->db);
						$bank->socid = $this->id('company', $row[$column]);
						$bank->label = 'RIB'.$n;
						$bank->bank = $row["RIB$n domiciliation"];
						$bank->code_banque = $row["RIB$n établ."];
						$bank->code_guichet = $row["RIB$n guichet"];
						$bank->number = $row["RIB$n compte"];
						$bank->cle_rib = $row["RIB$n clé"];
						$bank->iban = $row["IBAN$n"];
						$bank->bic = $row["BIC$n"];
						$bank->default_rib = $n === '' ? 1 : 0;
						$id = $this->check($bank->create($this->user, 1), $bank);
						// create() only stores the owner; the numbers are written by update().
						$this->check($bank->update($this->user, 1), $bank);
						$this->target->update('societe_rib', $id, ['import_key' => MARK]);
					});
				}
			}
		}
		return $count;
	}

	/**
	 * Lists the machines sold, whatever their family, with one name per unit.
	 *
	 * @return array<string,array{units:string[],lines:array<int,string[]>}> By reference; "lines" gives the units of each order line
	 */
	private function machines(): array
	{
		static $machines = null;
		if ($machines !== null) {
			return $machines;
		}
		$machines = $sold = [];
		$lines = $this->solune->rows('SELECT l."Recno" id, l."Réf. produit" ref, l."Qte" qty FROM _sales s JOIN Lignes_de_commande l'
			.' ON l."Commande" = s.commande AND l."N° ligne" = s.ligne WHERE s.machine = 1 ORDER BY l."Commande", l."N° ligne", l."Recno"');
		foreach ($lines as $line) {
			$sold[$line['ref']] = ($sold[$line['ref']] ?? 0) + max(0, (int) $line['qty']);
		}
		foreach ($sold as $ref => $count) {
			$machines[$ref] = ['units' => unit_names($ref, $count), 'lines' => []];
		}
		$used = [];
		foreach ($lines as $line) {
			$ref = $line['ref'];
			$quantity = (int) $line['qty'];
			// A negative line is a return: it takes back the machine delivered just before.
			$first = $quantity < 0 ? max(0, ($used[$ref] ?? 0) + $quantity) : ($used[$ref] ?? 0);
			$machines[$ref]['lines'][$line['id']] = array_slice($machines[$ref]['units'], $first, abs($quantity));
			$used[$ref] = max($used[$ref] ?? 0, $first + max(0, $quantity));
		}
		return $machines;
	}

	/**
	 * Creates products and components in Dolibarr's single catalogue.
	 *
	 * @return int Number of items
	 */
	private function items(): int
	{
		$this->resume('item', 'product', 'Articles');
		$components = [];
		foreach ($this->solune->rows('SELECT * FROM Composants ORDER BY Recno') as $row) {
			$components[fold($row['Réf. composant'])] = $row;
		}
		$products = [];
		foreach ($this->solune->rows('SELECT * FROM Produits ORDER BY Recno') as $row) {
			$products[fold($row['Réf. produit'])] = $row;
		}
		$context = [
			'machines' => $this->machines(),
			// Items stored by lot stay managed by lot: it is what links stock to purchases.
			'lots' => array_flip(array_map('fold', array_column($this->solune->rows(
				'SELECT DISTINCT "Réf. composant" r FROM Stock_composant UNION SELECT DISTINCT "Réf. produit" FROM Stock_produit'), 'r'))),
			'sold' => array_flip(array_map('fold', array_column($this->solune->rows(
				'SELECT DISTINCT "Réf. composant" r FROM Lignes_de_commande WHERE "Réf. composant" <> \'\''), 'r'))),
			'quantities' => $this->solune->groups('SELECT * FROM "Prix_par_quantités"', 'Réf. composant'),
			'routings' => $this->routings(),
			'made' => array_flip(array_map('fold', array_column($this->solune->rows(
				'SELECT "Réf. produit" r FROM Liens_produits UNION SELECT "Réf. produit" FROM Liens_produits_composants'), 'r'))),
		];
		$items = $products + $components;
		foreach ($items as $key => $row) {
			if (!$this->id('item', $key)) {
				$this->attempt('Produits+Composants', $key, fn() => $this->item($key, $products[$key] ?? null, $components[$key] ?? null, $context));
			}
		}
		return count($items);
	}

	/**
	 * Creates one item. The 52 references used on both sides give one item, to buy and to sell.
	 *
	 * @param string $key Folded reference
	 * @param ?array<string,mixed> $product Record of the product, if any
	 * @param ?array<string,mixed> $component Record of the component, if any
	 * @param array<string,array<mixed>> $context Lists prepared by items()
	 */
	private function item(string $key, ?array $product, ?array $component, array $context): void
	{
		$ref = $product['Réf. produit'] ?? $component['Réf. composant'];
		$item = new Product($this->db);
		$item->ref = $ref;
		$item->label = ($product ?? $component)['Désignation'];
		$item->type = Product::TYPE_PRODUCT;
		$item->status = $product || isset($context['sold'][$key]) || filled($component['P.V.U.'] ?? null) ? 1 : 0;
		$item->status_buy = $component ? 1 : 0;
		$item->status_batch = isset($context['machines'][$ref]) ? 2 : (isset($context['lots'][$key]) ? 1 : 0);
		$item->finished = $product ? 1 : 0;
		$item->price_base_type = 'HT';
		$item->price = (float) (($product['P.V.U.'] ?? 0) ?: ($component['P.V.U.'] ?? 0));
		// Solune has no VAT rate on items; this is only the rate proposed on future documents.
		$item->tva_tx = 20;
		$item->fk_unit = $this->unit($product ? $product['Unité'] : $component['Unité interne']);
		$item->cost_price = $component && filled($component['P.A.U.']) ? $component['P.A.U.'] : '';
		$item->seuil_stock_alerte = $component['Qte stock mini'] ?? null;
		// The text of a product was copied on every order line, which is what a description does.
		$item->description = plain($product['Texte'] ?? '');
		$mapped = ['Désignation', 'Date création', 'P.V.U.'];
		$notes = [];
		if ($product) {
			$notes[] = "== Produit (Solune) ==\n".$this->solune->leftovers('Produits', $product, array_merge($mapped, ['Réf. produit', 'Unité', 'Texte']));
			// Routings go to the bill of materials; here only when there is none.
			$notes[] = isset($context['made'][$key]) ? '' : ($context['routings'][$key] ?? '');
		}
		if ($component) {
			// Next to a product, the component is listed in full so that its own label survives.
			$known = $product ? [] : array_merge($mapped, ['Réf. composant', 'Unité interne', 'P.A.U.', 'Qte stock mini']);
			$notes[] = "== Composant (Solune) ==\n".$this->solune->leftovers('Composants', $component, $known);
			foreach ($context['quantities'][$component['Réf. composant']] ?? [] as $price) {
				$notes[] = join_parts(' ', 'Prix par quantité :', $price['P.U.'], 'à partir de', $price['Qte min.'], $price['Fournisseur'] ? '('.$price['Fournisseur'].')' : '');
			}
		}
		if ($product && $component) {
			$this->report->add('merged_reference', 'Produits+Composants', $ref, 'product "'.$product['Désignation'].'" / component "'.$component['Désignation'].'"');
			if ($product['Unité'] !== $component['Unité interne']) {
				$this->report->add('merged_reference_unit', 'Produits+Composants', $ref, $product['Unité'].' kept, component used '.$component['Unité interne']);
			}
		}
		$item->note_private = join_parts("\n\n", ...$notes);
		$id = $this->check($item->create($this->user, 1), $item);
		$day = noon(($product ?? $component)['Date création']);
		// The reference is written again because the class replaces some characters, such as spaces.
		$this->target->update('product', $id, ['ref' => $ref, 'ref_ext' => MARK.':Articles:'.$key, 'import_key' => MARK, 'datec' => $day]);
		$this->target->run('UPDATE '.MAIN_DB_PREFIX.'product_price SET date_price = '.$this->target->quote($day).' WHERE fk_product = '.$id);
		$this->ids['item'][$key] = $id;
	}

	/**
	 * Files items under the types used in Solune.
	 *
	 * @return int Number of links
	 */
	private function categories(): int
	{
		$links = [];
		foreach (['Composants' => 'Réf. composant', 'Produits' => 'Réf. produit'] as $table => $column) {
			$parent = $this->category("Solune - $table", 0);
			foreach ($this->solune->groups("SELECT \"$column\" ref, \"Type\" FROM $table WHERE \"Type\" <> ''", 'Type') as $type => $rows) {
				$category = $this->category($type, $parent);
				foreach ($rows as $row) {
					$links[] = [$category, $this->id('item', $row['ref'])];
				}
			}
		}
		$this->target->insert('categorie_product', ['fk_categorie', 'fk_product'], $links, 'INSERT IGNORE');
		return count($links);
	}

	/**
	 * Finds or creates a category.
	 *
	 * @param string $label Name
	 * @param int $parent Parent category, 0 for none
	 * @return int
	 */
	private function category(string $label, int $parent): int
	{
		$found = $this->target->column('SELECT rowid FROM '.MAIN_DB_PREFIX.'categorie WHERE type = 0 AND fk_parent = '.$parent.' AND label = '.$this->target->quote($label));
		if ($found) {
			return (int) $found[0];
		}
		$category = new Categorie($this->db);
		$category->label = $label;
		$category->type = Categorie::TYPE_PRODUCT;
		$category->fk_parent = $parent;
		return $this->check($category->create($this->user, 1), $category);
	}

	/**
	 * Attaches the pictures. Solune stored bitmaps, too heavy for web pages: they become PNG,
	 * which loses nothing.
	 *
	 * @return int Number of pictures
	 */
	private function pictures(): int
	{
		global $conf;
		$count = 0;
		foreach (['Composants' => 'Réf. composant', 'Produits' => 'Réf. produit'] as $table => $column) {
			foreach ($this->solune->rows("SELECT \"$column\" ref, \"Image\" FROM $table WHERE \"Image\" IS NOT NULL") as $row) {
				$count++;
				$name = dol_sanitizeFileName($row['ref']);
				$folder = $conf->product->multidir_output[$conf->entity].'/'.$name;
				// The table is part of the name: a merged reference may have one picture on each side.
				$file = $name.'-'.strtolower($table).'.png';
				if (file_exists($folder.'/'.$file)) {
					continue;
				}
				$this->attempt($table, $row['ref'].' picture', function () use ($row, $folder, $file) {
					// Delphi puts its own header before the bitmap, which starts with "BM".
					$bitmap = substr($row['Image'], (int) strpos(substr($row['Image'], 0, 64), 'BM'));
					$temporary = tempnam(sys_get_temp_dir(), 'bmp');
					file_put_contents($temporary, $bitmap);
					$image = @imagecreatefrombmp($temporary);
					unlink($temporary);
					if (!$image) {
						throw new RuntimeException('unreadable picture');
					}
					dol_mkdir($folder);
					imagepng($image, $folder.'/'.$file);
					// Lists show thumbnails, which Dolibarr only makes for uploaded files.
					vignette($folder.'/'.$file, 160, 120, '_small');
					vignette($folder.'/'.$file, 128, 72, '_mini');
					$item = new Product($this->db);
					$this->check($item->fetch($this->id('item', $row['ref'])), $item);
					$this->check(addFileIntoDatabaseIndex($folder, $file, '', 'uploaded', 0, $item), $item);
				});
			}
		}
		return $count;
	}

	/**
	 * Writes the prices of each supplier. Rewritten on every run.
	 *
	 * @return int Number of prices
	 */
	private function prices(): int
	{
		// Price lists carry no VAT rate; the last purchase from the same supplier gives the real one.
		$rates = [];
		foreach ($this->solune->rows('SELECT "Réf. composant" r, "Fournisseur" f, "TVA" v FROM Achats WHERE "Réf. composant" <> \'\' ORDER BY "Date commande"') as $row) {
			$rates[fold($row['r'])][fold($row['f'])] = (float) $row['v'];
		}
		$rows = [];
		foreach ($this->solune->rows('SELECT * FROM "Liens_fourn-composants" ORDER BY Recno') as $row) {
			$rate = $rates[fold($row['Réf. composant'])][fold($row['Fournisseur'])] ?? null;
			if ($rate === null) {
				$this->report->add('price_without_vat', 'Liens_fourn-composants', $row['Réf. composant'].' / '.$row['Fournisseur'], 'never bought there: VAT rate left at 0');
			}
			$rows[] = $this->price($row, 1, (float) $row['P.A.U.'], (float) $rate,
				join_parts("\n", $row['Désignation'], $this->solune->leftovers('Liens_fourn-composants', $row, ['Réf. composant', 'Fournisseur', 'Désignation', 'P.A.U.', 'Lot réappro.'])));
		}
		foreach ($this->solune->rows('SELECT * FROM "Prix_par_quantités" WHERE "Fournisseur" <> \'\' AND "Qte min." > 1') as $row) {
			$rows[] = $this->price($row, (float) $row['Qte min.'], (float) $row['P.U.'], $rates[fold($row['Réf. composant'])][fold($row['Fournisseur'])] ?? 0, '');
		}
		$this->db->begin();
		$this->target->run('DELETE FROM '.MAIN_DB_PREFIX."product_fournisseur_price WHERE import_key = '".MARK."'");
		$this->target->insert('product_fournisseur_price', ['entity', 'datec', 'fk_product', 'fk_soc', 'desc_fourn', 'price', 'quantity', 'unitprice',
			'tva_tx', 'localtax1_type', 'localtax2_type', 'packaging', 'fk_user', 'import_key', 'status'], $rows);
		$this->db->commit();
		return count($rows);
	}

	/**
	 * Builds one supplier price. The supplier's own reference is left empty: Solune never recorded it.
	 *
	 * @param array<string,mixed> $row Solune record
	 * @param float $quantity Minimum quantity
	 * @param float $price Unit price
	 * @param float $rate VAT rate
	 * @param string $text Description
	 * @return array<int,mixed>
	 */
	private function price(array $row, float $quantity, float $price, float $rate, string $text): array
	{
		return [1, dol_print_date(dol_now(), '%Y-%m-%d'), $this->id('item', $row['Réf. composant']), $this->id('company', $row['Fournisseur']), $text,
			$price * $quantity, $quantity, $price, $rate, '0', '0', (float) ($row['Lot réappro.'] ?? 0) ?: null, (int) $this->user->id, MARK, 1];
	}
}

$user->fetch(1);
$user->loadRights();
ini_set('memory_limit', '-1');
foreach (array_keys(get_object_vars($conf->global)) as $name) {
	// For this process only: no e-mail, no automatic agenda event, no stock change dated
	// today. The settings chosen by the administrator are left untouched in the database.
	if (preg_match('/^(MAIN_AGENDA_ACTIONAUTO_|STOCK_CALCULATE_|FAC_FORCE_DATE_VALIDATION)/', $name)) {
		$conf->global->$name = '';
	}
}
foreach (['MAIN_DISABLE_ALL_MAILS', 'ORDER_NOCHECK_ONSALE_PRODUCTS_ONVALID', 'SUPPLIER_ORDER_NOCHECK_ONBUY_PRODUCTS_ONVALID'] as $name) {
	// Items withdrawn from sale since then were sold at the time.
	$conf->global->$name = '1';
}
$loader = new Loader($db, $user, ...$arguments);
$loader->run($argv[4] ?? '');
echo $loader->failures ? "FINISHED with {$loader->failures} failures\n" : "FINISHED\n";
