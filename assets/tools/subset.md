# netools subset

Cut chains to the parts that a NET uses. The output is that of UCSC's
`netChainSubset`, byte for byte.

## Synopsis

```text
netools subset <NET> <CHAIN> [-o <OUTPUT>] [--split-on-insert] [--whole-chains]
               [--type <TYPE>] [--skip-missing] [--gap-out <PATH>]
               [--net-info <PATH> [--rbest-net <NET>]]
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
| `--rbest-net` | | The reciprocal best NET, to fill the column `is_rbest`. |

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
| `is_rbest` | 1 if all its blocks lie in the ranges of fills of the same chain in the reciprocal best NET, else 0; `.` without `--rbest-net` |
| `fill_score` | score of the whole fill |

`chaintools convert --to table --layer net` (chaintools 0.0.15) takes both files.

`is_rbest` is not the content of the reciprocal best chains: the range of a fill
includes its gaps, and an output chain has the flag as a whole. For hg38 and mm39
0.42 % of the flagged bases are not in the reciprocal best chains, and 0.33 % of the
bases of these are not flagged. For the reciprocal best alignments themselves, take
their own NET and chains: see the examples.

## Examples

```sh
netools subset hg38.mm39.net hg38.mm39.all.chain.gz -o hg38.mm39.subset.chain
netools subset hg38.mm39.net hg38.mm39.all.chain.gz --split-on-insert \
  --rbest-net hg38.mm39.rbest.net --net-info net.tsv -o net.chain
# the reciprocal best alignments alone
netools subset hg38.mm39.rbest.net hg38.mm39.rbest.chain --split-on-insert \
  --net-info rbest.tsv -o rbest.chain
```

## Global flags

`--threads`, `--log-level`, `--parse-mode`, `--gzip`/`--no-gzip`.
