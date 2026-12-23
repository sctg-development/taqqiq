<?php
/**
 * Loader steps for commercial documents: purchases, quotes, sales, shipments, invoices, payments.
 *
 * Every document follows the same path: the class creates a draft, because it
 * computes totals and links, then one SQL update gives it its real number, dates
 * and status. The usual validation is skipped on purpose: it would renumber
 * the document, date it today and might notify the customer.
 */
trait Documents
{
	/** @var ?int Bank account receiving every old payment */
	private ?int $account = null;

	/**
	 * Builds a document line in the form expected by the classes.
	 *
	 * @param array<string,mixed> $row Solune line
	 * @param string $table Solune table, to keep the other columns
	 * @param float $invoiceDiscount Early-payment discount of the whole invoice
	 * @param string $more Text added to the "Solune" field of the line
	 * @return array<string,mixed>
	 */
	private function line(array $row, string $table, float $invoiceDiscount = 0, string $more = ''): array
	{
		$price = $table === 'Achats' ? 'P.A.U.' : 'P.V.U.';
		$item = ($row['Réf. produit'] ?? '') ?: ($row['Réf. composant'] ?? '');
		$known = $item === '' ? null : $this->id('item', $item);
		if ($item !== '' && !$known && !$this->limit) {
			$this->report->add('unknown_item', $table, $row['Recno'], $item.' kept as a free line');
		}
		$rest = $this->solune->leftovers($table, $row, array_merge(['Commande', 'Devis', 'N° commande', 'Désignation', 'Qte', 'Unité',
			$price, 'TVA', 'Remise', 'Annulée', 'Annulé', 'Fournisseur'], $known ? ['Réf. produit', 'Réf. composant'] : []));
		return [
			'desc' => plain($row['Désignation']) ?: '(sans désignation)', 'subprice' => (float) $row[$price], 'qty' => (float) $row['Qte'],
			'tva_tx' => (float) $row['TVA'], 'remise_percent' => discount($row['Remise'], $invoiceDiscount), 'fk_product' => $known,
			'fk_unit' => $this->unit($row['Unité']), 'array_options' => ['options_solune' => join_parts("\n", $rest, $more)],
			// The classes read all these properties without testing that they exist.
			'product_type' => 0, 'localtax1_tx' => 0, 'localtax2_tx' => 0, 'info_bits' => 0, 'special_code' => 0, 'fk_remise_except' => 0,
			'date_start' => '', 'date_end' => '', 'vat_src_code' => '', 'fk_parent_line' => 0, 'fk_fournprice' => null, 'pa_ht' => 0,
			'label' => '', 'ref_ext' => '', 'ref_supplier' => '', 'ref_fourn' => '', 'rang' => -1, 'multicurrency_subprice' => 0, 'subprice_ttc' => 0, 'origin' => '',
			'origin_type' => '', 'origin_id' => 0, 'id' => 0, 'fk_code_ventilation' => 0, 'fk_fac_rec_source' => 0, 'fk_prev_id' => 0, 'situation_percent' => 100,
		];
	}

	/**
	 * Marks the lines of a new document with the identifier of their Solune line.
	 *
	 * Shipments, receipts and lots need to find the line again, also in a later run.
	 * The position is set too, as some of the classes leave it at zero.
	 *
	 * @param string $table Dolibarr line table
	 * @param string $parent Column holding the document
	 * @param int $id Document
	 * @param array<int,array<string,mixed>> $rows Solune lines, in the order of creation
	 */
	private function markLines(string $table, string $parent, int $id, array $rows): void
	{
		$lines = $this->target->column('SELECT rowid FROM '.MAIN_DB_PREFIX."$table WHERE $parent = $id ORDER BY rowid");
		if (count($lines) !== count($rows)) {
			throw new RuntimeException(count($rows).' lines expected in '.$table.', '.count($lines).' created');
		}
		foreach (array_values($rows) as $position => $row) {
			$this->target->update($table, (int) $lines[$position], ['import_key' => 'S'.$row['Recno'], 'rang' => $position + 1]);
		}
	}

	/**
	 * Loads the marks written by markLines().
	 *
	 * @param string $map Lookup table to fill, keyed by Solune record number
	 * @param string $table Dolibarr line table
	 */
	private function lineIds(string $map, string $table): void
	{
		$this->ids[$map] = $this->target->map('SELECT SUBSTRING(import_key, 2), rowid FROM '.MAIN_DB_PREFIX."$table WHERE import_key LIKE 'S%'");
	}

