//! Read-only decoder for NexusDB `.nx1` table files (format `NX!2`, engine
//! `nx1xDefault`).
//!
//! NexusDB has no Rust client and its file format is not published. This module
//! relies on the reverse-engineering notes of `blondak/nx1-reader` (Apache-2.0),
//! completed by findings made on the Solune files:
//!
//! * every heap block ends with a *directory of item offsets*. Walking the items
//!   one after the other, as the notes suggest, breaks as soon as one was deleted;
//! * heap items of type 3 are short texts whose real length is stored at the end;
//! * the table `Traites` uses an older version, `NX!1`, whose field descriptors are
//!   shorter and whose blocks have no trailer.
//!
//! The file is a sequence of 4096-byte blocks, each starting with a signature:
//! `NXSH` (schema), `NXDH` (records), `NXHD` (long texts and images), `NXIH`
//! (indexes, ignored: we rebuild our own).

use std::{fmt, path::Path};

const BLOCK: usize = 4096;
/// Offset of the slot occupancy bitmap inside an `NXDH` block.
const BITMAP: usize = 0x20;
/// Marker preceding each field description in the dictionary stream.
const FIELD_MARKER: &[u8] = b"\x06\x12TnxFieldDescriptor";
/// Heap extents may reference other extents; a corrupt file could make them loop.
const MAX_HEAP_DEPTH: u8 = 8;

/// Decoding failure. The message always says what was being read.
#[derive(Debug)]
pub struct Nx1Error(String);

impl fmt::Display for Nx1Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Nx1Error {}

type Result<T> = std::result::Result<T, Nx1Error>;

fn err<T>(message: impl Into<String>) -> Result<T> {
    Err(Nx1Error(message.into()))
}

// Adding a type? Extend `field_type` (its NexusDB name), `Table::decode` (how to
// read it) and `anomalies` (what an impossible value looks like).
/// Column types found in the Solune database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    Text,
    /// Length-prefixed text (Pascal style), unlike `Text` which ends with a zero.
    ShortText,
    Double,
    /// Fixed-point amount, exact to four decimals.
    Currency,
    Int32,
    Bool,
    Date,
    /// The time of day is dropped on import: the ERP always left it meaningless.
    DateTime,
    /// Long text, plain or formatted (see [`crate::richtext`]).
    Memo,
    Image,
}

/// One column of a table, with its position inside the record buffer.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub kind: FieldType,
    offset: usize,
    size: usize,
}

/// A decoded cell.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    /// Raw content of a memo or picture, still in its original format.
    Bytes(Vec<u8>),
}

/// A table loaded in memory.
pub struct Table {
    pub fields: Vec<Field>,
    data: Vec<u8>,
    /// Usable bytes per block: `NX!2` reserves the last 4 for its own use.
    end: usize,
    /// Distance in bytes between two records of a block.
    stride: usize,
    /// Position of the NULL bitmap inside a record.
    null_bitmap: usize,
}

/// Little-endian readers, the byte order of the PCs that wrote the files. They
/// panic outside the slice: callers check block bounds first.
fn u16_at(b: &[u8], at: usize) -> usize {
    u16::from_le_bytes([b[at], b[at + 1]]) as usize
}
fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("4 bytes")) as usize
}
fn f64_at(b: &[u8], at: usize) -> f64 {
    f64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
}

/// Decodes Windows-1252, the code page of the PCs that ran the ERP.
pub fn cp1252(bytes: &[u8]) -> String {
    encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned()
}

/// Converts a Delphi day number (day 1 = 0001-01-01) to `YYYY-MM-DD`.
///
/// Uses the "days from civil" algorithm on a calendar year starting in March, so
/// that the leap day is always the last day of the year. Returns `None` for
/// zero, which the ERP used as "no date".
pub fn iso_date(day: i64) -> Option<String> {
    if day <= 0 {
        return None;
    }
    // Shift the origin to 0000-03-01, the start of the first March-based year.
    // 146 097 days = 400 years, the period after which the calendar repeats.
    let z = day + 305;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    // Months from March follow a 153-day pattern every five months.
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Cursor over the dictionary, which uses Delphi's `TWriter` tagged values.
struct Tokens<'a> {
    b: &'a [u8],
    at: usize,
}

#[derive(Debug)]
enum Token {
    Int(i64),
    Text(String),
    Other,
}

