# 2. NX1 file format

This format is not published. What follows was deduced from the files, and holds for
every Solune table. All numbers are little-endian; texts use Windows-1252.

## Blocks

A file is a sequence of 4096-byte blocks. The first four bytes give their type.

| Signature | Content |
|---|---|
| `NX!2`, `NX!1` | file header. The usable block size is at 0x14: 4092 or 4096 |
| `NXSH` | streams: `DICT` (columns), `USER` (table name) |
| `NXDH` | records |
| `NXHD` | heap: memos and pictures |
| `NXHM`, `NXIH` | heap map, indexes: not needed for reading |

Only `Traites` uses the older `NX!1`. It has no 4-byte block trailer, and shorter
field descriptors.

## Records (`NXDH`)

| Offset | Content |
|---|---|
| 0x1c | first free slot, 1-based, 0 if none (u16) |
| 0x1e | number of records in the block (u16) |
| 0x20 | occupancy bitmap, one bit per slot |

Slots are packed against the end of the usable area. A free slot starts with the
number of the next free one. A record is its fields, padded to 4 bytes, then a NULL
bitmap of 32-bit words.

**The slot size is not written anywhere.** `detect_stride` tries every size and keeps
the one for which all blocks are consistent, no value is impossible, and the fewest
memo references are broken. On a tie, the smallest wins.

## Values

| Type | Storage |
|---|---|
| `nxtNullString` | text ended by a zero |
| `nxtDouble` / `nxtInt32`, `nxtAutoInc` | 8-byte float / signed 32 bits |
| `nxtCurrency` | 64-bit integer, in ten-thousandths |
| `nxtBoolean` | 0 is false, 1 or 0xff is true |
| `nxtDate` | days, 1 being 0001-01-01 |
| `nxtDateTime` | float, milliseconds on the same axis |
| `nxtBlob`, `nxtBlobGraphic` | item number and block number in the heap; 0 is empty |

## Heap (`NXHD`)

The end of each block is a directory, read backwards from the end of the usable area:
number of items, two words of free list, then the offset of item 1, item 2, and so on.
**The reference notes do not mention it** and walk through the items instead, which
returns wrong texts once an item has been deleted.

An item is a length (u16, type included), a type (u8), then the content:

| Type | Content |
|---|---|
| 0 | empty |
| 3 | short text; its real length is in the last two bytes (not in the notes) |
| 4 | plain content |
| 5 | fragments: item, block, running total (3 x u32), possibly nested |

## Rich texts

Notes are in RTF (oldest) or RVF, the format of the Delphi component TRichView. In RVF,
each text item has a header `style lines paragraph options x y`. When bit 3 of
`options` is set the lines are UTF-16 and end with U+2029, otherwise they are
Windows-1252 and end with CR LF. Both can alternate within one note.

Pictures are BMP files preceded by an 8-byte Delphi header.