	/**
	 * Aligns the totals of a document with the printed one.
	 *
	 * Dolibarr rounds each line, Solune rounded the total: they may differ by a
	 * few cents. The paid amount is the printed one, so the difference goes to the
	 * biggest line. A larger gap would mean a loading error and is never hidden.
	 *
	 * @param string $header Document table
	 * @param string $lines Line table
	 * @param string $parent Column of the line table holding the document
	 * @param int $id Document
	 * @param float $net Printed total without tax
	 * @param float $gross Printed total with tax
	 * @param int $parts Number of Solune documents grouped in this one
	 */
	private function exactTotals(string $header, string $lines, string $parent, int $id, float $net, float $gross, int $parts = 1): void
	{
		$prefix = MAIN_DB_PREFIX;
		$total = $this->db->fetch_object($this->target->run("SELECT ref, total_ht, total_tva FROM $prefix$header WHERE rowid = $id"));
		$gap = round($net - $total->total_ht, 2);
		$taxGap = round($gross - $net - $total->total_tva, 2);
		if (!$gap && !$taxGap) {
			return;
		}
		if (max(abs($gap), abs($taxGap)) > 0.0501 * $parts) {
			$this->report->add('total_mismatch', $header, $total->ref, "Solune $net / $gross, lines give {$total->total_ht} + tax {$total->total_tva}, left as is");
			return;
		}
		// Supplier invoice lines have an older name for the tax column.
		$tax = $lines === 'facture_fourn_det' ? 'tva' : 'total_tva';
		$this->target->run("UPDATE $prefix$lines SET total_ht = total_ht + $gap, $tax = $tax + $taxGap, total_ttc = total_ttc + $gap + $taxGap,"
			." multicurrency_total_ht = total_ht, multicurrency_total_tva = $tax, multicurrency_total_ttc = total_ttc"
			." WHERE $parent = $id ORDER BY ABS(total_ht) DESC LIMIT 1");
		$values = ['total_ht' => round($net, 2), 'total_tva' => round($gross - $net, 2), 'total_ttc' => round($gross, 2)];
		foreach ($values as $column => $value) {
			$values['multicurrency_'.$column] = $value;
		}
		$this->target->update($header, $id, $values);
		$this->report->add('cents', $header, $total->ref, "total without tax adjusted by $gap, tax by $taxGap");
	}

	/**
	 * Links the contact quoted by a document.
	 *
	 * @param string $table Contacts_clients or Contacts_fournisseurs
	 * @param mixed $company Company name
	 * @param mixed $contact Short name of the contact
	 * @param string $type "element CODE" of the contact dictionary
	 * @param int $id Document
	 */
	private function contact(string $table, $company, $contact, string $type, int $id): void
	{
		$person = $this->id($table, $company.'|'.$contact);
		$role = $this->id('contact type', $type);
		if ($person && $role) {
			$this->target->insert('element_contact', ['datecreate', 'statut', 'element_id', 'fk_c_type_contact', 'fk_socpeople'],
				[[gmdate('Y-m-d H:i:s'), 4, $id, $role, $person]], 'INSERT IGNORE');
		} elseif (filled($contact) && !$this->limit) {
			$this->report->add('unknown_contact', $table, $company, $contact.' only kept in the note of '.$type.' '.$id);
		}
	}

	/**
	 * Purchase lines by order number, each with the uses it was bought for.
	 *
	 * @return array<string,array<int,array<string,mixed>>>
	 */
	private function purchases(): array
	{
		static $purchases = null;
		return $purchases ??= $this->solune->groups('SELECT * FROM Achats WHERE "N° commande" IS NOT NULL ORDER BY "N° commande", "Code"', 'N° commande');
	}

