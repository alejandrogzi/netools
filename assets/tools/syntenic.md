# netools syntenic

Give every fill its type (`top`, `syn`, `inv`, `nonSyn`) and the counts `qOver`,
`qFar` and `qDup`. The output is that of UCSC's `netSyntenic`, byte for byte.

## Synopsis

```text
netools syntenic [INPUT] [-o <OUTPUT>] [--filter [THRESHOLDS...]]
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

## Only the syntenic part

`--filter` leaves out what [`netools filter --syn`](filter.md#synteny) drops, with the same
thresholds, in the same pass. The output is that of `netSyntenic` and `netFilter -syn` after
each other. `qDup` counts all fills of the input, also those that are left out.

## Memory

The text is read once for the use of the query and written in a second pass, in which
lines without a change are copied. So a plain file needs little memory of its own: 14 MB
for the net of hg38 and mm39 with 20 million records, which is 1.4 GB of text.
Standard input and compressed files are kept in memory as text. Nothing is written
before all of the input has been read without an error.

## Examples

```sh
chainNet -minSpace=1 pre.chain hg38.sizes mm39.sizes stdout /dev/null | netools syntenic -o hg38.mm39.net
netools syntenic noClass.net.gz -o hg38.mm39.net.gz
netools syntenic --filter noClass.net.gz -o hg38.mm39.syn.net.gz
```

## Global flags

`--threads`, `--log-level`, `--parse-mode`, `--gzip`/`--no-gzip`.
