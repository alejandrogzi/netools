# netools filter

Filter records by a predicate, with explicit tree-reshaping semantics.

## Synopsis

```text
netools filter <INPUT> [-o <OUTPUT>] [PREDICATES...] [--tree-policy <POLICY>]
netools filter <INPUT> [-o <OUTPUT>] --syn [THRESHOLDS...]
```

`INPUT`/`OUTPUT` accept `-` (default output is stdout). All predicates are
combined with logical AND; an unset predicate always passes.

## Predicates

| Option | Values | Meaning |
|---|---|---|
| `--kind` | `fill`, `gap` | Keep only this record class. |
| `--min-score` / `--max-score` | float | Bound the alignment score (`score`). |
| `--min-ali` / `--max-ali` | integer | Bound the aligned bases (`ali`). |
| `--type` | comma list | Accepted `type` values (e.g. `syn,inv`). |
| `--chain-id` | comma list | Accepted chain ids. |
| `--query-name` / `--not-query-name` | comma list | Accepted or refused query sequence names. |
| `--reference-name` / `--not-reference-name` | comma list | Accepted or refused reference sequence names. |
| `--no-random` | | Refuse sequences named `*_random` or `chrU*`, on both sides. |
| `--no-hap` | | Refuse sequences with `_hap` or `_alt` in the name, on both sides. |
| `--strand` | `+`, `-` | Accepted strand. |
| `--min-depth` / `--max-depth` | integer | Bound nesting depth. |
| `--region` / `--query-region` | `START-END` | Record must overlap this interval of the reference or the query. |
| `--reference-start` / `--reference-end` | `START-END` | Record must start or end in this interval of the reference. |
| `--query-start` / `--query-end` | `START-END` | The same on the query. |
| `--min-reference-size` / `--min-query-size` | integer | Minimum size. |
| `--min-gap` | integer | Minimum reference size of a gap; fills pass. |

`END` is not part of an interval. A record without the attribute that a predicate asks
for fails it. Gaps have no score and no aligned bases, so `--min-score` drops them with
all that is in them, unless `--ucsc` is given.

## Synteny

`--syn` keeps the syntenic part of a NET, as UCSC's `netFilter -syn` does, byte for byte.
It is the last step for a syntenic NET. A fill passes if one of these holds:

| Fill | Condition | Thresholds |
|---|---|---|
| large | score, reference size and aligned bases all reach their thresholds | `--min-syn-score 200000`, `--min-syn-size 20000`, `--min-syn-ali 10000` |
| `top` | the score reaches its threshold | `--min-top-score 300000` |
| neither `top` nor `nonSyn` | `qFar`, the distance on the query to the gap around it, is not above its threshold | `--max-far 200000` |

Gaps pass. A fill that fails is dropped with all that is in it.

`--nonsyn` keeps the fills for which none of this holds, and `--chimp-syn` those with 50
aligned bases, or with 15 if they are neither `top` nor `nonSyn` and at most 1,000 bases
from their gap (`netFilter -nonsyn` and `-chimpSyn`).

The rules need the `type` of the fills. A fill that has none is an error;
[`netools syntenic`](syntenic.md) gives it one, and `netools syntenic --filter` does both
steps at once.

## In the place of `netFilter`

`--syn`, `--nonsyn`, `--chimp-syn` and `--ucsc` read and write as `netFilter` does:

- a record without a chain id is a gap;
- gaps pass all bounds on sizes, places, scores and aligned bases, `--no-random` and
  `--no-hap`; a missing score or `ali` is 0;
- attributes are written in UCSC's order, scores as whole numbers; comments, attributes
  that UCSC does not know, and sections without a record are not written.

With `--ucsc` in front of them these options give the bytes of `netFilter`:

| `netFilter` | `netools filter --ucsc` |
|---|---|
| `-syn`, `-nonsyn`, `-chimpSyn` | `--syn`, `--nonsyn`, `--chimp-syn` |
| `-minTopScore`, `-minSynScore`, `-minSynSize`, `-minSynAli`, `-maxFar` | `--min-top-score`, `--min-syn-score`, `--min-syn-size`, `--min-syn-ali`, `--max-far` |
| `-q`, `-notQ`, `-t`, `-notT` | `--query-name`, `--not-query-name`, `--reference-name`, `--not-reference-name` |
| `-minScore`, `-maxScore`, `-minAli`, `-maxAli` | `--min-score`, `--max-score`, `--min-ali`, `--max-ali` |
| `-minGap`, `-minSizeT`, `-minSizeQ` | `--min-gap`, `--min-reference-size`, `--min-query-size` |
| `-tStartMin=A -tStartMax=B`, `-tEndMin=A -tEndMax=B` | `--reference-start A-B`, `--reference-end A-B` |
| `-qStartMin=A -qStartMax=B`, `-qEndMin=A -qEndMax=B` | `--query-start A-B`, `--query-end A-B` |
| `-tOverlapStart=A+1 -tOverlapEnd=B`, `-qOverlapStart=A+1 -qOverlapEnd=B` | `--region A-B`, `--query-region A-B` |
| `-type=x -type=y`, `-fill`, `-gap` | `--type x,y`, `--kind fill`, `--kind gap` |
| `-noRandom`, `-noHap` | `--no-random`, `--no-hap` |

`netFilter` counts a record that ends at `-tOverlapStart` as one that overlaps, hence the
`A+1`. There is nothing for `-line`.

## Tree policy

| `--tree-policy` | Meaning |
|---|---|
| `prune` (default) | Drop a failing record and its whole subtree. UCSC-compatible, and the only one for `--ucsc` and the synteny rules. |
| `retain-ancestors` | Keep matches and every ancestor needed to preserve their paths. |
| `promote` | Drop a failing record but reattach retained descendants to the nearest retained ancestor. May produce non-canonical structure. |

## Examples

```sh
netools filter --kind fill --min-score 3000 genome.net -o hi.net
netools filter --type syn,inv --tree-policy retain-ancestors genome.net -o syn.net
netools filter --syn hg38.mm39.net.gz -o hg38.mm39.syn.net.gz
netools filter --ucsc --min-gap 10 hg38.mm39.net.gz -o large.gaps.net
netools filter --chain-id 12,34,56 --region 1000000-2000000 chr1.net -o sub.net
```

## Speed and memory

With `--ucsc` or a synteny rule the text is read once, and the lines that are kept are
copied. On a NET of 20 million records, 1.4 GB of text, `--syn` takes 2.6 s with one thread
and 1.0 s with four; `netFilter -syn` takes 17 s. The input is mapped, and next to it the
program needs about 10 MB. A compressed input is unpacked in memory first.

The other predicates and tree policies build the records, which takes about three times
the size of the text.

## Global flags

`--threads`, `--log-level`, `--parse-mode`, `--gzip`/`--no-gzip`.