impl Tokens<'_> {
    /// Consumes `n` raw bytes, or fails if the dictionary ends before.
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let Some(s) = self.b.get(self.at..self.at + n) else {
            return err("truncated dictionary");
        };
        self.at += n;
        Ok(s)
    }

    /// Reads one tagged value. Only the tags seen in the Solune files are known; any
    /// other one is an error, since its length, hence the rest, would be unknown.
    fn next(&mut self) -> Result<Token> {
        let tag = self.take(1)?[0];
        Ok(match tag {
            2 => Token::Int(self.take(1)?[0] as i64),
            // Read unsigned: offsets and sizes are never negative.
            3 => Token::Int(u16_at(self.take(2)?, 0) as i64),
            4 => Token::Int(u32_at(self.take(4)?, 0) as i64),
            6 | 7 => {
                let n = self.take(1)?[0] as usize;
                Token::Text(cp1252(self.take(n)?))
            }
            12 | 20 => {
                let n = u32_at(self.take(4)?, 0);
                let s = self.take(n)?;
                Token::Text(if tag == 20 { String::from_utf8_lossy(s).into_owned() } else { cp1252(s) })
            }
            18 => {
                let n = u32_at(self.take(4)?, 0);
                let s = self.take(n * 2)?;
                Token::Text(encoding_rs::UTF_16LE.decode_without_bom_handling(s).0.into_owned())
            }
            // End of list, start of list, false, true: only their presence matters.
            0 | 1 | 8 | 9 => Token::Other,
            t => return err(format!("unknown dictionary tag {t}")),
        })
    }

    /// Reads a value that must be an integer.
    fn int(&mut self) -> Result<i64> {
        match self.next()? {
            Token::Int(v) => Ok(v),
            t => err(format!("dictionary: integer expected, found {t:?}")),
        }
    }

    /// Reads a value that must be a text.
    fn text(&mut self) -> Result<String> {
        match self.next()? {
            Token::Text(v) => Ok(v),
            t => err(format!("dictionary: text expected, found {t:?}")),
        }
    }
}

/// Translates a NexusDB type name. Unknown types stop the import: skipping the
/// column would lose data without anybody noticing.
fn field_type(name: &str) -> Result<FieldType> {
    Ok(match name {
        "nxtNullString" => FieldType::Text,
        "nxtShortString" => FieldType::ShortText,
        "nxtDouble" => FieldType::Double,
        "nxtCurrency" => FieldType::Currency,
        "nxtInt32" | "nxtAutoInc" => FieldType::Int32,
        "nxtBoolean" => FieldType::Bool,
        "nxtDate" => FieldType::Date,
        "nxtDateTime" => FieldType::DateTime,
        "nxtBlob" | "nxtBlobMemo" => FieldType::Memo,
        "nxtBlobGraphic" => FieldType::Image,
        other => return err(format!("unsupported column type {other}")),
    })
}

/// Reassembles the dictionary, stored in a linked list of `NXSH` blocks that are
/// not necessarily in file order.
fn dictionary(data: &[u8], end: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    // The dictionary always starts in the block following the file header.
    let (mut block, mut length) = (1, 0);
    // The block count bounds the walk, protecting against a circular list.
    for _ in 0..data.len() / BLOCK {
        let Some(b) = data.get(block * BLOCK..(block + 1) * BLOCK) else {
            return err("dictionary points outside the file");
        };
        if &b[..4] != b"NXSH" {
            return err("dictionary block expected");
        }
        if out.is_empty() {
            length = u32_at(b, 0x18);
        }
        out.extend_from_slice(&b[0x20..end]);
        block = u32_at(b, 0x10);
        if block == u32::MAX as usize {
            out.truncate(length);
            return Ok(out);
        }
    }
    err("circular dictionary")
}

/// Extracts the columns from the dictionary.
///
/// The dictionary describes the whole table as nested Delphi objects. Rather than
/// decoding them all, this jumps from one field marker to the next, as nothing
/// else (indexes, file options) is needed to read rows.
fn parse_fields(dict: &[u8]) -> Result<Vec<Field>> {
    let mut fields = Vec::new();
    let mut at = 0;
    while let Some(p) = dict[at..].windows(FIELD_MARKER.len()).position(|w| w == FIELD_MARKER) {
        at += p + FIELD_MARKER.len();
        let mut t = Tokens { b: dict, at };
        let name = t.text()?;
        t.text()?; // Display flags of the ERP's own user interface.
        let kind = field_type(&t.text()?)?;
        t.int()?; // Declared length, redundant with the storage size below.
        t.int()?; // Decimals.
        t.next()?; // "Required" flag.
        // The order of these reads is the file's: none can be skipped or swapped.
        let version = t.int()?;
        t.next()?; // Empty list, start...
        t.next()?; // ...and end.
        t.int()?; // Column number.
        // Version 1 descriptors stop here; later ones add a text and a number.
        if version > 1 {
            t.text()?;
            t.int()?;
        }
        let offset = t.int()? as usize;
        let size = t.int()? as usize;
        fields.push(Field { name, kind, offset, size });
    }
    Ok(fields)
}

