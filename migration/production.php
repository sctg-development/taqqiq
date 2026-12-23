<?php
/**
 * Loader steps for manufacturing, stock and the remaining records.
 *
 * Except for resources and events, these steps delete what a previous run wrote
 * and write it again: with bulk SQL this is faster than looking for differences.
 */
trait Production
{
	/** @var array<int,array<string,mixed>> Stock movements written by movements(), used by the next steps */
	private array $moves = [];
	/** @var array<string,array<string,mixed>> Work orders by number */
	private array $made = [];

	/**
	 * Writes booked hours as text, one line per entry.
	 *
	 * @param array<int,array<string,mixed>> $rows Entries of the "Pointages" table
	 * @return string Empty when there is none
	 */
	private function times(array $rows): string
	{
		$lines = [];
		foreach ($rows as $row) {
			// 1899-12-30 is the zero of Delphi dates: nothing was typed.
			$day = $row['Date'] > '1900' ? substr($row['Date'], 0, 10) : '(sans date)';
			$lines[] = join_parts(' ', $day, $row['Employé'], $row['Centre de charge'], filled($row['Phase']) ? 'phase '.plain($row['Phase']) : '',
				plain($row['Durée']).' h', $row['Prépa.'] ? '(préparation)' : '', filled($row['NC']) ? 'NC '.$row['NC'] : '',
				filled($row['Equipement']) ? 'équipement '.$row['Equipement'] : '', $row['Remarque'], $row['Texte']);
		}
		return $lines ? "== Pointages ==\n".implode("\n", $lines) : '';
	}

	/**
	 * Writes the routings of each product as text.
	 *
	 * Dolibarr can only describe a phase as a "service" line of a bill of
	 * materials, which would change its cost; readable text is a safer place.
	 *
	 * @return array<string,string> By folded product reference
	 */
	private function routings(): array
	{
		static $texts = null;
		if ($texts !== null) {
			return $texts;
		}
		$phases = [];
		foreach ($this->solune->rows('SELECT * FROM Phases ORDER BY "Phase", Recno') as $phase) {
			$phases[fold($phase['Réf. produit']).'|'.fold($phase['Gamme'])][] = '  Phase '.plain($phase['Phase']).' : '
				.str_replace("\n", ' ; ', $this->solune->leftovers('Phases', $phase, ['Réf. produit', 'Gamme', 'Phase']));
		}
		$texts = [];
		foreach ($this->solune->rows('SELECT * FROM Gammes ORDER BY "Gamme", Recno') as $routing) {
			$key = fold($routing['Réf. produit']);
			$text = '== Gamme '.$routing['Gamme']." ==\n".join_parts("\n", str_replace("\n", ' ; ', $this->solune->leftovers('Gammes', $routing, ['Réf. produit', 'Gamme'])),
				...($phases[$key.'|'.fold($routing['Gamme'])] ?? []));
			$texts[$key] = join_parts("\n\n", $texts[$key] ?? '', $text);
		}
		return $texts;
	}

	/**
	 * Writes the bills of materials.
	 *
	 * Repeated components and zero quantities are kept as they are: a drawing may
	 * show the same part in several places, and zero means "as needed".
	 *
	 * @return int Number of bills
	 */
	private function boms(): int
	{
		$prefix = MAIN_DB_PREFIX;
		// Both kinds of links feed one bill per product. The join keeps the exact spelling of the
		// parent reference, because links and products do not always use the same case.
		$parents = [];
		$sources = [
			['SELECT l.*, p."Réf. produit" parent, p."Date création" day FROM Liens_produits l JOIN Produits p ON p."Réf. produit" = l."Réf. produit"', 'Liens_produits', 'Réf. produit liée', 'Qte'],
			['SELECT l.*, p."Réf. produit" parent, p."Date création" day FROM Liens_produits_composants l JOIN Produits p ON p."Réf. produit" = l."Réf. produit"', 'Liens_produits_composants', 'Réf. composant', 'Qte C/P'],
		];
		foreach ($sources as [$sql, $table, $child, $quantity]) {
			foreach ($this->solune->rows($sql.' ORDER BY l."Rep.", l.Recno') as $row) {
				$parents[fold($row['parent'])][] = ['table' => $table, 'child' => $row[$child], 'qty' => (float) $row[$quantity], 'row' => $row, 'column' => $quantity];
			}
		}
		$this->db->begin();
		$this->target->run("UPDATE {$prefix}product SET fk_default_bom = NULL WHERE import_key = '".MARK."'");
		// Work orders point to the bills; workOrders() writes the new identifiers.
		$this->target->run("UPDATE {$prefix}mrp_mo SET fk_bom = NULL WHERE import_key = '".MARK."'");
		$this->target->run("DELETE FROM {$prefix}bom_bomline WHERE import_key = '".MARK."'");
		$this->target->run("DELETE FROM {$prefix}bom_bom WHERE import_key = '".MARK."'");
		$next = $this->target->next('bom_bom');
		$this->ids['bom'] = [];
		// Identifiers are chosen before writing: a bill can then point to the bill of a
		// sub-assembly whatever the order in which they are inserted.
		foreach (array_keys($parents) as $key) {
			$this->ids['bom'][$key] = $next++;
		}
		$bills = $lines = [];
		foreach ($parents as $key => $children) {
			$first = $children[0]['row'];
			$id = $this->ids['bom'][$key];
			$bills[] = [$id, 1, 'BOM-'.$first['parent'], 0, $first['parent'], $this->id('item', $key), $this->routings()[$key] ?? null, 1, 1,
				noon($first['day']), noon($first['day']), $this->user->id, $this->user->id, MARK, 1];
			foreach ($children as $position => $child) {
				$row = $child['row'];
				// The position number on the drawing and the cutting length have no column in
				// Dolibarr. They are what the workshop reads, so they go in the visible description.
				$text = str_replace("\n", ' ; ', $this->solune->leftovers($child['table'], array_diff_key($row, ['parent' => 1, 'day' => 1]),
					['Réf. produit', 'Réf. produit liée', 'Réf. composant', 'Désignation', $child['column'], 'Unité']));
				$bill = $this->ids['bom'][fold($child['child'])] ?? null;
				if ($bill === $id) {
					// A finished part and its raw part share one reference, hence one item since the
					// merge. Opening its own bill would send Dolibarr into an endless loop.
					$bill = null;
					$this->report->add('made_from_itself', $child['table'], $first['parent'], 'the bought part and the made part have the same reference');
				}
				$lines[] = [$id, $this->id('item', $child['child']), $bill, $text, MARK, $child['qty'], 1,
					$this->unit($row['Unité'] ?? 'U'), $position + 1];
			}
		}
		$this->target->insert('bom_bom', ['rowid', 'entity', 'ref', 'bomtype', 'label', 'fk_product', 'note_private', 'qty', 'efficiency',
			'date_creation', 'date_valid', 'fk_user_creat', 'fk_user_valid', 'import_key', 'status'], $bills);
		$this->target->insert('bom_bomline', ['fk_bom', 'fk_product', 'fk_bom_child', 'description', 'import_key', 'qty', 'efficiency', 'fk_unit', 'position'], $lines);
		$this->target->run("UPDATE {$prefix}product p JOIN {$prefix}bom_bom b ON b.fk_product = p.rowid AND b.import_key = '".MARK."' SET p.fk_default_bom = b.rowid");
		$this->db->commit();
		return count($bills);
	}