	/**
	 * Creates supplier orders.
	 *
	 * @return int Number of orders
	 */
	private function supplierOrders(): int
	{
		$this->resume('supplier order', 'commande_fournisseur', 'Commandes_fournisseurs');
		$uses = $this->solune->groups('SELECT * FROM Affectations_achats ORDER BY Recno', 'Code');
		foreach ($this->solune->rows('SELECT * FROM Achats WHERE "N° commande" IS NULL') as $row) {
			$this->report->add('purchase_without_order', 'Achats', $row['Code'], $row['Désignation'].' x '.$row['Qte'].' : not loaded');
		}
		$rows = $this->solune->rows('SELECT * FROM Commandes_fournisseurs ORDER BY "N° commande"');
		foreach ($this->sample($rows) as $row) {
			$number = plain($row['N° commande']);
			if ($this->id('supplier order', $number)) {
				continue;
			}
			$this->attempt('Commandes_fournisseurs', $number, function () use ($row, $number, $uses) {
				$lines = $cancelled = [];
				foreach ($this->purchases()[$number] ?? [] as $line) {
					if ($line['Annulé']) {
						$cancelled[] = 'Ligne annulée : '.str_replace("\n", ' ; ', $this->solune->leftovers('Achats', $line));
						$this->report->add('cancelled_line', 'Achats', $line['Code'], 'kept in the note of supplier order '.$number);
					} else {
						$lines[] = $line;
					}
				}
				$order = new CommandeFournisseur($this->db);
				$order->socid = $this->id('company', $row['Fournisseur']);
				$order->date_commande = stamp($row['Date']);
				$order->cond_reglement_id = $this->term($row['Conditions']);
				$order->note_public = $row['Texte'];
				$order->note_private = join_parts("\n", $this->solune->leftovers('Commandes_fournisseurs', $row,
					['N° commande', 'Fournisseur', 'Date', 'Texte', 'Montant HT', 'Montant TTC']), ...$cancelled);
				foreach ($lines as $line) {
					$texts = [];
					foreach ($uses[plain($line['Code'])] ?? [] as $use) {
						$texts[] = 'Affecté à : '.str_replace("\n", ' ; ', $this->solune->leftovers('Affectations_achats', $use,
							['Code', 'Fournisseur', 'Réf. composant', 'Désignation']));
					}
					$order->lines[] = (object) $this->line($line, 'Achats', 0, implode("\n", $texts));
				}
				$id = $this->check($order->create($this->user, 1), $order);
				$this->markLines('commande_fournisseurdet', 'fk_commande', $id, $lines);
				$received = array_filter($lines, static fn($line) => filled($line['Qte récep.']));
				$promised = array_filter(array_column($lines, 'Délai'));
				$this->target->update('commande_fournisseur', $id, ['ref' => $number, 'ref_ext' => MARK.':Commandes_fournisseurs:'.$number,
					// 6 cancelled, 5 received, 4 partly received, 3 ordered.
					'fk_statut' => !$lines && $cancelled ? 6 : ($row['Date récep.tot.'] ? 5 : ($received ? 4 : 3)),
					'billed' => $this->supplierInvoiceKey($row) ? 1 : 0, 'import_key' => MARK, 'fk_user_valid' => $this->user->id,
					// The class only sets the order date when the order is sent, a step skipped here.
					'date_commande' => $row['Date'], 'date_creation' => noon($row['Date']), 'date_valid' => noon($row['Date']), 'date_approve' => noon($row['Date']),
					'date_livraison' => $promised ? noon(max($promised)) : null]);
				$this->contact('Contacts_fournisseurs', $row['Fournisseur'], $row['Contact f.'], 'order_supplier CUSTOMER', $id);
				$this->exactTotals('commande_fournisseur', 'commande_fournisseurdet', 'fk_commande', $id, (float) $row['Montant HT'], (float) $row['Montant TTC']);
				$this->ids['supplier order'][$number] = $id;
			});
		}
		$this->lineIds('purchase line', 'commande_fournisseurdet');
		return count($rows);
	}

	/**
	 * Identifies the invoice a supplier order belongs to.
	 *
	 * Solune has no supplier invoice, only a number typed on each order: orders of
	 * one supplier with the same number and the same date are one invoice.
	 *
	 * @param array<string,mixed> $row Supplier order
	 * @return string Empty when the order was never invoiced nor paid
	 */
	private function supplierInvoiceKey(array $row): string
	{
		if (!filled($row['N° facture'])) {
			return $row['Date facture'] || filled($row['Déjà payé']) ? 'order|'.plain($row['N° commande']) : '';
		}
		return implode('|', [fold($row['Fournisseur']), fold($row['N° facture']), $row['Date facture']]);
	}