/// How many records of `stride` bytes fit in a block, given that the occupancy
/// bitmap in the header grows with that very number.
fn capacity(stride: usize, end: usize) -> usize {
    let room = end - BITMAP;
    // Start from the optimistic answer (no bitmap) and shrink until it is stable.
    let mut c = room / stride;
    while c > 0 {
        let fitted = (room - c.div_ceil(8)) / stride;
        if fitted == c {
            break;
        }
        c = fitted;
    }
    c
}

/// Numbers of the slots holding a live record. Deleted records keep their bytes on
/// disk, so reading every slot would bring deleted data back to life.
fn occupied(block: &[u8], slots: usize) -> impl Iterator<Item = usize> + '_ {
    (0..slots).filter(move |s| block[BITMAP + s / 8] >> (s % 8) & 1 == 1)
}

/// Checks that a block is consistent with a candidate stride: the number of used
/// slots matches the header, and the chain of free slots visits all the others.
fn block_fits(block: &[u8], stride: usize, end: usize) -> bool {
    let slots = capacity(stride, end);
    let mut seen = vec![false; slots];
    occupied(block, slots).for_each(|s| seen[s] = true);
    if slots == 0 || seen.iter().filter(|s| **s).count() != u16_at(block, 0x1e) {
        return false;
    }
    let start = end - slots * stride;
    // Marking visited slots also stops on a chain that loops.
    // Slot numbers are 1-based in the chain; 0 terminates it.
    let mut next = u16_at(block, 0x1c);
    while next != 0 {
        if next > slots || seen[next - 1] {
            return false;
        }
        seen[next - 1] = true;
        next = u32_at(block, start + (next - 1) * stride);
    }
    seen.into_iter().all(|s| s)
}

/// Blocks containing records, in file order, which is close to entry order.
fn data_blocks(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.as_chunks::<BLOCK>().0.iter().map(|b| b.as_slice()).filter(|b| b.starts_with(b"NXDH"))
}

/// Whether the record's own bitmap marks `column` as NULL. The bytes of a NULL field
/// are leftovers and must not be interpreted.
fn is_null(record: &[u8], bitmap: usize, column: usize) -> bool {
    record[bitmap + column / 8] >> (column % 8) & 1 == 1
}

/// Scores a record read with a candidate layout: `None` if it holds an impossible
/// value, otherwise the number of dangling references to long texts.
fn anomalies(data: &[u8], fields: &[Field], record: &[u8], bitmap: usize) -> Option<usize> {
    let mut dangling = 0;
    for (i, f) in fields.iter().enumerate() {
        if is_null(record, bitmap, i) {
            continue;
        }
        let v = &record[f.offset..f.offset + f.size];
        let plausible = match f.kind {
            FieldType::Bool => matches!(v[0], 0 | 1 | 0xff),
            FieldType::Text => match v.iter().position(|c| *c == 0) {
                Some(end) => v[..end].iter().all(|c| *c >= 32 || matches!(c, 9 | 10 | 13)),
                None => false,
            },
            FieldType::ShortText => (v[0] as usize) < v.len(),
            // A wrong layout produces random bits, which almost never fall in this range,
            // making dates the best detector of a shifted record.
            // Milliseconds since year 1: this range covers years 1267 to 2852.
            FieldType::DateTime => f64_at(v, 0) == 0.0 || (4e13..9e13).contains(&f64_at(v, 0)),
            FieldType::Memo | FieldType::Image => {
                let block = u32_at(v, 4);
                if block != 0 && !data.get(block * BLOCK..).is_some_and(|b| b.starts_with(b"NXHD")) {
                    dangling += 1;
                }
                true
            }
            _ => true,
        };
        if !plausible {
            return None;
        }
    }
    Some(dangling)
}