	/**
	 * Gives the bills of materials the clearer texts written after Solune (see doc/09).
	 *
	 * Separate from boms() so that improved texts can be applied to an instance already
	 * in use: only two columns change, and no identifier does. Texts typed in Dolibarr on
	 * these bills are replaced, as the file is the reference.
	 *
	 * @return int Number of bills found, 0 when the source has no such texts
	 */
	private function descriptions(): int
	{
		// Databases converted before this feature do not have the table.
		if (!$this->solune->rows("SELECT 1 FROM sqlite_master WHERE name = '_descriptions'")) {
			return 0;
		}
		$found = 0;
		$this->db->begin();
		foreach ($this->solune->rows('SELECT * FROM _descriptions') as $row) {
			$where = "import_key = '".MARK."' AND ref = ".$this->target->quote('BOM-'.$row['reference']);
			$this->target->run('UPDATE '.MAIN_DB_PREFIX.'bom_bom SET label = '.$this->target->quote($row['label'])
				.', description = '.$this->target->quote($row['description']).' WHERE '.$where);
			// Counted apart: MySQL reports 0 for a row that already had the right values.
			$found += $this->db->num_rows($this->target->run('SELECT rowid FROM '.MAIN_DB_PREFIX.'bom_bom WHERE '.$where));
		}
		$this->db->commit();
		return $found;
	}