	/**
	 * Creates supplier invoices and their payments.
	 *
	 * @return int Number of invoices
	 */
	private function supplierInvoices(): int
	{
		$this->resume('supplier invoice', 'facture_fourn', 'Commandes_fournisseurs');
		$payments = $this->solune->groups('SELECT * FROM "Règlements_fournisseurs" ORDER BY Recno', 'N° commande');
		$groups = $used = [];
		foreach ($this->solune->rows('SELECT * FROM Commandes_fournisseurs ORDER BY "N° commande"') as $row) {
			$key = $this->supplierInvoiceKey($row);
			if ($key !== '') {
				$groups[$key][] = $row;
			}
		}
		// Numbers are given over the full list, so that a rehearsal or a second run names them alike.
		$names = [];
		foreach ($groups as $key => $rows) {
			$name = plain($rows[0]['N° facture']) ?: 'SANS-N°-'.plain($rows[0]['N° commande']);
			$unique = fold($rows[0]['Fournisseur']).'|'.fold($name);
			// Dolibarr refuses the same number twice for a supplier: the date tells them apart.
			$names[$key] = isset($used[$unique]) ? $name.' ('.$rows[0]['Date facture'].')' : $name;
			$used[$unique] = true;
		}
		foreach ($this->sample($groups) as $key => $rows) {
			$first = plain($rows[0]['N° commande']);
			if (!$this->id('supplier invoice', $first)) {
				$this->attempt('Commandes_fournisseurs', $first.' invoice', fn() => $this->supplierInvoice($rows, $names[$key], $payments));
			}
		}
		return count($groups);
	}

	/**
	 * Creates one supplier invoice.
	 *
	 * @param array<int,array<string,mixed>> $orders Supplier orders it covers
	 * @param string $name Number of the supplier
	 * @param array<string,array<int,array<string,mixed>>> $payments Payments by order
	 */
	private function supplierInvoice(array $orders, string $name, array $payments): void
	{
		$first = $orders[0];
		$numbers = array_map(static fn($order) => plain($order['N° commande']), $orders);
		$paid = [];
		foreach ($numbers as $number) {
			$paid = array_merge($paid, $payments[$number] ?? []);
		}
		$date = $first['Date facture'];
		if (!$date) {
			// The only certain date is the one of the payment; it is reported, not presented as the original.
			$date = $paid[0]['Date règl.'];
			$this->report->add('missing_invoice_date', 'Commandes_fournisseurs', $numbers[0], 'date of the payment used: '.$date);
		}
		if (!filled($first['N° facture'])) {
			$this->report->add('missing_invoice_number', 'Commandes_fournisseurs', $numbers[0], 'named '.$name);
		} elseif ($name !== plain($first['N° facture'])) {
			$this->report->add('repeated_invoice_number', 'Commandes_fournisseurs', $numbers[0], $first['N° facture'].' already used by this supplier, named '.$name);
		}
		$due = array_filter(array_column($orders, 'Echéance'));
		if (count($orders) > 1) {
			$this->report->add('grouped_invoice', 'Commandes_fournisseurs', $numbers[0], $name.' covers supplier orders '.implode(', ', $numbers)
				.(count(array_unique($due)) > 1 ? ' ; several due dates: '.implode(', ', array_unique($due)).', the latest is kept' : ''));
		}
		$invoice = new FactureFournisseur($this->db);
		$invoice->socid = $this->id('company', $first['Fournisseur']);
		$invoice->ref_supplier = $name;
		$invoice->type = FactureFournisseur::TYPE_STANDARD;
		$invoice->date = stamp($date);
		$invoice->date_echeance = stamp($due ? max($due) : null);
		$invoice->cond_reglement_id = $this->term($first['Conditions']);
		$notes = $lines = [];
		foreach ($orders as $order) {
			$notes[] = $this->solune->leftovers('Commandes_fournisseurs', $order, ['Fournisseur', 'Date', 'Date récep.tot.', 'Date paiement', 'Montant HT', 'Montant TTC', 'Déjà payé', 'Texte']);
			foreach ($this->purchases()[plain($order['N° commande'])] ?? [] as $line) {
				if (!$line['Annulé']) {
					$lines[] = $line;
					$invoice->lines[] = (object) $this->line($line, 'Achats', 0, 'Commande fournisseur : '.plain($order['N° commande']));
				}
			}
		}
		$invoice->note_private = join_parts("\n\n", ...$notes);
		$id = $this->check($invoice->create($this->user), $invoice);
		$this->markLines('facture_fourn_det', 'fk_facture_fourn', $id, $lines);
		$settled = count(array_filter(array_column($orders, 'Date paiement'))) === count($orders);
		$this->target->update('facture_fourn', $id, ['ref' => 'FF-'.$numbers[0], 'ref_ext' => MARK.':Commandes_fournisseurs:'.$numbers[0],
			'import_key' => MARK, 'datec' => noon($date), 'date_valid' => $date, 'fk_user_valid' => $this->user->id,
			'fk_statut' => $settled ? 2 : 1, 'paye' => $settled ? 1 : 0, 'date_closing' => $settled ? noon(max(array_column($orders, 'Date paiement'))) : null]);
		foreach ($numbers as $number) {
			if ($this->id('supplier order', $number)) {
				$this->target->link('order_supplier', $this->id('supplier order', $number), 'invoice_supplier', $id);
			}
		}
		$this->exactTotals('facture_fourn', 'facture_fourn_det', 'fk_facture_fourn', $id, array_sum(array_column($orders, 'Montant HT')),
			array_sum(array_column($orders, 'Montant TTC')), count($orders));
		foreach ($paid as $payment) {
			$this->payment('Règlements_fournisseurs', $payment, $id, $invoice->socid, $first['Fournisseur'], 'N° commande');
		}
		$this->ids['supplier invoice'][$numbers[0]] = $id;
	}