/// Finds the distance between records, which the file does not state.
///
/// Several values can be structurally valid when all blocks are full. The right
/// one gives no impossible value and the fewest dangling references; the smallest
/// wins on a tie. This rule was checked against every non-empty Solune table.
fn detect_stride(data: &[u8], fields: &[Field], bitmap: usize, end: usize) -> Result<usize> {
    // A record cannot be shorter than its fields plus its NULL bitmap, which is made
    // of whole 32-bit words.
    let minimum = bitmap + 4 * fields.len().div_ceil(32);
    let mut best: Option<(usize, usize)> = None;
    'candidate: for stride in (minimum..end - BITMAP).step_by(4) {
        if !data_blocks(data).all(|b| block_fits(b, stride, end)) {
            continue;
        }
        let (slots, mut dangling) = (capacity(stride, end), 0);
        let start = end - slots * stride;
        // A sample is enough to discard wrong layouts and keeps big tables fast.
        for block in data_blocks(data).take(200) {
            for slot in occupied(block, slots) {
                let record = &block[start + slot * stride..][..stride];
                match anomalies(data, fields, record, bitmap) {
                    Some(n) => dangling += n,
                    None => continue 'candidate,
                }
            }
        }
        // Strictly fewer: on a tie the smaller stride, tried first, is kept.
        if best.is_none_or(|(d, _)| dangling < d) {
            best = Some((dangling, stride));
        }
    }
    best.map(|(_, s)| s).ok_or_else(|| Nx1Error("record layout not recognised".into()))
}

