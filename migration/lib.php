<?php
/**
 * Shared tools of the Solune to Dolibarr loader.
 *
 * Everything runs on the command line INSIDE the Dolibarr container, because
 * the loader uses Dolibarr's own classes: they need its configuration, its
 * dictionaries and its database connection.
 */

/** Marks every row written by the loader; the column only holds 14 characters. */
const MARK = 'solune';

/** Technical columns of Solune, meaningless outside of it. */
const TECHNICAL = ['_text', 'Recno', 'RIAV', 'Image', 'Couleur', 'Verr.', 'Alarme',
	'DME Date', 'DME Moyen', 'DME Empl.'];

/**
 * Read-only access to the converted Solune database.
 */
final class Source
{
	/** @var SQLite3 Connection to the copy of solune.db */
	private SQLite3 $db;
	/** @var array<string,array<string,bool>> Per table, the columns not worth copying */
	private array $dull = [];

	/**
	 * Opens the file read-only: the loader must never be able to alter the archive.
	 *
	 * @param string $path Path of solune.db
	 */
	public function __construct(string $path)
	{
		$this->db = new SQLite3($path, SQLITE3_OPEN_READONLY);
		$this->db->enableExceptions(true);
	}

	/**
	 * Returns every row of a query, as arrays keyed by the original column names.
	 *
	 * @param string $sql Query, with the original French names between double quotes
	 * @return array<int,array<string,mixed>>
	 */
	public function rows(string $sql): array
	{
		$result = $this->db->query($sql);
		$rows = [];
		while ($row = $result->fetchArray(SQLITE3_ASSOC)) {
			$rows[] = $row;
		}
		return $rows;
	}

	/**
	 * Same as rows(), grouped by one column to avoid one query per document.
	 *
	 * @param string $sql Query
	 * @param string $column Column to group by
	 * @return array<string,array<int,array<string,mixed>>>
	 */
	public function groups(string $sql, string $column): array
	{
		$groups = [];
		foreach ($this->rows($sql) as $row) {
			// The key is cast to text: PHP would silently truncate order 9.1 to 9.
			$groups[(string) $row[$column]][] = $row;
		}
		return $groups;
	}

	/**
	 * Lists what a record contains and that found no Dolibarr field, as readable text.
	 *
	 * This is the safety net of the whole migration: a value is either stored in
	 * a real field or written here. Columns holding the same value on every row
	 * of the table (unused options of Solune) are left out, as they say nothing.
	 *
	 * @param string $table Solune table
	 * @param array<string,mixed> $row Record
	 * @param string[] $mapped Columns already stored in a Dolibarr field
	 * @return string One "column : value" per line, or an empty string
	 */
	public function leftovers(string $table, array $row, array $mapped = []): string
	{
		if (!isset($this->dull[$table])) {
			$this->dull[$table] = array_fill_keys(TECHNICAL, true);
			$total = $this->db->querySingle("SELECT COUNT(*) FROM \"$table\"");
			foreach (array_keys($row) as $column) {
				$stats = $this->db->querySingle("SELECT COUNT(DISTINCT \"$column\") d, COUNT(\"$column\") n FROM \"$table\"", true);
				// Small tables are kept whole: there, a repeated value may be a coincidence.
				if ($total > 20 && $stats['d'] === 1 && $stats['n'] === $total) {
					$this->dull[$table][$column] = true;
				}
			}
		}
		$lines = [];
		foreach ($row as $column => $value) {
			// Solune stores 0 for "not filled in", so 0 carries no information.
			if (isset($this->dull[$table][$column]) || in_array($column, $mapped, true) || !filled($value)) {
				continue;
			}
			$text = plain($value);
			$lines[] = $column.' : '.(str_contains($text, "\n") ? "\n" : '').$text;
		}
		return implode("\n", $lines);
	}
}

/**
 * Tells whether Solune really holds a value.
 *
 * @param mixed $value Raw value
 * @return bool False for null, empty text and zero
 */
function filled($value): bool
{
	return $value !== null && $value !== '' && $value !== 0 && $value !== 0.0;
}

/**
 * Writes a value the way the paper documents show it: 3052.0 becomes "3052", 9.1 stays "9.1".
 *
 * @param mixed $value Raw value
 * @return string
 */
function plain($value): string
{
	return trim((string) $value);
}

/**
 * Key used to match names: Solune compared them without looking at the case.
 *
 * @param mixed $value Name or reference
 * @return string
 */
function fold($value): string
{
	return mb_strtolower(plain($value), 'UTF-8');
}

/**
 * Joins the non-empty parts of a note.
 *
 * @param string $glue Separator
 * @param mixed ...$parts Parts, some of them possibly empty
 * @return string
 */
function join_parts(string $glue, ...$parts): string
{
	return implode($glue, array_filter(array_map('plain', $parts), 'strlen'));
}

/**
 * Converts a Solune day into the timestamp expected by the classes.
 *
 * Noon is used on purpose: midnight would show the previous day as soon as the
 * server and the reader are in different time zones.
 *
 * @param ?string $day YYYY-MM-DD, or null
 * @return int|string Timestamp, or an empty string when the day is unknown
 */
function stamp(?string $day)
{
	return $day ? gmmktime(12, 0, 0, (int) substr($day, 5, 2), (int) substr($day, 8, 2), (int) substr($day, 0, 4)) : '';
}

/**
 * Same as stamp(), for SQL statements.
 *
 * @param ?string $day YYYY-MM-DD, or null
 * @return ?string
 */