	/**
	 * Records one payment and its bank line.
	 *
	 * @param string $table Solune table of payments
	 * @param array<string,mixed> $row Payment
	 * @param int $invoice Dolibarr invoice
	 * @param int $company Dolibarr third party
	 * @param string $name Its name
	 * @param string $owner Column naming the invoice or the order paid
	 */
	private function payment(string $table, array $row, int $invoice, int $company, string $name, string $owner): void
	{
		$amount = (float) $row['Montant règl. TTC'];
		if (round($amount, 2) == 0) {
			// Solune closed zero invoices with a zero payment; Dolibarr refuses it and does not need it.
			$this->report->add('zero_payment', $table, $row[$owner], $row['Date règl.'].' : not loaded');
			return;
		}
		$supplier = $table === 'Règlements_fournisseurs';
		$payment = $supplier ? new PaiementFourn($this->db) : new Paiement($this->db);
		$payment->datepaye = stamp($row['Date règl.']);
		$payment->amounts = [$invoice => $amount];
		$payment->multicurrency_amounts = [];
		$payment->paiementid = $this->mode($row['Mode règl.']);
		$payment->num_payment = (string) $row['Réf. règl.'];
		$payment->note_private = $this->solune->leftovers($table, $row, [$owner, 'Client', 'Fournisseur', 'Date règl.', 'Montant règl. TTC', 'Mode règl.', 'Réf. règl.']);
		$payment->fk_account = $this->bankAccount();
		$id = $this->check($payment->create($this->user), $payment);
		$this->check($payment->addPaymentToBank($this->user, $supplier ? 'payment_supplier' : 'payment',
			$supplier ? '(SupplierInvoicePayment)' : '(CustomerInvoicePayment)', $this->bankAccount(), $name, '', 1), $payment);
		$values = ['datec' => noon($row['Date règl.'])];
		if (!$supplier) {
			// Supplier payments have no such column; their invoice carries the mark.
			$values['ref_ext'] = MARK.':'.$table.':'.$row['Recno'];
		}
		$this->target->update($supplier ? 'paiementfourn' : 'paiement', $id, $values);
	}

	/**
	 * Finds or creates the account receiving the old payments.
	 *
	 * One separate account is used because Solune did not reliably record the bank:
	 * the balance of the real accounts must not depend on this history.
	 *
	 * @return int
	 */
	private function bankAccount(): int
	{
		if ($this->account === null) {
			$found = $this->target->column('SELECT rowid FROM '.MAIN_DB_PREFIX."bank_account WHERE ref = 'SOLUNE'");
			if (!$found) {
				$bank = new Account($this->db);
				$bank->ref = 'SOLUNE';
				$bank->label = 'Historique Solune';
				$bank->type = Account::TYPE_CURRENT;
				$bank->currency_code = 'EUR';
				$bank->country_id = $this->id('country', 'FR');
				$bank->date_solde = stamp('2006-06-01');
				$bank->balance = 0;
				$found = [$this->check($bank->create($this->user, 1), $bank)];
			}
			$this->account = (int) $found[0];
		}
		return $this->account;
	}

