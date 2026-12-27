# netools subset

Cut chains to the parts that a NET uses. The output is that of UCSC's
`netChainSubset`, byte for byte.

## Synopsis

```text
netools subset <NET> <CHAIN> [-o <OUTPUT>] [--split-on-insert] [--whole-chains]
               [--type <TYPE>] [--skip-missing] [--gap-out <PATH>]
               [--net-info <PATH> [--rbest-net <NET> |
                                   --rbest-chains <CHAIN> [--split-on-rbest]]]
netools subset <NET> <CHAIN> --split-on-insert
               --table <FILE.parquet> | --table <STORE> --species <NAME>
```

The chains may be in any order. Only those that the NET uses are kept in memory.

## Options

| Option | `netChainSubset` | Meaning |
|---|---|---|
| `--split-on-insert` | `-splitOnInsert` | Cut a fill where another chain is inserted into one of its gaps. |
| `--whole-chains` | `-wholeChains` | Write the whole chain for every fill. |
| `--type` | `-type` | Use only fills of this type. |
| `--skip-missing` | `-skipMissing` | Leave out fills whose chain is not in the file. Without this they are an error. |
| `--gap-out` | `-gapOut` | Write the gaps of the chains to a file. |
| `--net-info` | | Write what the NET says of each output chain: see below. |
| `--table` | | Write the net layer of a chain table: see below. |
| `--species` | | The name of the query genome in the store of `--table`. |
| `--rbest-chains` | | The reciprocal best chains, to fill the column `is_rbest` exactly. |
| `--split-on-rbest` | | Cut the output chains where they enter or leave the reciprocal best chains. |
| `--rbest-net` | | The reciprocal best NET, to fill the column `is_rbest` by the ranges of its fills. |

A fill on another reference sequence than its chain, or without a block of it, is an
error: the NET was not made from these chains.

## `--net-info`

After the names of the columns the lines of the NET that start with `#`, and then a
line for each chain of the output, in its order:

| Column | Meaning |
|---|---|
| `chain` | number of the chain in the output, from 0 |
| `id` | its id |
| `net_level` | 1 for a fill at the top, 2 for one in a gap of that, and so on |
| `syn_class` | `top`, `syn`, `inv`, `nonSyn`, or `.` if the NET has no types |
| `is_rbest` | 1 for a chain of the reciprocal best, else 0: see below; `.` without `--rbest-chains` or `--rbest-net` |
| `fill_score` | score of the whole fill |

`chaintools convert --to table --layer net` (chaintools 0.0.15) takes both files.

## `--table`

Needs a build with the feature `table`. Writes the output chains, with the columns of
`--net-info`, as the net layer of a `chaintools` table: `<FILE.parquet>`, or
`<STORE>/sp=<NAME>/net_chains.parquet`. The file is, byte for byte, the one that
`chaintools convert --to table --layer net` makes of the chains and the `--net-info`,
but neither of these is written. The options for `is_rbest` work as with `--net-info`.

No two chains of the net layer share a base of the reference, so this needs
`--split-on-insert`. With `--table` there are no chains on standard output, unless
`-o -` asks for them. `--gzip` has no effect on the table.

## `is_rbest`

| Options | 1 if |
|---|---|
| `--rbest-chains` | the reciprocal best chains align all pairs of bases that the output chain aligns |
| `--rbest-chains`, `--split-on-rbest` | the same, and no output chain is of both kinds |
| `--rbest-net` | all blocks of the output chain lie in the ranges of fills of the same chain in that NET |

With `--split-on-rbest` the output chains with a 1 align the same pairs of bases as
the reciprocal best chains, no more and no less. In a chain table made from them,
`WHERE is_rbest` is the reciprocal best. The price is more and shorter chains, and an
alignment made from them (axt, MAF, PAF) ends at each cut.

If a cut is in a gap of the reference, the chain before it keeps the gap: a block of 0
bases follows, and the chain ends where the next one begins. So `chaintools query` and
its projection say the same of each base of the reference with the cuts and without,
and of a gap `is_rbest` says what the chain before it is. The score of such a chain is
that of its blocks. A gap of the query alone at a cut is in neither chain. `stats`,
`coverage` and `compare` of chaintools read such chains from version 0.0.15 on. Its
`score` counts the gap at the end like every other, so it can give a lower score.

For `multiz` make the MAF from the chain table (`chaintools convert --layer net`), which
leaves out a gap at the end of a chain, or from chains without `--split-on-rbest`. From
the chain file with the cuts there are rows that end in `-`, as UCSC's `chainToAxt`
writes them too.

`--rbest-net` is an approximation: the range of a fill includes its gaps. For hg38
and mm39, all with `--split-on-insert`:

| | output chains | bases with a 1 | not in the reciprocal best chains | missing |
|---|---:|---:|---:|---:|
| `--rbest-chains --split-on-rbest` | 371,374 | 891,660,271 | 0 | 0 |
| `--rbest-chains` | 127,734 | 887,126,814 | 0 | 4,533,457 |
| `--rbest-net` | 127,734 | 892,495,238 | 3,768,781 | 2,933,814 |

The reciprocal best chains must come from the same chains as the NET, with their ids:
`netools rbest --reference-chain` or `doRecipBest.pl`. If some of their bases are in
no output chain there is a warning.

## Examples

```sh
netools subset hg38.mm39.net hg38.mm39.all.chain.gz -o hg38.mm39.subset.chain
netools subset hg38.mm39.net hg38.mm39.all.chain.gz --split-on-insert \
  --rbest-chains hg38.mm39.rbest.chain --split-on-rbest \
  --net-info net.tsv -o net.chain
# the reciprocal best alignments alone
netools subset hg38.mm39.rbest.net hg38.mm39.rbest.chain --split-on-insert \
  --net-info rbest.tsv -o rbest.chain
# the net layer in a store of chain tables
netools subset hg38.mm39.net hg38.mm39.all.chain.gz --split-on-insert \
  --rbest-chains hg38.mm39.rbest.chain --table hg38.store --species mm39
```

## Global flags

`--threads`, `--log-level`, `--parse-mode`, `--gzip`/`--no-gzip`.