impl Table {
    /// Loads a table file.
    ///
    /// # Errors
    /// Fails if the file is not an `NX!1` or `NX!2` table or if its layout is unknown.
    /// Nothing is ever guessed: a wrong value would be worse than no value.
    pub fn open(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).map_err(|e| Nx1Error(e.to_string()))?;
        Self::parse(data)
    }

    /// Same as [`Table::open`], from bytes already in memory.
    pub fn parse(data: Vec<u8>) -> Result<Self> {
        // The header states the usable size, which must agree with the version.
        let end = match data.get(..4) {
            Some(b"NX!2") => BLOCK - 4,
            Some(b"NX!1") => BLOCK,
            _ => return err("not a NexusDB table"),
        };
        if data.len() < 2 * BLOCK || u16_at(&data, 0x14) != end {
            return err("unsupported block size");
        }
        let fields = parse_fields(&dictionary(&data, end)?)?;
        let buffer = fields.iter().map(|f| f.offset + f.size).max().unwrap_or(0);
        let null_bitmap = buffer.next_multiple_of(4);
        // Without records the stride can be neither detected nor needed.
        let empty = fields.is_empty() || data_blocks(&data).next().is_none();
        let stride = if empty { 0 } else { detect_stride(&data, &fields, null_bitmap, end)? };
        Ok(Self { fields, data, end, stride, null_bitmap })
    }

    /// Name of the table, as stored in the file's `USER` stream.
    ///
    /// Preferred to the file name, whose accents were garbled when the files left
    /// the DOS code page of the old server. `None` if the stream is missing.
    pub fn name(&self) -> Option<String> {
        let block = self.data.as_chunks::<BLOCK>().0.iter().find(|b| b.starts_with(b"NXSH") && &b[0x14..0x18] == b"USER")?;
        Tokens { b: &block[0x20..], at: 0 }.text().ok().filter(|n| !n.is_empty())
    }

    /// Number of rows announced by the block headers, independently of decoding.
    /// The import compares it with the number of rows it really wrote.
    pub fn declared_rows(&self) -> usize {
        data_blocks(&self.data).map(|b| u16_at(b, 0x1e)).sum()
    }

    /// Iterates over the rows, one cell per field.
    pub fn rows(&self) -> impl Iterator<Item = Result<Vec<Cell>>> + '_ {
        // Records are stored from the end of the block backwards to `start`, leaving
        // the slack, if any, between the header and the first record.
        // An empty table has no stride; 1 only avoids a division by zero, as
        // there is no block to iterate over.
        let stride = self.stride.max(1);
        let slots = capacity(stride, self.end);
        let start = self.end - slots * stride;
        data_blocks(&self.data).flat_map(move |block| {
            occupied(block, slots).map(move |s| self.decode(&block[start + s * stride..][..stride]))
        })
    }

    /// Converts the bytes of a record into cells.
    ///
    /// Dates equal to zero become NULL: the ERP used both for "no date".
    fn decode(&self, record: &[u8]) -> Result<Vec<Cell>> {
        self.fields.iter().enumerate().map(|(i, f)| {
            if is_null(record, self.null_bitmap, i) {
                return Ok(Cell::Null);
            }
            let v = &record[f.offset..f.offset + f.size];
            let date = |day: i64| iso_date(day).map_or(Cell::Null, Cell::Text);
            Ok(match f.kind {
                FieldType::Text => Cell::Text(cp1252(v.split(|c| *c == 0).next().unwrap_or(v))),
                FieldType::ShortText => Cell::Text(cp1252(&v[1..1 + v[0] as usize])),
                FieldType::Double => Cell::Real(f64_at(v, 0)),
                // Delphi "Currency": an integer number of ten-thousandths.
                FieldType::Currency => Cell::Real(
                    i64::from_le_bytes(v.try_into().map_err(|_| Nx1Error("bad currency".into()))?) as f64 / 10_000.0,
                ),
                FieldType::Int32 => Cell::Int(u32_at(v, 0) as u32 as i32 as i64),
                FieldType::Bool => Cell::Int((v[0] != 0) as i64),
                FieldType::Date => date(u32_at(v, 0) as i64),
                FieldType::DateTime => date((f64_at(v, 0) / 86_400_000.0) as i64),
                FieldType::Memo | FieldType::Image => match (u32_at(v, 0), u32_at(v, 4)) {
                    (_, 0) => Cell::Null,
                    (item, block) => Cell::Bytes(
                        self.heap(item, block, 0).map_err(|e| Nx1Error(format!("column {}: {e}", f.name)))?,
                    ),
                },
            })
        }).collect()
    }

    /// Reads a long value from the heap, following fragments recursively.
    fn heap(&self, item: usize, block: usize, depth: u8) -> Result<Vec<u8>> {
        let b = match self.data.get(block * BLOCK..(block + 1) * BLOCK) {
            Some(b) if b.starts_with(b"NXHD") && depth < MAX_HEAP_DEPTH => b,
            _ => return err(format!("bad heap reference to block {block}")),
        };
        // The directory grows downwards from the end of the usable area: item
        // count, two words of free-list, then the offsets of items 1, 2...
        if item == 0 || item > u16_at(b, self.end - 2) {
            return err(format!("no item {item} in heap block {block}"));
        }
        // A deleted item keeps its directory entry, with an offset of zero.
        let at = u16_at(b, self.end - 8 - 2 * (item - 1));
        let length = if at >= 0x14 && at + 3 <= BLOCK { u16_at(b, at) } else { 0 };
        if length == 0 || at + 2 + length > BLOCK {
            return err(format!("item {item} of heap block {block} was deleted"));
        }
        let payload = &b[at + 3..at + 2 + length];
        match b[at + 2] {
            // 0: empty; 3: short text; 4: ordinary content; 5: list of fragments.
            0 => Ok(Vec::new()),
            3 if payload.len() >= 2 => {
                let n = u16_at(payload, payload.len() - 2).min(payload.len() - 2);
                Ok(payload[..n].to_vec())
            }
            4 => Ok(payload.to_vec()),
            5 => {
                let mut out = Vec::new();
                for part in payload.as_chunks::<12>().0 {
                    out.extend(self.heap(u32_at(part, 0), u32_at(part, 4), depth + 1)?);
                    // Each fragment states the running total: a cheap integrity check.
                    if out.len() != u32_at(part, 8) {
                        return err("heap fragments do not add up");
                    }
                }
                Ok(out)
            }
            t => err(format!("unknown heap item type {t}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delphi_day_numbers_become_iso_dates() {
        assert_eq!(iso_date(1).as_deref(), Some("0001-01-01"));
        assert_eq!(iso_date(730_179).as_deref(), Some("2000-02-29"));
        assert_eq!(iso_date(737_482).as_deref(), Some("2020-02-27"));
        assert_eq!(iso_date(0), None);
    }

    /// Reference values measured on real files (see the module documentation).
    #[test]
    fn capacity_accounts_for_the_bitmap() {
        assert_eq!(capacity(32, 4092), 126);
        assert_eq!(capacity(768, 4092), 5);
        assert_eq!(capacity(3072, 4092), 1);
    }

    #[test]
    /// A wrong file must give an error, never a panic or an empty table.
    fn foreign_files_are_rejected() {
        assert!(Table::parse(vec![0; 3 * BLOCK]).is_err());
    }
}