	/**
	 * Writes the work orders, without their materials (see consumption()).
	 *
	 * Dolibarr has planned dates only. They receive the requested dates, and the
	 * real ones go to the extra fields created by setup.php.
	 *
	 * @return int Number of work orders
	 */
	private function workOrders(): int
	{
		$prefix = MAIN_DB_PREFIX;
		$times = $this->solune->groups('SELECT * FROM Pointages WHERE "OF" > 0 ORDER BY "OF", "Date", Recno', 'OF');
		$defects = $this->solune->groups('SELECT * FROM "Non_conformités" WHERE "OF" > 0', 'OF');
		$this->db->begin();
		// Children first: Dolibarr's foreign keys refuse to delete an order still in use.
		// Only orders loaded from Solune are concerned, never those typed by users.
		$mine = "(SELECT rowid FROM {$prefix}mrp_mo WHERE import_key = '".MARK."')";
		$this->target->run("DELETE FROM {$prefix}element_element WHERE targettype = 'mo' AND fk_target IN $mine");
		$this->target->run("DELETE FROM {$prefix}mrp_production WHERE fk_mo IN $mine");
		$this->target->run("DELETE FROM {$prefix}mrp_mo_extrafields WHERE fk_object IN $mine");
		$this->target->run("DELETE FROM {$prefix}mrp_mo WHERE import_key = '".MARK."'");
		$id = $this->target->next('mrp_mo');
		$orders = $extras = $links = [];
		foreach ($this->solune->rows('SELECT * FROM Ordres_de_fabrication ORDER BY "OF"') as $row) {
			$number = plain($row['OF']);
			// Kept in memory: movements and consumption look orders up thousands of times.
			$this->made[$number] = ['id' => $id, 'item' => $this->id('item', $row['Réf. produit'])] + $row;
			$this->ids['work order'][$number] = $id;
			$quantity = (float) $row['Qte lan.'];
			if (!$quantity) {
				// Never launched: the quantity ordered is what remains to be made.
				$quantity = (float) $row['Qte cde'];
				$this->report->add('not_launched', 'Ordres_de_fabrication', $number, 'quantity ordered used: '.$quantity);
			}
			// 1 to be launched, 2 launched, 3 partly finished, 4 finished.
			$status = ['1' => 1, '2' => 2, '3' => 2, '4' => 3][substr($row['Avancement'], 0, 1)];
			$notes = [$this->solune->leftovers('Ordres_de_fabrication', $row, ['OF', 'Client', 'Commande', 'Réf. produit', 'Désignation', 'Qte lan.',
				'Date création', 'Date lancement', 'Date début', 'Date fin', 'P.R.Achats', 'P.R.Stock', 'P.R.Heures', 'Durée tot.', 'D.Déb.Ddée', 'D.Fin ddée'])];
			// Also created as agenda events by events(); here for whoever opens the order.
			foreach ($defects[$number] ?? [] as $defect) {
				$notes[] = "== Non-conformité ==\n".$this->solune->leftovers('Non_conformités', $defect);
			}
			$notes[] = $this->times($times[$number] ?? []);
			$orders[] = [$id, 1, $number, 0, mb_substr((string) $row['Désignation'], 0, 255), $quantity, $this->id('store', MAIN_STORE), $this->id('company', $row['Client']),
				join_parts("\n\n", ...$notes), noon($row['Date création']), noon($row['Date lancement']), $this->user->id, $this->user->id, MARK, $status,
				$this->id('item', $row['Réf. produit']), noon($row['D.Déb.Ddée']), noon($row['D.Fin ddée']), $this->id('bom', $row['Réf. produit'])];
			// Real costs cannot be recomputed by Dolibarr, which only knows today's prices.
			$extras[] = [$id, $row['Date lancement'], $row['Date début'], $row['Date fin'], $row['P.R.Achats'], $row['P.R.Stock'], $row['P.R.Heures'], $row['Durée tot.']];
			if ($this->id('order', $row['Commande'])) {
				$links[] = [$this->id('order', $row['Commande']), 'commande', $id, 'mo'];
			}
			$id++;
		}
		$this->target->insert('mrp_mo', ['rowid', 'entity', 'ref', 'mrptype', 'label', 'qty', 'fk_warehouse', 'fk_soc', 'note_private', 'date_creation', 'date_valid',
			'fk_user_creat', 'fk_user_valid', 'import_key', 'status', 'fk_product', 'date_start_planned', 'date_end_planned', 'fk_bom'], $orders);
		$this->target->insert('mrp_mo_extrafields', ['fk_object', 'solune_lancement', 'solune_debut', 'solune_fin', 'solune_achats', 'solune_stock', 'solune_main_oeuvre', 'solune_duree'], $extras);
		$this->target->insert('element_element', ['fk_source', 'sourcetype', 'fk_target', 'targettype'], $links, 'INSERT IGNORE');
		$this->db->commit();
		return count($orders);
	}

	/**
	 * Writes the lots: component lots, lots of made items, and one serial number per machine sold.
	 *
	 * A lot is created even when it is used up: it is the only place telling which
	 * supplier and which delivery a component of an old machine came from.
	 *
	 * @return int Number of lots
	 */
	private function lots(): int
	{
		$lots = [];
		foreach ($this->solune->rows('SELECT * FROM Stock_composant ORDER BY Recno') as $row) {
			$lots[] = [1, $this->id('item', $row['Réf. composant']), plain($row['Lot']), null, noon($row['Date entrée']),
				$this->solune->leftovers('Stock_composant', $row, ['Réf. composant', 'Lot', 'Date entrée', 'Qte phy.', 'Qte dispo.']), $this->user->id, MARK];
		}
		$machines = $this->machines();
		foreach ($this->solune->rows('SELECT * FROM Stock_produit ORDER BY Recno') as $row) {
			// Machines are named by unit, below.
			if (!isset($machines[$row['Réf. produit']])) {
				$lots[] = [1, $this->id('item', $row['Réf. produit']), product_lot_name($row['OF']), $row['Date entrée'], noon($row['Date entrée']),
					$this->solune->leftovers('Stock_produit', $row, ['Réf. produit', 'OF', 'Date entrée', 'Qte phy.', 'Qte dispo.']), $this->user->id, MARK];
			}
		}
		// The "_sales" table is the list prepared for Taqqiq Explorer: using it here
		// guarantees that both tools agree on what is a machine and on its family.
		$sales = array_column($this->solune->rows('SELECT l.*, s.client, s.familles, s.serie FROM Lignes_de_commande l JOIN _sales s ON s.commande = l."Commande"'
			.' AND s.ligne = l."N° ligne" WHERE s.machine = 1'), null, 'Recno');
		foreach ($machines as $ref => $machine) {
			foreach ($machine['units'] as $unit) {
				$notes = [];
				$first = null;
				foreach ($machine['lines'] as $line => $units) {
					if (in_array($unit, $units, true)) {
						$sale = $sales[$line];
						$first = $first ?? $sale['Date livraison'];
						// The note gathers what after-sales service looks for first.
						$notes[] = join_parts("\n", $sale['Qte'] < 0 ? 'RETOUR' : 'VENTE', 'Client : '.$sale['client'], 'Commande : '.$sale['Commande'].'/'.$sale['N° ligne'],
							filled($sale['N° BL']) ? 'BL : '.plain($sale['N° BL']) : 'Sans BL', 'Livraison : '.$sale['Date livraison'], 'Facture : '.plain($sale['N° facture']),
							'OF : '.$sale['OF'], filled($sale['familles']) ? 'Famille : '.$sale['familles'] : '', filled($sale['serie']) ? 'N° de série cité : '.$sale['serie'] : '');
						if (!filled($sale['N° BL'])) {
							$this->report->add('machine_without_note', 'Lignes_de_commande', $sale['Commande'].'/'.$sale['N° ligne'], $unit.' has a lot but no shipment');
						}
					}
				}
				if (count($machine['units']) > 1) {
					$this->report->add('machine_units', 'Produits', $ref, 'unit named '.$unit);
				}
				$lots[] = [1, $this->id('item', $ref), $unit, null, noon($first), implode("\n\n", $notes), $this->user->id, MARK];
			}
		}
		$this->db->begin();
		$this->target->run('DELETE FROM '.MAIN_DB_PREFIX."product_lot WHERE import_key = 1");
		// This table is the only one whose import key is a number.
		$this->target->insert('product_lot', ['entity', 'fk_product', 'batch', 'manufacturing_date', 'datec', 'note_private', 'fk_user_creat', 'import_key'],
			array_map(static fn($lot) => [...array_slice($lot, 0, -1), 1], $lots));
		$this->db->commit();
		return count($lots);
	}