function noon(?string $day): ?string
{
	return $day ? $day.' 12:00:00' : null;
}

/**
 * Writes on Dolibarr's database for what its classes cannot do.
 */
final class Target
{
	/** @var DoliDB Dolibarr's own connection, so classes and SQL share transactions */
	private $db;

	/**
	 * @param DoliDB $db Dolibarr connection
	 */
	public function __construct($db)
	{
		$this->db = $db;
	}

	/**
	 * Runs a statement; any error stops the current record.
	 *
	 * @param string $sql Statement
	 * @return mixed Result set, or true
	 */
	public function run(string $sql)
	{
		$result = $this->db->query($sql);
		if (!$result) {
			throw new RuntimeException($this->db->lasterror().' -- '.substr($sql, 0, 300));
		}
		return $result;
	}

	/**
	 * Quotes a PHP value for SQL. Empty text becomes NULL, as Dolibarr itself does.
	 *
	 * @param mixed $value Value
	 * @return string
	 */
	public function quote($value): string
	{
		if ($value === null || $value === '') {
			return 'NULL';
		}
		return is_int($value) || is_float($value) ? (string) $value : "'".$this->db->escape($value)."'";
	}

	/**
	 * Reads a two-column query as a lookup table.
	 *
	 * @param string $sql Query returning a key then a value
	 * @return array<string,string> Keys are folded with fold()
	 */
	public function map(string $sql): array
	{
		$map = [];
		$result = $this->run($sql);
		while ($row = $this->db->fetch_row($result)) {
			$map[fold($row[0])] = $row[1];
		}
		return $map;
	}

	/**
	 * Returns the first column of a query, in order.
	 *
	 * @param string $sql Query
	 * @return string[]
	 */
	public function column(string $sql): array
	{
		$values = [];
		$result = $this->run($sql);
		while ($row = $this->db->fetch_row($result)) {
			$values[] = $row[0];
		}
		return $values;
	}

	/**
	 * Updates one row. Used for original references and for system dates, which
	 * the classes always set to "now".
	 *
	 * @param string $table Table name without prefix
	 * @param int $id Row identifier
	 * @param array<string,mixed> $values Column => value
	 */
	public function update(string $table, int $id, array $values): void
	{
		$pairs = [];
		foreach ($values as $column => $value) {
			$pairs[] = $column.' = '.$this->quote($value);
		}
		$this->run('UPDATE '.MAIN_DB_PREFIX.$table.' SET '.implode(', ', $pairs).' WHERE rowid = '.$id);
	}

	/**
	 * Inserts many rows with few statements: 50 000 movements take seconds instead of minutes.
	 *
	 * @param string $table Table name without prefix
	 * @param string[] $columns Column names
	 * @param array<int,array<int,mixed>> $rows Values, in the order of the columns
	 * @param string $verb INSERT, or INSERT IGNORE for links that may already exist
	 */
	public function insert(string $table, array $columns, array $rows, string $verb = 'INSERT'): void
	{
		// 500 rows keep the longest statement (work order notes) under MySQL's packet limit.
		foreach (array_chunk($rows, 500) as $chunk) {
			$values = [];
			foreach ($chunk as $row) {
				$values[] = '('.implode(',', array_map([$this, 'quote'], $row)).')';
			}
			$this->run($verb.' INTO '.MAIN_DB_PREFIX.$table.' ('.implode(',', $columns).') VALUES '.implode(',', $values));
		}
	}

	/**
	 * First free identifier of a table. Safe because the loader is the only writer.
	 *
	 * @param string $table Table name without prefix
	 * @return int
	 */
	public function next(string $table): int
	{
		return 1 + (int) $this->column('SELECT COALESCE(MAX(rowid), 0) FROM '.MAIN_DB_PREFIX.$table)[0];
	}

	/**
	 * Links two objects, so that each one shows the other in the interface.
	 *
	 * @param string $fromType Type of the origin, for instance "commande"
	 * @param mixed $from Its identifier
	 * @param string $toType Type of the target, for instance "facture"
	 * @param mixed $to Its identifier
	 */
	public function link(string $fromType, $from, string $toType, $to): void
	{
		$this->insert('element_element', ['fk_source', 'sourcetype', 'fk_target', 'targettype'],
			[[(int) $from, $fromType, (int) $to, $toType]], 'INSERT IGNORE');
	}
}

/**
 * Collects every case where a rule had to alter, group or leave out something.
 */
final class Report
{
	/** @var resource Tab-separated output file */
	private $file;

	/**
	 * @param string $path File to append to: a resumed run completes the first report
	 */
	public function __construct(string $path)
	{
		$new = !file_exists($path);
		$this->file = fopen($path, 'a');
		if ($new) {
			fwrite($this->file, "rule\ttable\tkey\tdetail\n");
		}
	}

	/**
	 * Adds one line.
	 *
	 * @param string $rule Short name of the rule, described in the manual
	 * @param string $table Solune table
	 * @param mixed $key Key of the record
	 * @param string $detail What was changed, with the original value
	 */
	public function add(string $rule, string $table, $key, string $detail): void
	{
		// One record per line, whatever the text contains, so the file opens in a spreadsheet.
		fwrite($this->file, implode("\t", array_map(static fn($part) => str_replace(["\t", "\r", "\n"], ' ', plain($part)),
			[$rule, $table, $key, $detail]))."\n");
	}
}
