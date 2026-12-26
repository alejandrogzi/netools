# netools syntenic

Give every fill its type (`top`, `syn`, `inv`, `nonSyn`) and the counts `qOver`,
`qFar` and `qDup`. The output is that of UCSC's `netSyntenic`, byte for byte.

## Synopsis

```text
netools syntenic [INPUT] [-o <OUTPUT>]
```

`INPUT` and `OUTPUT` are `-`, standard input and output, unless given.

## What it writes

| Key | Meaning |
|---|---|
| `type` | `top` without a fill around it; else `syn` or `inv` if the gap it fills is on the same query sequence, by the strands; else `nonSyn` |
| `qOver` | for `syn` and `inv`: bases of the query that it shares with that gap |
| `qFar` | for `syn` and `inv`: distance on the query to that gap |
| `qDup` | bases of its query range that fills use at least twice, in the whole file |

As `netSyntenic` does, it writes attributes in UCSC's order, puts `#` lines first,
rounds scores to whole numbers and leaves out attributes that UCSC does not know.
The other commands of netools keep those.

## Examples

```sh
chainNet -minSpace=1 pre.chain hg38.sizes mm39.sizes stdout /dev/null | netools syntenic -o hg38.mm39.net
netools syntenic noClass.net.gz -o hg38.mm39.net.gz
```

## Global flags

`--threads`, `--log-level`, `--parse-mode`, `--gzip`/`--no-gzip`.