	/**
	 * Writes the 57 000 stock movements at their original dates.
	 *
	 * The classes are not used here: they date movements today and change the
	 * stock at each call, about a hundred times slower.
	 *
	 * @return int Number of movements
	 */
	private function movements(): int
	{
		$prefix = MAIN_DB_PREFIX;
		$machines = $this->machines();
		// All lookup tables use the same key, "item|lot", because a lot number alone
		// is only unique among components.
		$stores = $costs = $balance = $expected = $orders = [];
		foreach ($this->solune->rows('SELECT s.*, a."N° commande" purchase FROM Stock_composant s LEFT JOIN Achats a ON a."Code" = s."Code"') as $row) {
			$key = $this->id('item', $row['Réf. composant']).'|'.plain($row['Lot']);
			[$stores[$key], $costs[$key], $expected[$key], $orders[$key]] = [$row['Emplacement'], (float) $row['P.A.U.'], (float) $row['Qte phy.'], $row['purchase']];
		}
		foreach ($this->solune->rows('SELECT * FROM Stock_produit') as $row) {
			$key = $this->id('item', $row['Réf. produit']).'|'.product_lot_name($row['OF']);
			[$stores[$key], $costs[$key], $expected[$key]] = [$row['Emplacement'], (float) $row['P.R.U.'], (float) $row['Qte phy.']];
		}
		$this->moves = $units = [];
		foreach (['Mouvements_composants', 'Mouvements_produits'] as $table) {
			$component = $table === 'Mouvements_composants';
			foreach ($this->solune->rows("SELECT * FROM $table ORDER BY \"Date\", Recno") as $row) {
				$ref = $component ? $row['Réf. composant'] : $row['Réf. produit'];
				$lot = $component ? plain($row['Lot']) : product_lot_name($row['OF']);
				if ($row['Mouvement'][0] === '3') {
					// A reservation does not move anything; Dolibarr has no equivalent.
					$this->report->add('reservation', $table, $row['Recno'], join_parts(' ', $row['Date'], $ref, 'lot', $lot, 'x', $row['Qte'], $row['Texte']).' : not loaded');
					continue;
				}
				$sign = $row['Mouvement'][0] === '1' ? 1 : -1;
				$item = $this->id('item', $ref);
				$move = ['key' => $item.'|'.$lot, 'item' => $item, 'lot' => $lot, 'qty' => $sign * (float) $row['Qte'], 'day' => $row['Date'],
					'made' => $component ? null : plain($row['OF']), 'used' => $sign < 0 ? plain($component ? $row['OF'] : $row['OF dest.']) : '',
					'order' => $row['Commande'], 'line' => $row['N° ligne'], 'code' => MARK.':'.$table.':'.$row['Recno'],
					'text' => join_parts(' ', preg_replace('/\s+/u', ' ', plain($row['Texte'])), filled($row['Equipement']) ? 'Equipement '.$row['Equipement'] : '',
						filled($row['NC']) ? 'NC '.$row['NC'] : '', filled($row['Devis']) ? 'Devis '.$row['Devis'] : '') ?: $row['Mouvement']];
				if (!isset($machines[$ref]) || $component) {
					$this->moves[] = $move;
					continue;
				}
				// A machine moves unit by unit, each one under its own number.
				for ($i = 0; $i < (int) $row['Qte']; $i++) {
					$rank = $units[$ref][$sign] = ($units[$ref][$sign] ?? -1) + 1;
					$move['lot'] = $machines[$ref]['units'][$rank % count($machines[$ref]['units'])];
					$move['qty'] = $sign;
					$this->moves[] = $move;
				}
			}
		}
		// Corrections are dated on the last day of the history, so that every earlier
		// date keeps the movements exactly as Solune recorded them.
		$last = max(array_column($this->moves, 'day'));
		foreach ($this->moves as $move) {
			$balance[$move['key']] = ($balance[$move['key']] ?? 0) + $move['qty'];
		}
		foreach ($expected as $key => $quantity) {
			$gap = round($quantity - ($balance[$key] ?? 0), 6);
			if (abs($gap) > 0.00001) {
				// Dolibarr shows stock and history side by side: the correction is visible, not silent.
				[$item, $lot] = explode('|', $key, 2);
				$this->moves[] = ['key' => $key, 'item' => (int) $item, 'lot' => $lot, 'qty' => $gap, 'day' => $last, 'made' => null, 'used' => '', 'order' => null, 'line' => null,
					'code' => MARK.':correction:'.$key, 'text' => 'Écart Solune entre le stock et ses mouvements'];
				$this->report->add('stock_correction', 'Stock', array_search((int) $item, array_map('intval', $this->ids['item']), true).' lot '.$lot, "stock $quantity, movements ".($balance[$key] ?? 0).", correction $gap");
			}
		}
		$this->db->begin();
		$this->target->run("DELETE FROM {$prefix}stock_mouvement WHERE inventorycode LIKE '".MARK.":%'");
		$id = $this->target->next('stock_mouvement');
		$rows = [];
		foreach ($this->moves as $position => $move) {
			// The origin makes the movement clickable in Dolibarr. The most precise document
			// wins: work order, then supplier order, then customer order.
			$origin = [0, null];
			if ($move['used'] !== '' && isset($this->made[$move['used']])) {
				$origin = [$this->made[$move['used']]['id'], 'mo'];
			} elseif ($move['qty'] > 0 && $move['made'] && isset($this->made[$move['made']])) {
				$origin = [$this->made[$move['made']]['id'], 'mo'];
			} elseif ($move['qty'] > 0 && $this->id('supplier order', $orders[$move['key']] ?? '')) {
				$origin = [$this->id('supplier order', $orders[$move['key']]), 'order_supplier'];
			} elseif ($this->id('order', $move['order'])) {
				$origin = [$this->id('order', $move['order']), 'commande'];
			}
			// Kept for consumption(), which links each line to the movement that proves it.
			$this->moves[$position]['id'] = $id;
			$this->moves[$position]['store'] = $store = $this->id('store', $stores[$move['key']] ?? '');
			// 3 and 2 are the "entry" and "exit" types created by documents.
			$rows[] = [$id++, noon($move['day']), $move['item'], $move['lot'], $store, $move['qty'], $costs[$move['key']] ?? 0, $move['qty'] < 0 ? 2 : 3,
				$this->user->id, mb_substr($move['text'], 0, 255), $move['code'], ...$origin];
		}
		$this->target->insert('stock_mouvement', ['rowid', 'datem', 'fk_product', 'batch', 'fk_entrepot', 'value', 'price', 'type_mouvement', 'fk_user_author', 'label',
			'inventorycode', 'fk_origin', 'origintype'], $rows);
		$this->db->commit();
		return count($rows);
	}

