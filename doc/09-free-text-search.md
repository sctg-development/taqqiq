# 9. Free-text search

The search box gives two lists: records containing every word typed (`_search`), and
records **close in meaning** (`_meaning`). This section is about the second one.

## Why three clues

The reference question is "laser diode pour vapeur d'eau". The right answer is a
purchase described like "Laser monomode 1.392nm, 14 broches": no component reference,
no mention of water, and a typing mistake (1392 nm).

| Clue | Finds | Misses alone |
|---|---|---|
| Meaning (embedding model) | "tuyau en acier inoxydable" -> "Tuyau 1/4\" inox", French <-> English | references, figures, facts it never learnt |
| Words, weighted by rarity | references, brands, rare words | synonyms, translations |
| Gas deduced from the wavelength | what a laser is for | everything else |

The first two give a ranking each, merged by rank (reciprocal rank fusion) because their
scores cannot be compared. The gas is added to the text of the record, so it benefits
both. When the question names a gas, the lasers made for it form a third ranking.

## Gas table

`assets/absorption-lines.csv` links wavelengths to gases. It is **our knowledge, not the
ERP's**: the page shows it as "Déduit". Ranges for CO, CO2 and H2S agree with notes in
the ERP; the others come from general knowledge of laser spectroscopy and should be
reviewed by a specialist. To change it: edit, rebuild, run `index`.

## Model

multilingual-e5-small, 8-bit ONNX, MIT licence, run by `tract` on the processor. On real
descriptions it was clearly better than paraphrase-multilingual-MiniLM-L12-v2, of the
same size, for example for "tuyau en acier inoxydable de petit diamètre".

- It is loaded from `data/model/`. Without it, words and gases still work, and the page
  says so.
- Another model must expect the `query: ` and `passage: ` prefixes and average its token
  vectors (the E5 family). At start-up one text is computed again: the server refuses a
  model different from the one used by `index`.
- Nothing is sent outside: searches are computed on the server. Results given to an AI
  assistant ([section 11](11-mcp.md)) do leave it.

## What is indexed

Components (with the wordings used by suppliers), products, and purchase lines without a
component reference, grouped by supplier and wording. Not orders, contacts or staff.

## Clearer descriptions

Product names in the ERP are often terse, or shared by dozens of machines. The optional
file `descriptions.tsv`, in the data directory, adds a label and a longer text for each product:

```
reference<tab>label<tab>description
000.123-00<tab>Pompe à vide 24 V<tab>Aspire l'échantillon.\n\nComposition :\n- ...
```

- Line breaks are written `\n` and backslashes `\\`. A malformed line or an unknown product
  stops the command, with nothing changed.
- `import` and `index` read the file again each time and store it in `_descriptions`. Edit
  the file, not the table: without the file, the table is emptied.
- The first paragraph should say what the product is for. Only the label and this paragraph
  are searched, by words and by meaning: with the list of parts, every machine would look
  like its components.
- Pages show the texts as "Description (rédigée après coup)", since they are not original
  data. The original name remains in the details.
- They also name the bills of materials in Dolibarr ([section 8](08-dolibarr-migration.md)).

The file for the real data is not published: it describes real products and orders. It is
in the encrypted backup, with the script that builds it (`private/descriptions/`). The labels
were written with a language model from the ERP's data, then checked against it by
script; they were not reviewed one by one by a specialist.

## Limits

It ranks, it does not filter: there are always results, the last ones often irrelevant.
It only knows what descriptions say, plus the gas table.
