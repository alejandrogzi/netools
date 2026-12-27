# netools convert

Write the alignments of a NET as axt, MAF or PAF, or its records as BED. axt, MAF and
BED are those of UCSC's `netToAxt`, `axtSort`, `axtToMaf` and `netToBed`, byte for
byte.

## Synopsis

```text
netools convert <NET> <CHAIN> --to <axt|maf|paf> -r <REFERENCE> -q <QUERY>
                [-o <OUTPUT>] [--sort] [--max-gap <BASES>] [--no-split]
                [--reference-prefix <TEXT>] [--query-prefix <TEXT>]
                [--left-align canonical] [--chain-id]
netools convert <NET> --to bed [-o <OUTPUT>] [--max-gap <BASES>] [--min-fill <BASES>]
```

The genomes are `.2bit` files, which are read where they are, or FASTA files.

## Options

| Option | Meaning |
|---|---|
| `--sort` | Sort by the reference, as `axtSort` does. MAF is always sorted. |
| `--max-gap` | End an alignment at a longer gap. 100 for axt and MAF, as in `netToAxt`; none for PAF. A gap on both sides always ends it. |
| `--no-split` | As `netToAxt -noSplit`: do not cut a fill where another chain is inserted. |
| `--reference-prefix`, `--query-prefix` | Text before the names, like `hg38.`: `-tPrefix` and `-qPrefix` of `axtToMaf`. |
| `--left-align canonical` | PAF only: put each gap that can stand at several places where `paffy left_align --canonical` puts it. |
| `--chain-id` | PAF only: add the id of the chain as `ci:i:`. |

axt and MAF have the lines of the NET that start with `#`, as `netToAxt` passes them
on. PAF has none.

Scores are HOXD70, with 400 to open a gap and 30 for each base in it. A pair with `N`
counts 0.

## PAF

The query of the NET is the query of the PAF, and the reference its target. Behind
the 12 columns are the tags of `lastz --format=paf:wfmash`: `AS:i:` and `cg:Z:`, with
`=`, `X`, `I` and `D`. Mapping quality is 255, not known. `=` stands for the same
letter, so also for two `N`. With `--left-align` the score is that of the alignment
before its gaps were moved. An alignment without a pair of bases, which a chain with
blocks of 0 bases can give, is left out; axt and MAF have it, as from `netToAxt`.

## BED

BED needs the NET alone. Without an option it has a line for every record, gaps too,
with three columns. With one of the options it has the fills, with the name of the
query as fourth column:

| Option | `netToBed` | Meaning |
|---|---|---|
| `--max-gap` | `-maxGap` | Cut a fill at its gaps of this size **or more**. (An axt alignment ends at a gap that is *longer*.) |
| `--min-fill` | `-minFill` | Leave out a fill smaller than this, with all that is in it. |

A fill comes behind the fills in its gaps, or if it is cut, piece by piece between
them, so the lines are not sorted by position. Where a gap begins or ends with its
fill, which happens on the query side, there are pieces of 0 bases and some that end
before they begin.

## Examples

```sh
# netToAxt | axtSort | axtToMaf, the input of multiz and roast
netools convert hg38.mm39.net hg38.mm39.all.chain.gz --to maf -r hg38.2bit -q mm39.2bit \
  --reference-prefix hg38. --query-prefix mm39. -o hg38.mm39.sing.maf
netools convert hg38.mm39.net hg38.mm39.all.chain.gz --to paf -r hg38.2bit -q mm39.2bit \
  --left-align canonical -o hg38.mm39.paf
# where the fills are, cut at gaps of 100 bases or more
netools convert hg38.mm39.net --to bed --max-gap 100 -o hg38.mm39.bed
```

## Global flags

`--threads`, `--log-level`, `--parse-mode`, `--gzip`/`--no-gzip`.