	/**
	 * Writes the stock itself, from Solune's stock tables.
	 *
	 * The stock is not computed from the movements: the stock table is what the
	 * company counted and valued, and movements() already explained the gaps.
	 * Empty lots are skipped, as Dolibarr does; they remain in the list of lots.
	 *
	 * @return int Number of lots in stock
	 */
	private function stock(): int
	{
		$prefix = MAIN_DB_PREFIX;
		$machines = $this->machines();
		$stock = $value = [];
		foreach ($this->solune->rows('SELECT "Réf. composant" ref, "Lot" lot, "Emplacement" store, "Qte phy." qty, "P.A.U." cost, 0 made FROM Stock_composant WHERE "Qte phy." <> 0'
			.' UNION ALL SELECT "Réf. produit", "OF", "Emplacement", "Qte phy.", "P.R.U.", 1 FROM Stock_produit WHERE "Qte phy." <> 0') as $row) {
			$item = $this->id('item', $row['ref']);
			$lot = $row['made'] ? (isset($machines[$row['ref']]) ? $machines[$row['ref']]['units'][0] : product_lot_name($row['lot'])) : plain($row['lot']);
			$stock[$item][$this->id('store', $row['store'])][$lot] = (float) $row['qty'];
			$value[$item] = ($value[$item] ?? 0) + $row['qty'] * $row['cost'];
		}
		$this->db->begin();
		$this->target->run("DELETE FROM {$prefix}product_batch WHERE import_key = '".MARK."'");
		$this->target->run("DELETE FROM {$prefix}product_stock WHERE import_key = '".MARK."'");
		// Two levels in Dolibarr: a total per item and warehouse, then the detail by lot.
		$id = $this->target->next('product_stock');
		$places = $batches = [];
		foreach ($stock as $item => $stores) {
			$total = 0;
			foreach ($stores as $store => $lots) {
				$places[] = [$id, $item, $store, array_sum($lots), MARK];
				$total += array_sum($lots);
				foreach ($lots as $lot => $quantity) {
					$batches[] = [$id, (string) $lot, $quantity, MARK];
				}
				$id++;
			}
			if ($total > 0) {
				// Weighted average of the purchase price of the lots present.
				$this->target->update('product', $item, ['pmp' => round($value[$item] / $total, 8)]);
			}
		}
		$this->target->insert('product_stock', ['rowid', 'fk_product', 'fk_entrepot', 'reel', 'import_key'], $places);
		$this->target->insert('product_batch', ['fk_product_stock', 'batch', 'qty', 'import_key'], $batches);
		$this->target->run("UPDATE {$prefix}product p SET stock = (SELECT COALESCE(SUM(reel), 0) FROM {$prefix}product_stock s WHERE s.fk_product = p.rowid)");
		$this->db->commit();
		return count($batches);
	}