	/**
	 * Creates quotes.
	 *
	 * @return int Number of quotes
	 */
	private function quotes(): int
	{
		$this->resume('quote', 'propal', 'Devis');
		$lines = $this->solune->groups('SELECT * FROM Lignes_de_devis ORDER BY "N° ligne"', 'Devis');
		$rows = $this->solune->rows('SELECT * FROM Devis ORDER BY Recno');
		foreach ($rows as $row) {
			// Some numbers start with a space, probably to sort them first.
			$ref = plain($row['Devis']);
			if ($this->id('quote', $ref)) {
				continue;
			}
			$this->attempt('Devis', $ref, function () use ($row, $ref, $lines) {
				$own = $lines[$row['Devis']] ?? [];
				$quote = new Propal($this->db);
				$quote->socid = $this->id('company', $row['Client']);
				$quote->date = stamp($row['Date']);
				$quote->duree_validite = 30;
				$quote->ref_client = $row['A.O. client'];
				$quote->note_public = $row['Texte'];
				$quote->note_private = $this->solune->leftovers('Devis', $row, ['Devis', 'A.O. client', 'Client', 'Date', 'Texte']);
				foreach ($own as $line) {
					$quote->lines[] = (object) $this->line($line, 'Lignes_de_devis');
				}
				$id = $this->check($quote->create($this->user, 1), $quote);
				$this->markLines('propaldet', 'fk_propal', $id, $own);
				$status = ['1' => 0, '2' => 1, '3' => 2][substr($row['Avancement'], 0, 1)] ?? 1;
				// The validity set by the class is an invention: Solune did not store one.
				$this->target->update('propal', $id, ['ref' => $ref, 'ref_ext' => MARK.':Devis:'.$ref, 'import_key' => MARK, 'fk_statut' => $status,
					'fin_validite' => null, 'datec' => noon($row['Date création']), 'date_valid' => $status ? noon($row['Date']) : null,
					'date_signature' => $status === 2 ? noon($row['Date avancement']) : null]);
				$this->contact('Contacts_clients', $row['Client'], $row['Contact c.'], 'propal CUSTOMER', $id);
				$this->exactTotals('propal', 'propaldet', 'fk_propal', $id, (float) $row['P.V.Tot.'], (float) $row['P.V.Tot.TTC']);
				$this->ids['quote'][fold($ref)] = $id;
			});
		}
		return count($rows);
	}

	/**
	 * Creates customer orders.
	 *
	 * @return int Number of orders
	 */
	private function orders(): int
	{
		$this->resume('order', 'commande', 'Commandes');
		$lines = $this->solune->groups('SELECT * FROM Lignes_de_commande ORDER BY "Commande", "N° ligne", Recno', 'Commande');
		// Time booked on an order but on no work order has no other place to go.
		$times = $this->solune->groups('SELECT * FROM Pointages WHERE "OF" IS NULL OR "OF" = 0 ORDER BY "Date", Recno', 'Commande');
		$rows = $this->solune->rows('SELECT * FROM Commandes ORDER BY "Commande"');
		foreach ($this->sample($rows) as $row) {
			$ref = plain($row['Commande']);
			if ($this->id('order', $ref)) {
				continue;
			}
			$this->attempt('Commandes', $ref, function () use ($row, $ref, $lines, $times) {
				$own = $aside = [];
				foreach ($lines[$row['Commande']] ?? [] as $line) {
					if (is_billing_step((string) $line['N° ligne']) || $line['Annulée']) {
						$kind = $line['Annulée'] ? 'Ligne annulée' : 'Échéance de facturation';
						$aside[] = $kind.' : '.str_replace("\n", ' ; ', $this->solune->leftovers('Lignes_de_commande', $line, ['Commande']));
						$this->report->add($line['Annulée'] ? 'cancelled_line' : 'billing_step', 'Lignes_de_commande', $ref.'/'.$line['N° ligne'],
							$line['Qte'].' x '.$line['P.V.U.'].' : in the note of the order'.($line['Annulée'] ? '' : ', and on its invoice'));
					} else {
						$own[] = $line;
					}
				}
				$order = new Commande($this->db);
				$order->socid = $this->id('company', $row['Client']);
				$order->date = stamp($row['Date création']);
				$order->date_commande = $order->date;
				$order->ref_client = $row['N° Cde client'];
				$order->note_public = $row['Texte'];
				$order->note_private = join_parts("\n\n", $this->solune->leftovers('Commandes', $row, ['Commande', 'N° Cde client', 'Client', 'Texte', 'Date création']),
					implode("\n", $aside), $this->times($times[$ref] ?? []));
				foreach ($own as $line) {
					$order->lines[] = (object) $this->line($line, 'Lignes_de_commande');
				}
				$id = $this->check($order->create($this->user, 1), $order);
				$this->markLines('commandedet', 'fk_commande', $id, $own);
				$asked = array_filter(array_column($own, 'Délai client'));
				$this->target->update('commande', $id, ['ref' => $ref, 'ref_ext' => MARK.':Commandes:'.$ref, 'import_key' => MARK,
					// Solune's three stages match "validated", "in process" and "delivered".
					'fk_statut' => (int) substr($row['Avancement'], 0, 1), 'facture' => $row['Facturée'] ? 1 : 0,
					'date_creation' => noon($row['Date création']), 'date_valid' => noon($row['Date création']), 'fk_user_valid' => $this->user->id,
					'date_livraison' => $asked ? noon(max($asked)) : null]);
				$this->contact('Contacts_clients', $row['Client'], $row['Contact BL'], 'commande SHIPPING', $id);
				$this->contact('Contacts_clients', $row['Client'], $row['Contact Fac.'], 'commande BILLING', $id);
				$this->ids['order'][fold($ref)] = $id;
			});
		}
		$this->lineIds('order line', 'commandedet');
		return count($rows);
	}

