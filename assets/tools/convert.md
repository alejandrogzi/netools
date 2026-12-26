# netools convert

Write the alignments of a NET as axt, MAF or PAF. axt and MAF are those of UCSC's
`netToAxt`, `axtSort` and `axtToMaf`, byte for byte.

## Synopsis

```text
netools convert <NET> <CHAIN> --to <axt|maf|paf> -r <REFERENCE> -q <QUERY>
                [-o <OUTPUT>] [--sort] [--max-gap <BASES>] [--no-split]
                [--reference-prefix <TEXT>] [--query-prefix <TEXT>]
                [--left-align canonical] [--chain-id]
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

## Examples

```sh
# netToAxt | axtSort | axtToMaf, the input of multiz and roast
netools convert hg38.mm39.net hg38.mm39.all.chain.gz --to maf -r hg38.2bit -q mm39.2bit \
  --reference-prefix hg38. --query-prefix mm39. -o hg38.mm39.sing.maf
netools convert hg38.mm39.net hg38.mm39.all.chain.gz --to paf -r hg38.2bit -q mm39.2bit \
  --left-align canonical -o hg38.mm39.paf
```

## Global flags

`--threads`, `--log-level`, `--parse-mode`, `--gzip`/`--no-gzip`.