	/**
	 * Fills the work orders: what they made, what they used, and their sub-assemblies.
	 *
	 * Quantities come from the real movements. A sub-assembly used directly by its
	 * parent never went through the stock in Solune: it is shown as consumed,
	 * without a movement, rather than inventing one.
	 *
	 * @return int Number of lines
	 */
	private function consumption(): int
	{
		// "used": what went out for an order; "entered": what an order put in stock;
		// "left": what was later taken from that stock, whoever took it.
		$used = $entered = $left = [];
		foreach ($this->moves as $move) {
			if ($move['used'] !== '' && isset($this->made[$move['used']])) {
				$used[$move['used']][$move['item']][] = [-$move['qty'], $move['store'], $move['lot'], $move['id'], $move['day']];
			}
			if ($move['made'] && $move['qty'] > 0) {
				$entered[$move['made']][] = $move;
			} elseif ($move['made']) {
				$left[$move['made']] = ($left[$move['made']] ?? 0) - $move['qty'];
			}
		}
		$children = [];
		foreach ($this->made as $number => $order) {
			$parent = plain($order['OF père']);
			if (filled($order['OF père']) && isset($this->made[$parent])) {
				// The part that went through the stock is already counted by its movements.
				$direct = (float) $order['Qte cons.'] - ($left[$number] ?? 0);
				if ($direct > 0) {
					$used[$parent][$order['item']][] = [$direct, null, null, null, $order['Date fin'] ?? $order['Date création']];
				}
				$children[$parent][$order['item']][] = $order;
			}
		}
		$id = $this->target->next('mrp_production');
		$rows = $parents = [];
		foreach ($this->made as $number => $order) {
			$position = 1;
			$created = noon($order['Date création']);
			// By reference: each call takes the next identifier and the next position.
			$line = function (int $item, float $quantity, string $role, ?int $of, $store, $lot, $move, $day) use (&$id, &$position, $order, $created): array {
				return [$id++, $order['id'], $position++, $item, $store, $quantity, $lot, $role, $of, $move, noon($day) ?? $created, $this->user->id, MARK];
			};
			$quantity = (float) ($order['Qte lan.'] ?: $order['Qte cde']);
			// Lines come in pairs: the plan ("to produce", "to consume") and the facts
			// ("produced", "consumed"), which refer to the plan they fulfil.
			$target = $id;
			$rows[] = $line($order['item'], $quantity, 'toproduce', null, $this->id('store', MAIN_STORE), null, null, null);
			$rest = (float) $order['Qte ter.b.'];
			foreach ($entered[$number] ?? [] as $move) {
				// Entries beyond the quantity made are parts put back in stock after having been
				// taken out. The movement is kept, but it is not a production.
				$made = round(min($move['qty'], $rest), 6);
				if ($made < $move['qty']) {
					$this->report->add('put_back_in_stock', 'Mouvements_produits', $number, $move['day'].' : '.($move['qty'] - $made).' entered in stock, not counted as made');
				}
				if ($made > 0) {
					$rows[] = $line($order['item'], $made, 'produced', $target, $move['store'], $move['lot'], $move['id'], $move['day']);
					$rest -= $made;
				}
			}
			if ($rest > 0.00001) {
				$rows[] = $line($order['item'], $rest, 'produced', $target, null, null, null, $order['Date fin']);
			}
			// Sub-assemblies not used yet still need a line, to hang the child order on.
			foreach (($used[$number] ?? []) + ($children[$number] ?? []) as $item => $unused) {
				$uses = $used[$number][$item] ?? [];
				$total = array_sum(array_column($uses, 0)) ?: array_sum(array_column($children[$number][$item] ?? [], 'Qte lan.'));
				$planned = $id;
				$rows[] = $line($item, $total, 'toconsume', null, $this->id('store', MAIN_STORE), null, null, null);
				foreach ($uses as [$amount, $store, $lot, $move, $day]) {
					$rows[] = $line($item, $amount, 'consumed', $planned, $store, $lot, $move, $day);
				}
				foreach ($children[$number][$item] ?? [] as $child) {
					$parents[$planned][] = $child['id'];
				}
			}
		}
		$this->db->begin();
		$this->target->insert('mrp_production', ['rowid', 'fk_mo', 'position', 'fk_product', 'fk_warehouse', 'qty', 'batch', 'role', 'fk_mrp_production',
			'fk_stock_movement', 'date_creation', 'fk_user_creat', 'import_key'], $rows);
		foreach ($parents as $line => $ids) {
			$this->target->run('UPDATE '.MAIN_DB_PREFIX."mrp_mo SET fk_parent_line = $line WHERE rowid IN (".implode(',', $ids).')');
		}
		$this->db->commit();
		return count($rows);
	}

	/**
	 * Writes the quantities received on supplier orders, by lot when Solune knows it.
	 *
	 * @return int Number of receipt lines
	 */
	private function receipts(): int
	{
		$prefix = MAIN_DB_PREFIX;
		// The first entry of a lot is its purchase; the lot table only holds what is left.
		$quantities = [];
		foreach ($this->moves as $move) {
			if ($move['qty'] > 0) {
				$quantities[$move['key']] = ($quantities[$move['key']] ?? 0) + $move['qty'];
			}
		}
		$lots = $this->solune->groups('SELECT * FROM Stock_composant WHERE "Code" > 0 ORDER BY "Lot"', 'Code');
		$rows = [];
		foreach ($this->purchases() as $number => $lines) {
			foreach ($lines as $line) {
				$id = $this->id('purchase line', $line['Recno']);
				$item = $this->id('item', $line['Réf. composant']);
				// The purchase line gives the received quantity; lots only tell how it was split.
				// What no lot explains is still written, without a lot number.
				$rest = (float) $line['Qte récep.'];
				// Free lines cannot be received: Dolibarr only receives catalogue items.
				if (!$id || !$item || !$rest) {
					continue;
				}
				$head = [$this->id('supplier order', $number), $id, 'supplier_order', $item];
				foreach ($lots[plain($line['Code'])] ?? [] as $lot) {
					$quantity = min($rest, $quantities[$this->id('item', $lot['Réf. composant']).'|'.plain($lot['Lot'])] ?? 0);
					if ($quantity > 0) {
						$rows[] = [...$head, $quantity, $this->id('store', $lot['Emplacement']), plain($lot['Lot']), plain($lot['N° BL']), 1, $this->user->id, noon($lot['Date entrée'])];
						$rest = round($rest - $quantity, 6);
					}
				}
				if ($rest > 0) {
					$rows[] = [...$head, $rest, $this->id('store', MAIN_STORE), null, null, 1, $this->user->id, noon($line['Date livraison'])];
				}
			}
		}
		$this->db->begin();
		$this->target->run("DELETE FROM {$prefix}receptiondet_batch WHERE fk_reception IS NULL AND element_type = 'supplier_order'"
			." AND fk_element IN (SELECT rowid FROM {$prefix}commande_fournisseur WHERE import_key = '".MARK."')");
		$this->target->insert('receptiondet_batch', ['fk_element', 'fk_elementdet', 'element_type', 'fk_product', 'qty', 'fk_entrepot', 'batch', 'comment', 'status', 'fk_user', 'datec'], $rows);
		$this->db->commit();
		return count($rows);
	}