	/**
	 * Creates shipments from the delivery note numbers of the order lines.
	 *
	 * @return int Number of delivery notes
	 */
	private function shipments(): int
	{
		$this->resume('shipment', 'expedition', 'Bons_de_livraison');
		foreach ($this->solune->rows('SELECT "Commande", "N° ligne", "Désignation", "Date livraison" FROM Lignes_de_commande'
			.' WHERE "Date livraison" IS NOT NULL AND COALESCE("N° BL", 0) = 0') as $row) {
			if (!is_billing_step((string) $row['N° ligne'])) {
				$this->report->add('delivered_without_note', 'Lignes_de_commande', $row['Commande'].'/'.$row['N° ligne'], $row['Date livraison'].' : no shipment created');
			}
		}
		$notes = $this->solune->groups('SELECT l.*, c."Client", c."N° Cde client" FROM Lignes_de_commande l JOIN Commandes c ON c."Commande" = l."Commande"'
			.' WHERE l."N° BL" > 0 ORDER BY l."N° BL", l."N° ligne"', 'N° BL');
		foreach ($this->sample($notes) as $number => $rows) {
			// During a rehearsal, most orders are missing.
			if ($this->id('shipment', $number) || !$this->id('order', $rows[0]['Commande'])) {
				continue;
			}
			$this->attempt('Lignes_de_commande', 'BL '.$number, fn() => $this->shipment((string) $number, $rows));
		}
		return count($notes);
	}

	/**
	 * Creates one shipment; lots are added later by shippedLots().
	 *
	 * @param string $number Delivery note number
	 * @param array<int,array<string,mixed>> $rows Order lines it delivers
	 */
	private function shipment(string $number, array $rows): void
	{
		$days = array_count_values(array_filter(array_column($rows, 'Date livraison')));
		arsort($days);
		$day = array_key_first($days);
		if (count($days) > 1) {
			$this->report->add('several_dates', 'Lignes_de_commande', 'BL '.$number, implode(', ', array_keys($days)).' ; kept: '.$day);
		}
		$order = $this->id('order', $rows[0]['Commande']);
		$notes = $lines = [];
		foreach ($rows as $row) {
			$line = $this->id('order line', $row['Recno']);
			if (!$line) {
				// Steps and cancelled lines are not in the order, so they cannot be shipped from it.
				$notes[] = 'Ligne non expédiée dans Dolibarr : '.$row['N° ligne'].' '.$row['Désignation'].' x '.plain($row['Qte']);
				$this->report->add('line_not_shipped', 'Lignes_de_commande', $row['Commande'].'/'.$row['N° ligne'], 'in the note of shipment '.$number);
				continue;
			}
			$item = $this->id('item', $row['Réf. produit'] ?: $row['Réf. composant']);
			$lines[] = [$order, $line, 'order', $item, (float) $row['Qte'], $this->unit($row['Unité']), $this->id('store', MAIN_STORE), '', count($lines) + 1];
		}
		$shipment = new Expedition($this->db);
		$shipment->socid = $this->id('company', $rows[0]['Client']);
		$shipment->ref_customer = $rows[0]['N° Cde client'];
		$shipment->origin = $shipment->origin_type = 'commande';
		$shipment->origin_id = $order;
		$shipment->date_delivery = stamp($day);
		$shipment->note_private = implode("\n", $notes);
		$shipment->lines = [];
		// Without its trigger this class always cancels its own work, hence no "notrigger" here.
		$id = $this->check($shipment->create($this->user), $shipment);
		// Lines are inserted directly: the class would refuse returns (negative quantities).
		$this->target->insert('expeditiondet', ['fk_expedition', 'fk_element', 'fk_elementdet', 'element_type', 'fk_product', 'qty', 'fk_unit', 'fk_entrepot', 'description', 'rang'],
			array_map(static fn($line) => [$id, ...$line], $lines));
		$billed = array_filter($rows, static fn($row) => filled($row['N° facture']));
		$this->target->update('expedition', $id, ['ref' => $number, 'ref_ext' => MARK.':Bons_de_livraison:'.$number, 'import_key' => MARK, 'fk_statut' => 2,
			'billed' => count($billed) === count($rows) ? 1 : 0, 'date_creation' => noon($day), 'date_valid' => noon($day),
			'date_expedition' => noon($day), 'date_delivery' => noon($day), 'fk_user_valid' => $this->user->id]);
		$this->ids['shipment'][$number] = $id;
	}