	/**
	 * Tells which lots and which machines were shipped by each delivery note.
	 *
	 * This is what answers "to whom did we sell this serial number?" in Dolibarr:
	 * the lot page lists the shipments found here. Only delivery notes known to
	 * Solune are concerned; no shipment is invented for the others.
	 *
	 * @return int Number of lots shipped
	 */
	private function shippedLots(): int
	{
		$prefix = MAIN_DB_PREFIX;
		$lines = [];
		$result = $this->target->run("SELECT SUBSTRING(d.import_key, 2) line, e.rowid, e.fk_product, e.qty FROM {$prefix}expeditiondet e"
			." JOIN {$prefix}commandedet d ON d.rowid = e.fk_elementdet JOIN {$prefix}expedition x ON x.rowid = e.fk_expedition WHERE x.import_key = '".MARK."'");
		while ($row = $this->db->fetch_object($result)) {
			$lines[$row->line] = $row;
		}
		// Rows of the current stock, required by Dolibarr; 0 once the lot is used up.
		$present = $this->target->map("SELECT CONCAT(s.fk_product, '|', b.batch), b.rowid FROM {$prefix}product_batch b JOIN {$prefix}product_stock s ON s.rowid = b.fk_product_stock");
		// Goods taken out for a customer order without a work order were shipped as they are.
		$exits = [];
		foreach ($this->moves as $move) {
			if ($move['qty'] < 0 && $move['used'] === '' && filled($move['order'])) {
				$exits[$move['order'].'/'.$move['line']][] = $move;
			}
		}
		// Machines rarely have movements in Solune: their units come from the order lines.
		$rows = $serials = [];
		foreach ($this->machines() as $machine) {
			$serials += $machine['lines'];
		}
		foreach ($this->solune->rows('SELECT Recno, "Commande", "N° ligne", "Qte" FROM Lignes_de_commande WHERE "N° BL" > 0') as $row) {
			$line = $lines[$row['Recno']] ?? null;
			if (!$line) {
				continue;
			}
			if (isset($serials[$row['Recno']])) {
				foreach ($serials[$row['Recno']] as $unit) {
					$rows[] = [$line->rowid, $unit, $row['Qte'] < 0 ? -1 : 1, 0, $this->id('store', MAIN_STORE)];
				}
				continue;
			}
			$total = 0;
			foreach ($exits[$row['Commande'].'/'.$row['N° ligne']] ?? [] as $move) {
				// Other items taken out for the same line are packing or replacements, not the goods.
				if ($move['item'] === (int) $line->fk_product) {
					$rows[] = [$line->rowid, $move['lot'], -$move['qty'], (int) ($present[fold($move['key'])] ?? 0), $move['store']];
					$total -= $move['qty'];
				}
			}
			if ($total && abs($total - $row['Qte']) > 0.00001) {
				$this->report->add('shipped_lots_gap', 'Lignes_de_commande', $row['Commande'].'/'.$row['N° ligne'], "$total taken out of stock for {$row['Qte']} delivered");
			}
		}
		$this->db->begin();
		$this->target->run("DELETE b FROM {$prefix}expeditiondet_batch b JOIN {$prefix}expeditiondet d ON d.rowid = b.fk_expeditiondet"
			." JOIN {$prefix}expedition e ON e.rowid = d.fk_expedition WHERE e.import_key = '".MARK."'");
		$this->target->insert('expeditiondet_batch', ['fk_expeditiondet', 'batch', 'qty', 'fk_origin_stock', 'fk_warehouse'], $rows);
		$this->db->commit();
		return count($rows);
	}

	/**
	 * Creates equipment and work centres.
	 *
	 * Work centres become "workstations", where the hourly rate has a real field.
	 * The human type is used for all: Solune only booked the time of people.
	 *
	 * @return int Number of records
	 */
	private function resources(): int
	{
		$prefix = MAIN_DB_PREFIX;
		// Created through the classes and never rewritten: users may complete these
		// records, and there are too few of them for speed to matter.
		$known = $this->target->map("SELECT ref, rowid FROM {$prefix}resource");
		$centres = $this->target->map("SELECT ref, rowid FROM {$prefix}workstation_workstation");
		$equipment = $this->solune->rows('SELECT * FROM Equipements ORDER BY Recno');
		foreach ($equipment as $row) {
			if (!isset($known[fold($row['Equipement'])])) {
				$this->attempt('Equipements', $row['Equipement'], function () use ($row) {
					$resource = new Dolresource($this->db);
					$resource->ref = $row['Equipement'];
					$resource->description = $row['Désignation'];
					$resource->note_private = $this->solune->leftovers('Equipements', $row, ['Equipement', 'Désignation']);
					$id = $this->check($resource->create($this->user, 1), $resource);
					$this->target->update('resource', $id, ['datec' => noon($row['Date création']), 'note_private' => $resource->note_private, 'import_key' => MARK]);
				});
			}
		}
		$stations = $this->solune->rows('SELECT * FROM Centres_de_charge ORDER BY Recno');
		foreach ($stations as $row) {
			if (!isset($centres[fold($row['Centre de charge'])])) {
				$this->attempt('Centres_de_charge', $row['Centre de charge'], function () use ($row) {
					$station = new Workstation($this->db);
					$station->ref = $row['Centre de charge'];
					$station->label = $row['Désignation'];
					$station->type = 'HUMAN';
					$station->status = 1;
					$station->thm_operator_estimated = (float) ($row['Taux horaire'] ?: $row['Taux h.emp.moy.']);
					$station->note_private = $this->solune->leftovers('Centres_de_charge', $row, ['Centre de charge', 'Désignation']);
					$id = $this->check($station->create($this->user, 1), $station);
					$this->target->update('workstation_workstation', $id, ['date_creation' => noon($row['Date création']), 'import_key' => MARK]);
				});
			}
		}
		return count($equipment) + count($stations);
	}

	/**
	 * Creates agenda events for Solune's events and non-conformities.
	 *
	 * Dolibarr has no quality module. An event keeps the date and the link to the
	 * company or to the order; the causes and the actions taken are in its note.
	 *
	 * @return int Number of events
	 */
	private function events(): int
	{
		$prefix = MAIN_DB_PREFIX;
		$this->db->begin();
		// Events have no reference to recognise them by, so they are replaced.
		$this->target->run("DELETE r FROM {$prefix}actioncomm_resources r JOIN {$prefix}actioncomm a ON a.id = r.fk_actioncomm WHERE a.import_key = '".MARK."'");
		$this->target->run("DELETE FROM {$prefix}actioncomm WHERE import_key = '".MARK."'");
		$this->db->commit();
		$count = 0;
		foreach (['Evènements' => 'Description', 'Non_conformités' => 'Nature'] as $table => $title) {
			foreach ($this->solune->rows("SELECT * FROM \"$table\"") as $row) {
				$count++;
				$this->attempt($table, $row['NC'] ?? $row['Date'], function () use ($table, $title, $row) {
					$event = new ActionComm($this->db);
					$event->type_code = 'AC_OTH';
					$event->label = join_parts(' ', isset($row['NC']) ? 'NC '.$row['NC'].' -' : '', $row[$title]) ?: $table;
					$event->datep = stamp($row['Date']);
					$event->fulldayevent = 1;
					$event->percentage = 100;
					$event->userownerid = $this->user->id;
					$company = $this->id('company', ($row['Fournisseur'] ?? '') ?: ($row['Client'] ?? ''));
					$event->socid = $company;
					// An event has one linked object: the work order is more precise than the order.
					if (filled($row['OF'] ?? null) && isset($this->made[plain($row['OF'])])) {
						[$event->fk_element, $event->elementid, $event->elementtype] = [$this->made[plain($row['OF'])]['id'], $this->made[plain($row['OF'])]['id'], 'mo'];
					} elseif ($this->id('order', $row['Commande'])) {
						[$event->fk_element, $event->elementid, $event->elementtype] = [$this->id('order', $row['Commande']), $this->id('order', $row['Commande']), 'order'];
					}
					$event->note_private = $this->solune->leftovers($table, $row, ['Date']);
					$id = $this->check($event->create($this->user, 1), $event);
					$this->target->run('UPDATE '.MAIN_DB_PREFIX."actioncomm SET import_key = '".MARK."', datec = ".$this->target->quote(noon($row['Date']))." WHERE id = $id");
				});
			}
		}
		return $count;
	}

	/**
	 * Lists in the report what has no place in Dolibarr, so that nothing disappears silently.
	 *
	 * @return int Number of records left out
	 */
	private function leftOut(): int
	{
		$count = 0;
		// Some name an order that was deleted from Solune, hence the outer join.
		$orphans = $this->solune->rows('SELECT p.* FROM Pointages p LEFT JOIN Commandes c ON c."Commande" = p."Commande"'
			.' WHERE COALESCE(p."OF", 0) = 0 AND c."Commande" IS NULL');
		foreach ($orphans as $row) {
			$count++;
			$this->report->add('time_without_document', 'Pointages', $row['Recno'], str_replace("== Pointages ==\n", '', $this->times([$row])).' : not loaded');
		}
		foreach (['Documents_qualites' => 'Titre', 'Liste_matieres' => 'Matière', 'Devises_2aires' => 'Devise 2aire', 'Situations' => 'Situation'] as $table => $column) {
			foreach ($this->solune->rows("SELECT * FROM \"$table\"") as $row) {
				$count++;
				$this->report->add('no_equivalent', $table, $row[$column], str_replace("\n", ' ; ', $this->solune->leftovers($table, $row)).' : not loaded');
			}
		}
		// Only a count: this table holds personal data and passwords.
		$staff = $this->solune->rows('SELECT COUNT(*) n FROM Personnel')[0]['n'];
		$this->report->add('no_equivalent', 'Personnel', $staff.' records', 'staff is deliberately not loaded');
		return $count + $staff;
	}
}