	/**
	 * Creates customer invoices and their payments.
	 *
	 * @return int Number of invoices
	 */
	private function invoices(): int
	{
		$this->resume('invoice', 'facture', 'Factures');
		$lines = $this->solune->groups('SELECT * FROM Lignes_de_commande WHERE "N° facture" > 0 ORDER BY "N° facture", "Commande", "N° ligne", Recno', 'N° facture');
		$payments = $this->solune->groups('SELECT * FROM "Règlements_clients" ORDER BY Recno', 'N° facture');
		$rows = $this->solune->rows('SELECT f.*, c."N° Cde client" purchase FROM Factures f LEFT JOIN Commandes c ON c."Commande" = f."Commande" ORDER BY f."N° facture"');
		foreach ($this->sample($rows) as $row) {
			$number = plain($row['N° facture']);
			if ($this->id('invoice', $number)) {
				continue;
			}
			$this->attempt('Factures', $number, function () use ($row, $number, $lines, $payments) {
				$own = $lines[$number] ?? [];
				$invoice = new Facture($this->db);
				$invoice->socid = $this->id('company', $row['Client']);
				// Negative invoices stay "standard": Dolibarr's credit notes need the invoice
				// they correct, which Solune does not tell.
				$invoice->type = Facture::TYPE_STANDARD;
				$invoice->date = stamp($row['Date']);
				$invoice->ref_client = $row['purchase'];
				$invoice->cond_reglement_id = $this->term($row['Conditions']) ?? 0;
				$invoice->note_public = $row['Texte'];
				$invoice->note_private = $this->solune->leftovers('Factures', $row, ['N° facture', 'Client', 'Date', 'Montant HT', 'Montant TTC', 'Texte', 'purchase']);
				foreach ($own as $line) {
					// Arrays, not objects: with objects this class trusts totals instead of computing them.
					$invoice->lines[] = $this->line($line, 'Lignes_de_commande', (float) $row['Escompte'], 'Commande : '.$line['Commande']);
				}
				$id = $this->check($invoice->create($this->user, 1, (int) stamp($row['Echéance'])), $invoice);
				$this->markLines('facturedet', 'fk_facture', $id, $own);
				$settled = $row['Date paiement'] || round((float) $row['Montant TTC'], 2) == 0;
				$this->target->update('facture', $id, ['ref' => $number, 'ref_ext' => MARK.':Factures:'.$number, 'import_key' => MARK,
					'datec' => noon($row['Date']), 'date_valid' => $row['Date'], 'fk_user_valid' => $this->user->id, 'date_lim_reglement' => $row['Echéance'],
					'fk_statut' => $settled ? 2 : 1, 'paye' => $settled ? 1 : 0, 'date_closing' => $settled ? noon($row['Date paiement'] ?? $row['Date']) : null]);
				foreach (array_unique(array_filter([$row['Commande'], ...array_column($own, 'Commande')])) as $order) {
					if ($this->id('order', $order)) {
						$this->target->link('commande', $this->id('order', $order), 'facture', $id);
					}
				}
				$this->contact('Contacts_clients', $row['Client'], $row['Contact c.'], 'facture BILLING', $id);
				$this->exactTotals('facture', 'facturedet', 'fk_facture', $id, (float) $row['Montant HT'], (float) $row['Montant TTC']);
				foreach ($payments[$number] ?? [] as $payment) {
					$this->payment('Règlements_clients', $payment, $id, $invoice->socid, $row['Client'], 'N° facture');
				}
				$this->ids['invoice'][$number] = $id;
			});
		}
		return count($rows);
	}
}
